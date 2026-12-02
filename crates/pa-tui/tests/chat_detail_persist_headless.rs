//! Headless e2e for the persisted conversation-detail level (TS #2709):
//! Ctrl+O saves the cycled level as the `chatDetail` setting, and a later
//! chat — the same session re-entered or a fresh one — opens at the saved
//! level instead of the `overview` startup default.
#![cfg(unix)]
#![warn(clippy::allow_attributes_without_reason)]

mod support;

use std::os::unix::net::UnixListener;
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use pa_tui::interactive::{HeadlessPlan, HeadlessStep, InteractiveOptions};
use serde_json::{json, Value};

use support::{options, run_headless, serve_connection, write_json, Request};

/// The session identity one run attaches to: the second run uses a different id, so the saved
/// level is shown to apply to another chat too.
struct MockSession {
    active: &'static str,
    wire: &'static str,
    name: &'static str,
}

struct MockSupervisor {
    listener: UnixListener,
    session: MockSession,
}

impl MockSupervisor {
    fn bind(socket: &std::path::Path, session: MockSession) -> Self {
        MockSupervisor {
            listener: UnixListener::bind(socket).expect("bind mock socket"),
            session,
        }
    }

    fn serve(self) {
        let (stream, _) = self.listener.accept().expect("accept");
        serve_connection(stream, &[], |writer, Request { id, kind, .. }| {
            match kind {
                "create" => {
                    write_json(
                        writer,
                        &json!({
                            "type": "response",
                            "id": id,
                            "command": "create",
                            "success": true,
                            "data": {
                                "activeSessionId": self.session.active,
                                "id": self.session.active,
                                "sessionId": self.session.wire,
                                "sessionFile": format!("/tmp/{}.jsonl", self.session.wire),
                            },
                        }),
                    );
                }
                "attach" => {
                    write_json(writer, &attach_data(id, &self.session));
                }
                _ => return false,
            }
            true
        });
    }
}

/// The slim attach result: one empty session.
fn attach_data(id: &str, session: &MockSession) -> Value {
    json!({
        "type": "response",
        "id": id,
        "command": "attach",
        "success": true,
        "data": {
            "protocol": { "name": "prime-agent.daemon", "version": 7 },
            "activeSessionId": session.active,
            "snapshot": {
                "activeSessionId": session.active,
                "summary": { "id": session.active, "cwd": "/tmp" },
                "state": {
                    "activeSessionId": session.active,
                    "cwd": "/tmp",
                    "sessionId": session.wire,
                    "sessionName": session.name,
                    "model": null,
                    "isStreaming": false,
                    "isCompacting": false,
                    "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
                },
                "messages": [],
                "lastEventSequence": 0,
                "lastEventCursor": null,
            },
            "client": { "id": "mock", "capabilities": [] },
            "lastEventSequence": 0,
            "lastEventCursor": null,
        },
    })
}

fn run_plan(
    settings: Arc<support::FakeClientSettings>,
    session: MockSession,
    steps: Vec<HeadlessStep>,
) -> Vec<String> {
    let outcome = run_headless(
        HeadlessPlan {
            steps,
            width: 100,
            height: 30,
        },
        |socket| InteractiveOptions {
            client_settings: Some(settings),
            ..options(socket)
        },
        |socket| {
            let supervisor = MockSupervisor::bind(socket, session);
            move || supervisor.serve()
        },
    );
    outcome.frames
}

fn ctrl_o() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL)
}

const DETAILS_LABEL: &str = "Details mode (Ctrl+O to expand)";
const ALL_LABEL: &str = "Expanded mode (Ctrl+O to collapse)";
const OVERVIEW_LABEL: &str = "Collapsed mode (Ctrl+O to expand)";

fn wait_label(label: &str) -> HeadlessStep {
    HeadlessStep::WaitRender {
        needle: label.to_string(),
        timeout_ms: 10_000,
    }
}

/// TS #2709's regression shape: pick a level with Ctrl+O in one chat; the pick is saved as the
/// `chatDetail` setting, and a later run — a fresh process re-reading the store — opens at the
/// saved level. The later run attaches to a DIFFERENT session id: the setting is global.
#[test]
fn ctrl_o_pick_persists_and_a_later_chat_reopens_at_it() {
    // Run one: an unset store, so the chat starts at the `overview` startup level (the collapse
    // mode); one Ctrl+O reveals the thinking (details-with-thinking) and saves it.
    let run_one = Arc::new(support::FakeClientSettings::default());
    let frames = run_plan(
        run_one.clone(),
        MockSession {
            active: "s1",
            wire: "sess-1",
            name: "detail persist session",
        },
        vec![
            wait_label(OVERVIEW_LABEL),
            HeadlessStep::Key(ctrl_o()),
            wait_label(DETAILS_LABEL),
        ],
    );
    let all = frames.join("\n");
    assert!(
        all.contains(OVERVIEW_LABEL),
        "the chat starts at the collapsed startup level: {all}"
    );
    assert!(
        all.contains(DETAILS_LABEL),
        "ctrl+o reveals the thinking level: {all}"
    );
    assert_eq!(
        pa_tui::client_settings::ClientSettings::snapshot(run_one.as_ref()).chat_detail,
        "details",
        "the ctrl+o pick saves the chatDetail setting"
    );

    // Run two: a fresh process whose store carries the saved level, opening a different chat. TS
    // #2709 (`next = createMode(harness)`): it starts at `details`, no key pressed.
    let run_two = Arc::new(support::FakeClientSettings::new(
        pa_tui::client_settings::ClientSettingsSnapshot {
            chat_detail: "details".to_string(),
            ..Default::default()
        },
    ));
    let frames = run_plan(
        run_two.clone(),
        MockSession {
            active: "s2",
            wire: "sess-2",
            name: "the next chat",
        },
        vec![wait_label(DETAILS_LABEL)],
    );
    let all = frames.join("\n");
    assert!(
        !all.contains(OVERVIEW_LABEL),
        "a later chat opens at the saved level, not the collapsed default: {all}"
    );
    assert!(
        all.contains(DETAILS_LABEL),
        "a later chat renders the saved details level: {all}"
    );
    assert_eq!(
        pa_tui::client_settings::ClientSettings::snapshot(run_two.as_ref()).chat_detail,
        "details",
        "opening at the saved level re-saves nothing"
    );
}

#[test]
fn the_cycle_saves_the_overview_wrap_too() {
    let settings = Arc::new(support::FakeClientSettings::new(
        pa_tui::client_settings::ClientSettingsSnapshot {
            chat_detail: "all".to_string(),
            ..Default::default()
        },
    ));
    let frames = run_plan(
        settings.clone(),
        MockSession {
            active: "s1",
            wire: "sess-1",
            name: "wrap session",
        },
        vec![
            wait_label(ALL_LABEL),
            HeadlessStep::Key(ctrl_o()),
            wait_label(OVERVIEW_LABEL),
        ],
    );
    let all = frames.join("\n");
    assert!(
        all.contains(OVERVIEW_LABEL),
        "ctrl+o wraps all -> overview: {all}"
    );
    assert_eq!(
        pa_tui::client_settings::ClientSettings::snapshot(settings.as_ref()).chat_detail,
        "overview",
        "the wrap saves the overview level"
    );
}
