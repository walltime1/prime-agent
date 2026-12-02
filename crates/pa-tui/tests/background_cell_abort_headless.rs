//! Headless e2e for the idle backgrounded-cell cancel: a single Escape or
//! Ctrl+C on an idle session sends the scoped `abort`, like the press that
//! stops a foreground cell, and a stopped cell is noted.
#![cfg(unix)]
// The headless harness's serve/setup helpers exceed the 100-line lint; the
// file-level allow matches the other daemon e2e suites.
#![allow(clippy::too_many_lines)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use pa_tui::interactive::{
    run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, ModelSelection,
    SessionSelection, UiMode,
};
use serde_json::{json, Value};

/// A recording mock supervisor: every command line lands in the log.
struct RecordingSupervisor {
    listener: UnixListener,
    commands: Arc<Mutex<Vec<Value>>>,
}

impl RecordingSupervisor {
    fn bind(socket: &std::path::Path) -> Self {
        Self {
            listener: UnixListener::bind(socket).expect("bind mock socket"),
            commands: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Serve one connection. The hello advertises the scoped-abort
    /// capability, so the gate under test is the gesture, never the peer.
    fn serve(self) -> Arc<Mutex<Vec<Value>>> {
        let commands = Arc::clone(&self.commands);
        let served = Arc::clone(&commands);
        std::thread::spawn(move || {
            let (stream, _) = self.listener.accept().expect("accept mock");
            let write_stream = stream.try_clone().expect("clone mock socket");
            let mut writer = write_stream;
            let mut reader = BufReader::new(stream);
            write_json(
                &mut writer,
                &json!({
                    "type": "daemon_hello",
                    "protocol": { "name": "prime-agent.daemon", "version": 7 },
                    "serverCapabilities": ["background_cell_abort"],
                    "clientId": "mock",
                }),
            );
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let Ok(envelope) = serde_json::from_str::<Value>(line.trim()) else {
                    continue;
                };
                commands
                    .lock()
                    .expect("command log")
                    .push(envelope.get("command").cloned().unwrap_or(Value::Null));
                let id = envelope.get("id").and_then(Value::as_str).unwrap_or("");
                let command_type = envelope
                    .get("command")
                    .and_then(|command| command.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let data = match command_type.as_str() {
                    "create" => json!({
                        "activeSessionId": "s1", "id": "s1",
                        "sessionId": "sess-1", "sessionFile": "/tmp/sess-1.jsonl",
                    }),
                    "attach" => json!({
                        "protocol": { "name": "prime-agent.daemon", "version": 7 },
                        "activeSessionId": "s1",
                        "snapshot": {
                            "activeSessionId": "s1",
                            "summary": { "id": "s1", "cwd": "/tmp" },
                            "state": {
                                "activeSessionId": "s1",
                                "cwd": "/tmp",
                                "sessionId": "sess-1",
                                "sessionName": "cell cancel",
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
                    }),
                    "get_commands" => json!({ "commands": [] }),
                    "get_session_stats" => json!({
                        "contextUsage": { "tokens": 1200, "contextWindow": 200_000 },
                        "cost": 0.01,
                    }),
                    "abort" => json!({ "stoppedBackgroundCell": true }),
                    _ => json!({}),
                };
                write_json(
                    &mut writer,
                    &json!({
                        "type": "response",
                        "id": id,
                        "command": command_type,
                        "success": true,
                        "data": data,
                    }),
                );
            }
        });
        served
    }
}

fn write_json(writer: &mut UnixStream, value: &Value) {
    let mut line = serde_json::to_string(value).expect("serialize mock frame");
    line.push('\n');
    writer.write_all(line.as_bytes()).expect("write mock frame");
    writer.flush().expect("flush mock frame");
}

fn esc() -> HeadlessStep {
    HeadlessStep::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
}

fn ctrl_c() -> HeadlessStep {
    HeadlessStep::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))
}

fn run_plan(steps: Vec<HeadlessStep>) -> (Vec<String>, Arc<Mutex<Vec<Value>>>) {
    std::env::remove_var("TMUX");
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let supervisor = RecordingSupervisor::bind(&socket);
    let commands = supervisor.serve();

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
    (outcome.frames, commands)
}

fn options(socket: PathBuf) -> InteractiveOptions {
    InteractiveOptions {
        socket_path: socket,
        cwd: PathBuf::from("/tmp"),
        session_dir: None,
        script_path: None,
        model_selection: ModelSelection::default(),
        model_catalog: Vec::new(),
        model_configured_providers: std::collections::HashSet::default(),
        model_recent_models: Vec::new(),
        default_thinking_level: None,
        no_session: false,
        session: SessionSelection::New,
        initial_message: None,
        show_images: true,
        mermaid_mode: pa_tui::markdown::MermaidMode::default(),
        fullscreen_mouse: true,
        theme: "prime".to_string(),
        code_block_indent: "  ".to_string(),
        tree_filter_mode: String::new(),
        branch_summary_skip_prompt: false,
        version: "0.0.0".to_string(),
        onboarding: None,
        telemetry_disabled: None,
        client_auth: None,
        provider_auth: None,
        telemetry: None,
        keybindings: pa_tui::keybindings::KeybindingsManager::new(),
        session_rlm_depth: None,
        prompt_stash: std::sync::Arc::default(),
        session_has_children: false,
        restore_dock_focus: false,
        client_settings: Some(std::sync::Arc::new(StubSettings)),
    }
}

/// A minimal settings seam for the harness: every getter returns its TS default, writes succeed
/// without persistence.
struct StubSettings;

impl pa_tui::client_settings::ClientSettings for StubSettings {
    fn snapshot(&self) -> pa_tui::client_settings::ClientSettingsSnapshot {
        pa_tui::client_settings::ClientSettingsSnapshot::default()
    }

    fn apply(&self, _update: pa_tui::client_settings::ClientSettingUpdate) -> Result<()> {
        Ok(())
    }
}

fn scoped_aborts(commands: &Arc<Mutex<Vec<Value>>>) -> Vec<Value> {
    commands
        .lock()
        .expect("command log")
        .iter()
        .filter(|command| {
            command.get("type").and_then(Value::as_str) == Some("abort")
                && command.get("scope").and_then(Value::as_str) == Some("background_cell")
        })
        .cloned()
        .collect()
}

/// One idle Escape stops the parked cell, and the response's
/// stopped-report lands as a note.
#[test]
fn one_escape_stops_the_parked_cell_and_reports_it() {
    let steps = vec![HeadlessStep::WaitMs(300), esc(), HeadlessStep::WaitMs(400)];
    let (frames, commands) = run_plan(steps);
    let aborts = scoped_aborts(&commands);
    assert_eq!(
        aborts.len(),
        1,
        "the one Escape sent the scoped abort: {aborts:?}"
    );
    let last = frames.last().expect("the run captured frames");
    assert!(
        last.contains("the backgrounded cell was stopped"),
        "the response's stopped-report lands as a note: {last}"
    );
}

/// One idle Ctrl+C stops the parked cell too.
#[test]
fn one_ctrl_c_stops_the_parked_cell() {
    let steps = vec![
        HeadlessStep::WaitMs(300),
        ctrl_c(),
        HeadlessStep::WaitMs(400),
    ];
    let (_frames, commands) = run_plan(steps);
    let aborts = scoped_aborts(&commands);
    assert_eq!(
        aborts.len(),
        1,
        "the one Ctrl+C sent the scoped abort: {aborts:?}"
    );
}
