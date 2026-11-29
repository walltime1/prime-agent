//! `/heartbeat` command parsing shared by the session engine and the TUI, plus the interval
//! helpers (`every <n><unit>` normalization) the cron scheduler also uses.

pub const DEFAULT_HEARTBEAT_SCHEDULE: &str = "every 5m";
pub const ONE_SECOND_MS: u64 = 1000;
pub const ONE_MINUTE_MS: u64 = 60 * ONE_SECOND_MS;

const DELIVERY_MODE_ERROR: &str = "Heartbeat delivery mode must be \"steer\" or \"follow_up\"";
const USAGE: &str = "Usage: /heartbeat [--every <interval>] [--steer|--follow-up] <instruction>";

/// How a heartbeat prompt is delivered to a busy session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatDelivery {
    Steer,
    FollowUp,
}

impl HeartbeatDelivery {
    /// The daemon wire spelling (`heartbeat_set.delivery_mode`).
    #[must_use]
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Steer => "steer",
            Self::FollowUp => "follow_up",
        }
    }
}

/// A parsed `/heartbeat` command body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeartbeatCommand {
    Status,
    Pause,
    Resume,
    Clear,
    Set {
        schedule: String,
        instruction: String,
        /// `None` keeps the previous mode.
        delivery: Option<HeartbeatDelivery>,
    },
}

#[must_use]
pub fn unit_multiplier(unit: &str, allow_seconds: bool) -> Option<u64> {
    let unit = unit.trim();
    let seconds = allow_seconds && matches!(unit, "s" | "sec" | "secs" | "second" | "seconds");
    if seconds {
        return Some(ONE_SECOND_MS);
    }
    if matches!(unit, "m" | "min" | "mins" | "minute" | "minutes") {
        return Some(ONE_MINUTE_MS);
    }
    if matches!(unit, "h" | "hr" | "hrs" | "hour" | "hours") {
        return Some(60 * ONE_MINUTE_MS);
    }
    if matches!(unit, "d" | "day" | "days") {
        return Some(24 * 60 * ONE_MINUTE_MS);
    }
    None
}

/// `<digits> <unit?>` with the unit optionally attached (`10m`, `10 m`).
#[must_use]
pub fn split_amount_unit(rest: &str) -> Option<(u64, &str)> {
    let rest = rest.trim();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let digits_len = digits.len();
    let unit = rest[digits_len..].trim();
    let amount: u64 = digits.parse().ok()?;
    if !unit.is_empty()
        && !rest[digits_len..].starts_with(char::is_whitespace)
        && !unit.chars().all(|c| c.is_ascii_alphabetic())
    {
        return None;
    }
    Some((amount, unit))
}

#[must_use]
pub fn normalize_heartbeat_schedule(input: Option<&str>) -> String {
    let text = input.map(str::trim).filter(|text| !text.is_empty());
    let Some(text) = text else {
        return DEFAULT_HEARTBEAT_SCHEDULE.to_string();
    };
    if let Some((_, unit)) = split_amount_unit(text) {
        if !unit.is_empty() && unit_multiplier(unit, true).is_some() {
            return format!("every {text}");
        }
    }
    text.to_string()
}

/// Parse a `/heartbeat ...` command body, with or without the `/heartbeat` prefix.
///
/// # Errors
///
/// Returns the user-facing message when the command body is malformed.
pub fn parse_heartbeat_command(input: &str) -> Result<HeartbeatCommand, String> {
    let text = input
        .strip_prefix("/heartbeat")
        .filter(|rest| rest.chars().next().is_none_or(char::is_whitespace))
        .map_or_else(|| input.trim(), str::trim_start);
    if text.is_empty() || text == "status" {
        return Ok(HeartbeatCommand::Status);
    }
    if text == "pause" {
        return Ok(HeartbeatCommand::Pause);
    }
    if text == "resume" {
        return Ok(HeartbeatCommand::Resume);
    }
    if text == "clear" || text == "stop" {
        return Ok(HeartbeatCommand::Clear);
    }
    let leading = consume_delivery_option(text)?;
    let mut delivery = leading.0;
    let rest = leading.1;

    if let Some(option) = consume_every_option(&rest)? {
        let trailing = consume_delivery_option(&option.1)?;
        delivery = trailing.0.or(delivery);
        if trailing.1.is_empty() {
            return Err(USAGE.to_string());
        }
        return Ok(HeartbeatCommand::Set {
            schedule: normalize_heartbeat_schedule(Some(&option.0)),
            instruction: trailing.1,
            delivery,
        });
    }
    if let Some(leading_schedule) = consume_leading_every_schedule(&rest) {
        let trailing = consume_delivery_option(&leading_schedule.1)?;
        delivery = trailing.0.or(delivery);
        if trailing.1.is_empty() {
            return Err(USAGE.to_string());
        }
        return Ok(HeartbeatCommand::Set {
            schedule: normalize_heartbeat_schedule(Some(&leading_schedule.0)),
            instruction: trailing.1,
            delivery,
        });
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return Err(USAGE.to_string());
    }
    Ok(HeartbeatCommand::Set {
        schedule: DEFAULT_HEARTBEAT_SCHEDULE.to_string(),
        instruction: rest.to_string(),
        delivery,
    })
}

