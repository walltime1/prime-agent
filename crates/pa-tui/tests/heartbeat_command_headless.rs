//! Headless e2e for the `/heartbeat` command: a set sends the parsed
//! schedule, instruction, and delivery mode as `heartbeat_set` and renders the
//! daemon's job; `stop` sends the `clear` update.
#![cfg(unix)]
#![warn(clippy::allow_attributes_without_reason)]

mod support;

use std::sync::{Arc, Mutex};

use pa_tui::interactive::{HeadlessPlan, HeadlessStep};
use serde_json::{json, Value};

use support::{
    attach_response, create_response, detach_response, options, respond, run_headless,
    serve_connection, session_stats_response, write_json, MockSupervisor, Request,
};

fn heartbeat_job() -> Value {
    json!({
        "id": "hb-1",
        "status": "active",
        "source": "heartbeat",
        "deliveryMode": "follow_up",
        "activeSessionId": "s1",
        "sessionId": "s1",
        "prompt": "check CI",
        "schedule": { "kind": "interval", "expression": "every 5m", "intervalMs": 300_000 },
        "createdAt": "2026-11-29T00:00:00.000Z",
        "updatedAt": "2026-11-29T00:00:00.000Z",
    })
}

fn serve(supervisor: &MockSupervisor, heartbeat_commands: &Mutex<Vec<Value>>) {
    let (stream, _) = supervisor.listener.accept().expect("accept");
    serve_connection(stream, &[], |writer, Request { id, kind, command }| {
        match kind {
            "create" => write_json(writer, &create_response(id)),
            "attach" => write_json(writer, &attach_response(id, "heartbeat session")),
            "get_session_stats" => write_json(writer, &session_stats_response(id)),
            "detach" => write_json(writer, &detach_response(id)),
            "heartbeat_set" | "heartbeat_update" => {
                heartbeat_commands.lock().expect("lock").push(command);
                let heartbeat = if kind == "heartbeat_set" {
                    heartbeat_job()
                } else {
                    Value::Null
                };
                respond(writer, id, kind, &json!({ "heartbeat": heartbeat }));
            }
            _ => return false,
        }
        true
    });
}

#[test]
fn heartbeat_set_and_stop_reach_the_daemon() {
    let heartbeat_commands = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&heartbeat_commands);
    let outcome = run_headless(
        HeadlessPlan {
            steps: vec![
                HeadlessStep::Submit("/heartbeat every 5m --follow-up check CI".to_string()),
                HeadlessStep::WaitRender {
                    needle: "Heartbeat set".to_string(),
                    timeout_ms: 3_000,
                },
                HeadlessStep::Submit("/heartbeat stop".to_string()),
                HeadlessStep::WaitRender {
                    needle: "No heartbeat to stop".to_string(),
                    timeout_ms: 3_000,
                },
            ],
            width: 120,
            height: 30,
        },
        options,
        move |socket| {
            let supervisor = MockSupervisor::bind(socket);
            move || serve(&supervisor, &recorded)
        },
    );
    let all = outcome.frames.join("\n");
    assert!(
        all.contains("Heartbeat set: every 5m · follow-up · check CI"),
        "the set note rendered:\n{all}"
    );
    let commands: Vec<Value> = heartbeat_commands
        .lock()
        .expect("lock")
        .iter()
        .map(|command| {
            json!({
                "type": command["type"],
                "schedule": command.get("schedule"),
                "prompt": command.get("prompt"),
                "deliveryMode": command.get("deliveryMode"),
                "action": command.get("action"),
            })
        })
        .collect();
    assert_eq!(
        commands,
        vec![
            json!({
                "type": "heartbeat_set",
                "schedule": "every 5m",
                "prompt": "check CI",
                "deliveryMode": "follow_up",
                "action": null,
            }),
            json!({
                "type": "heartbeat_update",
                "schedule": null,
                "prompt": null,
                "deliveryMode": null,
                "action": "clear",
            }),
        ]
    );
}
