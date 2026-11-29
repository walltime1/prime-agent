//! The self-update command core: the nightly-switch confirmation, the
//! staged-activation update, and the completed-run channel persist.
//! `prime-agent update` and `prime-agent package update`'s self target
//! both run this one body, so the two entry points cannot diverge.

use pa_core::update::version::UpdateChannel;

/// One parsed self-update invocation: `prime-agent update`'s options or the
/// `package update` self target's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelfUpdateOptions {
    pub force: bool,
    pub rollback: bool,
    pub channel: Option<UpdateChannel>,
    /// The manual/direct install payload (`prime-agent update --archive`).
    pub archive: Option<std::path::PathBuf>,
    /// The `http(s)://` origin recorded as the release's install source.
    pub source: Option<String>,
}

/// The settings `UpdateChannel` in the update vocabulary's wire name ("stable"/"nightly") — both
/// entries read and persist one format.
pub fn settings_channel_wire_name(channel: pa_core::settings::UpdateChannel) -> &'static str {
    UpdateChannel::wire_name(match channel {
        pa_core::settings::UpdateChannel::Stable => UpdateChannel::Stable,
        pa_core::settings::UpdateChannel::Nightly => UpdateChannel::Nightly,
    })
}

/// The nightly-switch confirmation: warn, then confirm unless `--force`. A decline
/// changes nothing. Returns the abort exit code (75 for the interactive child,
/// else 1) or `None`.
pub fn confirm_nightly_switch(
    force: bool,
    channel: Option<UpdateChannel>,
    persisted_wire: Option<&str>,
    stdin_is_terminal: bool,
) -> Option<i32> {
    if channel != Some(UpdateChannel::Nightly) || persisted_wire == Some("nightly") {
        return None;
    }
    println!(
        "Nightly releases are unreleased Prime Agent builds. They can be broken, and a broken update can leave Prime Agent unusable until you roll back or reinstall."
    );
    let abort_code = if std::env::var(crate::public_command::SELF_UPDATE_INTERACTIVE_CHILD_ENV)
        .as_deref()
        == Ok("1")
    {
        75
    } else {
        1
    };
    if !force {
        if !stdin_is_terminal {
            eprintln!(
                "Switching to the nightly channel needs confirmation. Re-run with --force to proceed."
            );
            return Some(abort_code);
        }
        if !crate::daemon_discovery::stop::prompt_yes_no(
            "Switching to the nightly channel and continue with the update?",
        ) {
            println!("Update cancelled. Nothing was changed.");
            return Some(abort_code);
        }
    }
    None
}

/// Self-update is stubbed out in this fork: `package update`'s self target reports that
/// updates are disabled and succeeds without touching the install.
pub fn run(_options: &SelfUpdateOptions, _persisted_wire: Option<&str>) -> i32 {
    println!("Updates are disabled in this fork build; rebuild from source.");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A non-tty stdin: the shell caller's confirm path.
    const NON_TTY: bool = false;

    #[test]
    fn a_nightly_switch_needs_confirmation_on_a_non_tty_run() {
        let abort =
            confirm_nightly_switch(false, Some(UpdateChannel::Nightly), Some("stable"), NON_TTY);
        assert_eq!(abort, Some(1), "an unconfirmed switch aborts with failure");
        // Already on the nightly channel: no switch, no confirmation.
        assert_eq!(
            confirm_nightly_switch(
                false,
                Some(UpdateChannel::Nightly),
                Some("nightly"),
                NON_TTY
            ),
            None
        );
        // The stable channel and no explicit channel never confirm.
        assert_eq!(
            confirm_nightly_switch(false, Some(UpdateChannel::Stable), Some("stable"), NON_TTY),
            None
        );
        assert_eq!(confirm_nightly_switch(false, None, None, NON_TTY), None);
    }

    #[test]
    fn force_confirms_the_switch_without_a_tty() {
        assert_eq!(
            confirm_nightly_switch(true, Some(UpdateChannel::Nightly), Some("stable"), NON_TTY),
            None,
            "--force is how a scripted switch skips the confirmation"
        );
    }

    #[test]
    fn the_settings_wire_name_matches_the_update_vocabulary() {
        assert_eq!(
            settings_channel_wire_name(pa_core::settings::UpdateChannel::Stable),
            "stable"
        );
        assert_eq!(
            settings_channel_wire_name(pa_core::settings::UpdateChannel::Nightly),
            "nightly"
        );
    }
}