fn consume_delivery_option(text: &str) -> Result<(Option<HeartbeatDelivery>, String), String> {
    let mut rest = text.trim().to_string();
    let lower = rest.to_lowercase();
    if lower == "--deliver" || lower.ends_with(" --deliver") {
        return Err(DELIVERY_MODE_ERROR.to_string());
    }
    let mut delivery_mode: Option<HeartbeatDelivery> = None;
    while let Some((mode, remaining)) = consume_leading_delivery_flag(&rest)? {
        delivery_mode = Some(mode);
        rest = remaining.trim().to_string();
    }
    let mut trailing_delivery_mode: Option<HeartbeatDelivery> = None;
    while let Some((mode, remaining)) = consume_trailing_delivery_flag(&rest)? {
        // Consume all trailing flags but keep the rightmost (textually latest).
        trailing_delivery_mode = trailing_delivery_mode.or(Some(mode));
        rest = remaining.trim().to_string();
    }
    Ok((trailing_delivery_mode.or(delivery_mode), rest))
}

fn consume_leading_delivery_flag(
    text: &str,
) -> Result<Option<(HeartbeatDelivery, String)>, String> {
    let trimmed = text.trim_start();
    let Some(after_dash) = trimmed.strip_prefix("--") else {
        return Ok(None);
    };
    if let Some(value) = after_dash.strip_prefix("deliver") {
        let value = value
            .strip_prefix('=')
            .map(String::from)
            .or_else(|| value.strip_prefix(char::is_whitespace).map(String::from))
            .unwrap_or_default();
        if value.is_empty() {
            return Err(DELIVERY_MODE_ERROR.to_string());
        }
        let (token, remainder) = split_first_token(&value);
        let mode = parse_delivery_mode_token(token)?;
        return Ok(Some((mode, remainder.to_string())));
    }
    for (token, mode) in [
        ("steer", HeartbeatDelivery::Steer),
        ("follow-up", HeartbeatDelivery::FollowUp),
        ("follow_up", HeartbeatDelivery::FollowUp),
    ] {
        if let Some(rest) = after_dash.strip_prefix(token) {
            check_standalone(after_dash, token)?;
            return Ok(Some((mode, rest.to_string())));
        }
    }
    Ok(None)
}

fn check_standalone(rest: &str, token: &str) -> Result<(), String> {
    let after = &rest[token.len()..];
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return Err(DELIVERY_MODE_ERROR.to_string());
    }
    Ok(())
}

fn split_first_token(value: &str) -> (&str, &str) {
    match value.find(char::is_whitespace) {
        Some(index) => (&value[..index], value[index..].trim_start()),
        None => (value, ""),
    }
}

fn consume_trailing_delivery_flag(
    text: &str,
) -> Result<Option<(HeartbeatDelivery, String)>, String> {
    let lower = text.to_lowercase();
    if let Some(index) = lower.rfind(" --deliver ") {
        let token = text[index + " --deliver ".len()..].trim();
        if !token.is_empty() && !token.contains(char::is_whitespace) {
            return Ok(Some((
                parse_delivery_mode_token(token)?,
                text[..index].to_string(),
            )));
        }
    }
    if let Some(index) = lower.rfind(" --deliver=") {
        let token = text[index + " --deliver=".len()..].trim();
        if !token.is_empty() && !token.contains(char::is_whitespace) {
            return Ok(Some((
                parse_delivery_mode_token(token)?,
                text[..index].to_string(),
            )));
        }
    }
    for token in ["--follow-up", "--follow_up", "--steer"] {
        if let Some(index) = lower.rfind(&format!(" {token}")) {
            if index + token.len() + 1 == text.len() {
                return Ok(Some((
                    parse_delivery_mode_token(&token[2..])?,
                    text[..index].to_string(),
                )));
            }
        }
    }
    Ok(None)
}

fn parse_delivery_mode_token(token: &str) -> Result<HeartbeatDelivery, String> {
    let normalized = token.to_lowercase().replace('-', "_");
    match normalized.as_str() {
        "steer" => Ok(HeartbeatDelivery::Steer),
        "follow_up" => Ok(HeartbeatDelivery::FollowUp),
        _ => Err(DELIVERY_MODE_ERROR.to_string()),
    }
}

fn consume_every_option(text: &str) -> Result<Option<(String, String)>, String> {
    let trimmed = text.trim_start();
    let Some(rest) = trimmed.strip_prefix("--every") else {
        return Ok(None);
    };
    let rest = match rest.strip_prefix('=') {
        Some(value) => value.to_string(),
        None => match rest.strip_prefix(char::is_whitespace) {
            Some(value) => value.to_string(),
            // No separator: "--everyfoo" is not an every option.
            None if !rest.is_empty() => return Ok(None),
            None => String::new(),
        },
    };
    let (interval, remainder): (String, String) = if let Some(stripped) = rest.strip_prefix('"') {
        match stripped.find('"') {
            Some(index) => (
                stripped[..index].to_string(),
                stripped[index + 1..].to_string(),
            ),
            None => (stripped.to_string(), String::new()),
        }
    } else if let Some(stripped) = rest.strip_prefix('\'') {
        match stripped.find('\'') {
            Some(index) => (
                stripped[..index].to_string(),
                stripped[index + 1..].to_string(),
            ),
            None => (stripped.to_string(), String::new()),
        }
    } else {
        let (token, rest) = split_first_token(&rest);
        (token.to_string(), rest.to_string())
    };
    if interval.is_empty() {
        return Err(USAGE.to_string());
    }
    Ok(Some((interval, remainder.trim_start().to_string())))
}

