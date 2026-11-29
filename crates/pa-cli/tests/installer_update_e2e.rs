//! The `prime-agent update` e2e: self-update is stubbed out in this fork. Every
//! `update` form, including the channel, check, rollback, and archive flags,
//! prints the disabled notice, exits 0, and installs nothing into the sandbox
//! prefix.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

const DISABLED_NOTICE: &str = "Updates are disabled in this fork build; rebuild from source.\n";

fn prime_agent(args: &[&str], home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_prime-agent"));
    command
        .args(args)
        .env("HOME", home)
        .env("PRIME_AGENT_RUST_PREFIX", home.join("prefix/.local"))
        .env("PRIME_AGENT_CODING_AGENT_DIR", home.join(".prime/agent"));
    command
}

#[test]
fn every_update_form_reports_that_updates_are_disabled() {
    let home = tempfile::TempDir::new().expect("temp home");
    let forms: [&[&str]; 8] = [
        &["update"],
        &["update", "--check"],
        &["update", "--version"],
        &["update", "--nightly"],
        &["update", "--stable"],
        &["update", "--check", "--stable"],
        &["update", "--rollback"],
        &[
            "update",
            "--archive",
            "/tmp/payload",
            "--source",
            "https://example.com",
        ],
    ];
    for args in forms {
        let output = prime_agent(args, home.path())
            .output()
            .expect("run the prime-agent binary");
        assert!(output.status.success(), "{args:?} exits 0: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            DISABLED_NOTICE,
            "{args:?} prints exactly the disabled notice"
        );
        assert!(
            !home.path().join("prefix/.local/bin/prime-agent").exists(),
            "{args:?} installs nothing"
        );
    }
}
