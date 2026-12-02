//! Headless e2e for skills-as-slash-commands (TS
//! `createBaseAutocompleteProvider`): the session's `get_commands`
//! response enumerates the installed skills into the slash menu.
#![cfg(unix)]
#![warn(clippy::allow_attributes_without_reason)]

mod support;

use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use pa_tui::interactive::{
    run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, UiMode,
};
use serde_json::{json, Value};

use support::{
    attach_response, create_response, detach_response, run_headless, serve_connection,
    session_stats_response, write_json, write_session_event, Request,
};

struct MockSupervisor {
    listener: UnixListener,
    /// Every recorded `prompt` request payload (the bare-skill guard proof: a blocked submission
    /// never reaches the wire).
    prompt_requests: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

impl MockSupervisor {
    fn bind(socket: &std::path::Path) -> Self {
        MockSupervisor {
            listener: UnixListener::bind(socket).expect("bind mock socket"),
            prompt_requests: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    fn serve(self) {
        let (stream, _) = self.listener.accept().expect("accept");
        serve_connection(stream, &[], |writer, Request { id, kind, command }| {
            match kind {
                "create" => {
                    write_json(writer, &create_response(id));
                }
                "get_commands" => {
                    // TS `createAgentConnectionCommands`: the skills ride the command catalog as
                    // `skill:<name>` entries with their description and source info.
                    write_json(
                        writer,
                        &json!({
                            "type": "response",
                            "id": id,
                            "command": "get_commands",
                            "success": true,
                            "data": {
                                "commands": [
                                    {
                                        "name": "skill:web-search",
                                        "description": "Search the web for answers",
                                        "source": "skill",
                                        "sourceInfo": {
                                            "path": "/tmp/skills/web-search/SKILL.md",
                                            "source": "local",
                                            "scope": "user",
                                            "origin": "top-level",
                                            "baseDir": "/tmp/skills/web-search",
                                        },
                                    },
                                ]
                            },
                        }),
                    );
                }
                "attach" => {
                    write_json(writer, &attach_response(id, "skills session"));
                }
                "get_session_stats" => {
                    write_json(writer, &session_stats_response(id));
                }
                "detach" => {
                    write_json(writer, &detach_response(id));
                }
                "prompt" => {
                    {
                        let mut requests = self.prompt_requests.lock().expect("prompt recorder");
                        requests.push(command);
                    }
                    write_json(
                        writer,
                        &json!({
                            "type": "response",
                            "id": id,
                            "command": "prompt",
                            "success": true,
                        }),
                    );
                    // A minimal streamed turn: a wrongly-sent prompt still settles (a regression
                    // fails on the recorder, not on a wedged settle gate).
                    write_session_event(writer, &json!({ "type": "turn_start" }));
                    write_session_event(
                        writer,
                        &json!({
                            "type": "message_start",
                            "message": { "role": "user", "content": "asked" },
                        }),
                    );
                    write_session_event(
                        writer,
                        &json!({
                            "type": "message_end",
                            "message": {
                                "role": "assistant",
                                "stopReason": "stop",
                                "content": [{ "type": "text", "text": "the streamed answer" }],
                            },
                        }),
                    );
                    write_session_event(writer, &json!({ "type": "turn_end" }));
                    write_session_event(writer, &json!({ "type": "agent_end" }));
                }
                _ => return false,
            }
            true
        });
    }
}

fn options(socket: PathBuf) -> InteractiveOptions {
    InteractiveOptions {
        client_settings: Some(std::sync::Arc::new(support::FakeClientSettings::default())),
        ..support::options(socket)
    }
}

fn run_plan(steps: Vec<HeadlessStep>) -> Vec<String> {
    let outcome = run_headless(
        HeadlessPlan {
            steps,
            width: 100,
            height: 30,
        },
        options,
        |socket| {
            let supervisor = MockSupervisor::bind(socket);
            move || supervisor.serve()
        },
    );
    outcome.frames
}

/// The same plan run with the mock's prompt recorder: the frames plus every `prompt` request that
/// reached the daemon (the guard's wire proof — a blocked submission stays off the wire).
fn run_plan_with_prompts(steps: Vec<HeadlessStep>) -> (Vec<String>, Vec<Value>) {
    std::env::remove_var("TMUX");
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let supervisor = MockSupervisor::bind(&socket);
    let prompt_requests = std::sync::Arc::clone(&supervisor.prompt_requests);
    let handle = std::thread::spawn(move || supervisor.serve());

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let plan = HeadlessPlan {
        steps,
        width: 100,
        height: 30,
    };
    let outcome = runtime
        .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
        .expect("interactive run");
    handle.join().expect("mock supervisor finished");
    let prompts = prompt_requests
        .lock()
        .expect("prompt recorder lock")
        .clone();
    (outcome.frames, prompts)
}

#[test]
fn skill_commands_surface_in_the_slash_menu() {
    let steps = vec![
        // The command-catalog fetch lands in the background (the attach spawns it); give the fold a
        // beat before typing.
        HeadlessStep::WaitMs(300),
        HeadlessStep::Type("/skill:web".to_string()),
        HeadlessStep::SettleIdle,
        HeadlessStep::WaitMs(100),
    ];
    let frames = run_plan(steps);
    assert!(!frames.is_empty(), "frames were captured");
    let all = frames.join("\n");
    assert!(
        all.contains("skill:web-search"),
        "the skill lists as a slash command: {all}"
    );
    assert!(
        all.contains("Search the web for answers"),
        "the skill description renders: {all}"
    );
    assert!(all.contains("#user"), "the source label renders: {all}");
}

/// The TS default (`enableSkillCommands: true`) applies with no settings
/// seam at all.
#[test]
fn skills_surface_without_a_settings_seam() {
    std::env::remove_var("TMUX");
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let supervisor = MockSupervisor::bind(&socket);
    let handle = std::thread::spawn(move || supervisor.serve());

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let mut opts = options(socket);
    opts.client_settings = None;
    let plan = HeadlessPlan {
        steps: vec![
            HeadlessStep::WaitMs(300),
            HeadlessStep::Type("/skill:web".to_string()),
            HeadlessStep::SettleIdle,
            HeadlessStep::WaitMs(100),
        ],
        width: 100,
        height: 30,
    };
    let outcome = runtime
        .block_on(run_interactive(opts, UiMode::Headless(plan)))
        .expect("interactive run");
    handle.join().expect("mock supervisor finished");
    let all = outcome.frames.join("\n");
    assert!(
        all.contains("skill:web-search"),
        "the TS default lists skills without a settings seam: {all}"
    );
}

#[test]
fn disabled_skill_commands_stay_out_of_the_menu() {
    std::env::remove_var("TMUX");
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let supervisor = MockSupervisor::bind(&socket);
    let handle = std::thread::spawn(move || supervisor.serve());

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let mut opts = options(socket);
    let settings = std::sync::Arc::new(support::FakeClientSettings::new(
        pa_tui::client_settings::ClientSettingsSnapshot {
            enable_skill_commands: false,
            ..Default::default()
        },
    ));
    opts.client_settings = Some(settings);
    let plan = HeadlessPlan {
        steps: vec![
            HeadlessStep::WaitMs(300),
            HeadlessStep::Type("/skill:web".to_string()),
            HeadlessStep::SettleIdle,
            HeadlessStep::WaitMs(100),
        ],
        width: 100,
        height: 30,
    };
    let outcome = runtime
        .block_on(run_interactive(opts, UiMode::Headless(plan)))
        .expect("interactive run");
    handle.join().expect("mock supervisor finished");
    let all = outcome.frames.join("\n");
    assert!(
        !all.contains("skill:web-search"),
        "the setting hides the skill commands: {all}"
    );
}

/// One plain Enter key event (the completion apply, then the submit).
fn enter() -> crossterm::event::KeyEvent {
    crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
    )
}

/// A bare `/skill:<name>` submission never reaches the daemon: the guard restores the draft and
/// the notice names the fix.
#[test]
fn a_bare_skill_submit_shows_the_notice_and_never_sends() {
    let (frames, prompts) = run_plan_with_prompts(vec![
        HeadlessStep::WaitMs(300),
        HeadlessStep::Type("/skill:web".to_string()),
        HeadlessStep::SettleIdle,
        HeadlessStep::Key(enter()),
        HeadlessStep::Key(enter()),
        HeadlessStep::WaitMs(200),
    ]);
    assert!(
        prompts.is_empty(),
        "the bare submission never reached the daemon: {prompts:?}"
    );
    let all = frames.join("\n");
    assert!(
        all.contains("add your request after the skill"),
        "the notice renders: {all}"
    );
    assert!(
        all.contains("make a release of PR #2731"),
        "the notice carries the worked example: {all}"
    );
    let last = frames.last().expect("a frame was captured");
    assert!(
        last.contains("skill:web-search"),
        "the draft restores into the editor: {last}"
    );
}

/// The restored draft keeps the argument position: the trailing space survives, so typed keystrokes
/// become args instead of gluing onto the command name.
#[test]
fn the_bare_skill_guard_restores_into_the_argument_position() {
    let (frames, prompts) = run_plan_with_prompts(vec![
        HeadlessStep::WaitMs(300),
        HeadlessStep::Type("/skill:web".to_string()),
        HeadlessStep::SettleIdle,
        HeadlessStep::Key(enter()),
        HeadlessStep::Key(enter()),
        HeadlessStep::WaitMs(150),
        HeadlessStep::Type("find rust tuis".to_string()),
        HeadlessStep::Key(enter()),
        HeadlessStep::WaitMs(300),
    ]);
    assert_eq!(prompts.len(), 1, "one prompt dispatched: {prompts:?}");
    assert_eq!(
        prompts[0].get("message").and_then(Value::as_str),
        Some("/skill:web-search find rust tuis"),
        "the typed request became the command's args: {prompts:?}"
    );
    let all = frames.join("\n");
    assert!(
        all.contains("add your request after the skill"),
        "the notice rendered before the recovery: {all}"
    );
}

#[test]
fn a_completed_skill_with_args_sends_the_command_and_request() {
    let (frames, prompts) = run_plan_with_prompts(vec![
        HeadlessStep::WaitMs(300),
        HeadlessStep::Type("/skill:web".to_string()),
        HeadlessStep::SettleIdle,
        HeadlessStep::Key(enter()),
        HeadlessStep::Type("find rust tuis".to_string()),
        HeadlessStep::Key(enter()),
        HeadlessStep::WaitMs(300),
    ]);
    assert_eq!(prompts.len(), 1, "one prompt dispatched: {prompts:?}");
    assert_eq!(
        prompts[0].get("message").and_then(Value::as_str),
        Some("/skill:web-search find rust tuis"),
        "the command and the request travel together: {prompts:?}"
    );
    let all = frames.join("\n");
    assert!(
        !all.contains("add your request after the skill"),
        "the with-args submit shows no notice: {all}"
    );
}

/// A `/skill:<name>` the session does not know stays in the sent text, and a
/// notice names it; a known one mid-message raises nothing.
#[test]
fn an_unknown_skill_reference_sends_as_text_with_a_notice() {
    let text = "check /skill:web-search and /skill:nope now";
    let (frames, prompts) = run_plan_with_prompts(vec![
        HeadlessStep::WaitMs(300),
        HeadlessStep::Type(text.to_string()),
        HeadlessStep::Key(enter()),
        HeadlessStep::WaitMs(300),
    ]);
    assert_eq!(prompts.len(), 1, "one prompt dispatched: {prompts:?}");
    assert_eq!(
        prompts[0].get("message").and_then(Value::as_str),
        Some(text),
        "the text travels unchanged: {prompts:?}"
    );
    let all = frames.join("\n");
    assert!(
        all.contains("Unknown skill: /skill:nope") && !all.contains("Unknown skill: /skill:web"),
        "only the unknown reference is named: {all}"
    );
}
