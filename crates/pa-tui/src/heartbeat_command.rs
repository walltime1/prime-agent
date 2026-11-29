//! `/heartbeat` argument parsing: the client mirror of the engine's
//! `parse_heartbeat_command` (the TUI cannot link the session engine), mapped
//! onto the daemon's `heartbeat_get` / `heartbeat_set` / `heartbeat_update`.

const USAGE: &str = "Usage: /heartbeat [every <interval>] [--steer|--follow-up] <instruction>";

/// A parsed `/heartbeat` suffix.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum HeartbeatCommand {
    Status,
    /// `pause` / `resume` / `clear` (the daemon's `heartbeat_update` action).
    Update(HeartbeatUpdateAction),
    Set {
        /// The schedule text the daemon normalizes; empty means its default.
        schedule: String,
        instruction: String,
        /// `steer` / `follow_up`, or `None` to keep the previous mode.
        delivery_mode: Option<&'static str>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeartbeatUpdateAction {
    Pause,
    Resume,
    Clear,
}

impl HeartbeatUpdateAction {
    pub(crate) fn as_wire(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Clear => "clear",
        }
    }
}

/// Parse the trimmed arguments after `/heartbeat`.
pub(crate) fn parse_heartbeat_command(args: &str) -> Result<HeartbeatCommand, String> {
    let args = args.trim();
    match args {
        "" | "status" => return Ok(HeartbeatCommand::Status),
        "pause" => return Ok(HeartbeatCommand::Update(HeartbeatUpdateAction::Pause)),
        "resume" => return Ok(HeartbeatCommand::Update(HeartbeatUpdateAction::Resume)),
        "stop" | "clear" => return Ok(HeartbeatCommand::Update(HeartbeatUpdateAction::Clear)),
        _ => {}
    }
    let mut delivery_mode = None;
    let mut schedule = String::new();
    let mut rest = args;
    loop {
        let (word, tail) = split_first_word(rest);
        match word {
            "--steer" => delivery_mode = Some("steer"),
            "--follow-up" => delivery_mode = Some("follow_up"),
            "every" | "--every" if schedule.is_empty() => {
                let (interval, after) = split_first_word(tail);
                if interval.is_empty() || !interval.starts_with(|c: char| c.is_ascii_digit()) {
                    return Err(USAGE.to_string());
                }
                // `every 5 m`: a detached unit word belongs to the interval.
                let (unit, after_unit) = split_first_word(after);
                let interval_is_bare_number = interval.chars().all(|c| c.is_ascii_digit());
                if interval_is_bare_number && is_interval_unit(unit) {
                    schedule = format!("every {interval} {unit}");
                    rest = after_unit;
                } else {
                    schedule = format!("every {interval}");
                    rest = after;
                }
                continue;
            }
            _ => break,
        }
        rest = tail;
    }
    let instruction = rest.trim();
    if instruction.is_empty() {
        return Err(USAGE.to_string());
    }
    Ok(HeartbeatCommand::Set {
        schedule,
        instruction: instruction.to_string(),
        delivery_mode,
    })
}

fn split_first_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    text.split_once(char::is_whitespace).unwrap_or((text, ""))
}

fn is_interval_unit(word: &str) -> bool {
    matches!(
        word,
        "s" | "sec"
            | "secs"
            | "second"
            | "seconds"
            | "m"
            | "min"
            | "mins"
            | "minute"
            | "minutes"
            | "h"
            | "hr"
            | "hrs"
            | "hour"
            | "hours"
            | "d"
            | "day"
            | "days"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn management_words_map_to_status_and_update_actions() {
        assert_eq!(parse_heartbeat_command(""), Ok(HeartbeatCommand::Status));
        assert_eq!(
            parse_heartbeat_command("status"),
            Ok(HeartbeatCommand::Status)
        );
        assert_eq!(
            parse_heartbeat_command("stop"),
            Ok(HeartbeatCommand::Update(HeartbeatUpdateAction::Clear))
        );
        assert_eq!(
            parse_heartbeat_command("pause"),
            Ok(HeartbeatCommand::Update(HeartbeatUpdateAction::Pause))
        );
    }

    #[test]
    fn set_parses_interval_and_delivery_options_in_any_order() {
        assert_eq!(
            parse_heartbeat_command("every 5m --follow-up check CI"),
            Ok(HeartbeatCommand::Set {
                schedule: "every 5m".to_string(),
                instruction: "check CI".to_string(),
                delivery_mode: Some("follow_up"),
            })
        );
        assert_eq!(
            parse_heartbeat_command("--steer every 10 minutes look around"),
            Ok(HeartbeatCommand::Set {
                schedule: "every 10 minutes".to_string(),
                instruction: "look around".to_string(),
                delivery_mode: Some("steer"),
            })
        );
        assert_eq!(
            parse_heartbeat_command("check the build"),
            Ok(HeartbeatCommand::Set {
                schedule: String::new(),
                instruction: "check the build".to_string(),
                delivery_mode: None,
            })
        );
    }

    #[test]
    fn set_without_an_instruction_is_a_usage_error() {
        assert_eq!(parse_heartbeat_command("every 5m"), Err(USAGE.to_string()));
        assert_eq!(
            parse_heartbeat_command("every soon do it"),
            Err(USAGE.to_string())
        );
    }
}