fn consume_leading_every_schedule(text: &str) -> Option<(String, String)> {
    let lower = text.to_lowercase();
    for prefix in ["every ", "each "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let mut tokens = rest.split_whitespace();
            let first_token = tokens.next()?;
            let (_, unit) = split_amount_unit(first_token)?;
            let (interval, consumed) = if !unit.is_empty() && unit_multiplier(unit, true).is_some()
            {
                (
                    format!("{} {}", prefix.trim(), first_token),
                    prefix.len() + first_token.len(),
                )
            } else if unit.is_empty() {
                let second_token = tokens.next()?;
                if unit_multiplier(second_token, true).is_none() {
                    continue;
                }
                let after_first = &rest[first_token.len()..];
                let ws_len = after_first.len() - after_first.trim_start().len();
                let consumed = prefix.len() + first_token.len() + ws_len + second_token.len();
                (
                    format!("{} {} {}", prefix.trim(), first_token, second_token),
                    consumed,
                )
            } else {
                continue;
            };
            let consumed = consumed.min(text.len());
            let remainder = text[consumed..].trim();
            // Strip a standalone "--" separator, never a flag.
            let remainder = remainder
                .strip_prefix("--")
                .filter(|after| after.is_empty() || after.starts_with(char::is_whitespace))
                .map_or(remainder, str::trim)
                .trim()
                .to_string();
            return Some((interval, remainder));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(
        schedule: &str,
        instruction: &str,
        delivery: Option<HeartbeatDelivery>,
    ) -> HeartbeatCommand {
        HeartbeatCommand::Set {
            schedule: schedule.to_string(),
            instruction: instruction.to_string(),
            delivery,
        }
    }

    #[test]
    fn heartbeat_command_parsing() {
        use HeartbeatDelivery::{FollowUp, Steer};
        let parse = |input: &str| parse_heartbeat_command(input).unwrap();
        assert_eq!(parse("status"), HeartbeatCommand::Status);
        assert_eq!(parse("/heartbeat"), HeartbeatCommand::Status);
        assert_eq!(parse("/heartbeat status"), HeartbeatCommand::Status);
        assert_eq!(parse("/heartbeat pause"), HeartbeatCommand::Pause);
        assert_eq!(parse("/heartbeat resume"), HeartbeatCommand::Resume);
        assert_eq!(parse("/heartbeat stop"), HeartbeatCommand::Clear);
        assert_eq!(
            parse("/heartbeat check the build"),
            set("every 5m", "check the build", None)
        );
        assert_eq!(
            parse("/heartbeat --every 10m keep going"),
            set("every 10m", "keep going", None)
        );
        assert_eq!(
            parse("/heartbeat --every=\"15 m\" watch things"),
            set("every 15 m", "watch things", None)
        );
        assert_eq!(
            parse("/heartbeat every 2h sweep logs"),
            set("every 2h", "sweep logs", None)
        );
        assert_eq!(
            parse("/heartbeat --steer --every 5m ping"),
            set("every 5m", "ping", Some(Steer))
        );
        assert_eq!(
            parse("/heartbeat --every 5m ping --follow-up"),
            set("every 5m", "ping", Some(FollowUp))
        );
        assert_eq!(
            parse("/heartbeat --deliver=steer --every 5m ping"),
            set("every 5m", "ping", Some(Steer))
        );
        assert_eq!(
            parse("/heartbeat --deliver follow_up --every 5m ping"),
            set("every 5m", "ping", Some(FollowUp))
        );
        assert!(parse_heartbeat_command("/heartbeat --every 10m").is_err());
    }

    #[test]
    fn deliver_flag_before_leading_every_schedule() {
        assert_eq!(
            parse_heartbeat_command("--deliver follow_up every 5m check CI").unwrap(),
            set("every 5m", "check CI", Some(HeartbeatDelivery::FollowUp))
        );
    }

    #[test]
    fn detached_interval_units_and_non_unit_words() {
        assert_eq!(
            parse_heartbeat_command("/heartbeat every 5 m check CI").unwrap(),
            set("every 5 m", "check CI", None)
        );
        assert_eq!(
            parse_heartbeat_command("/heartbeat --steer every 10 minutes look around").unwrap(),
            set(
                "every 10 minutes",
                "look around",
                Some(HeartbeatDelivery::Steer)
            )
        );
        assert_eq!(
            parse_heartbeat_command("/heartbeat every 5 dogs bark").unwrap(),
            set("every 5m", "every 5 dogs bark", None)
        );
    }
}
