//! Reset deadlines from native session-limit failures, never from account usage.
use super::*;
use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, TimeZone, Utc};
use regex::Regex;
use std::sync::LazyLock;

pub(super) fn recognized(text: &str) -> bool {
    [
        "you've hit your session limit",
        "you’ve hit your session limit",
        "session limit reached",
        "session_limit",
    ]
    .iter()
    .any(|pattern| text.contains(pattern))
}

pub(super) fn zai_reset(error: &Value) -> Option<f64> {
    if error["source"] != "provider_hook"
        || error["type"] != "StopFailure"
        || error["zai_hook_evidence"] == false
    {
        return None;
    }
    // Older hook records omit the native fields. When present, only evidence
    // consistent with this quota error can authorize its inferred deadline.
    for key in ["native_error_type", "native_error_code"] {
        if error.get(key).is_some_and(|value| {
            !matches!(
                value.as_str(),
                Some(
                    "" | "429" | "1308" | "rate_limit" | "rate_limit_error"
                        | "session_limit" | "session_limit_error"
                )
            )
        }) {
            return None;
        }
    }
    static RESET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\AAPI Error: Request rejected \(429\) · \[1308\]",
            r"\[Usage limit reached for 5 hour\. Your limit will reset at ",
            r"([0-9]{4}-[0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}:[0-9]{2})\]",
            r"(?:\[[A-Za-z0-9_-]{1,128}\])?\z",
        ))
        .unwrap()
    });
    let timestamp = RESET.captures(string(error, "detail").trim())?;
    let local = NaiveDateTime::parse_from_str(&timestamp[1], "%Y-%m-%d %H:%M:%S").ok()?;
    // Z.AI's unzoned 1308 timestamp matches its Coding Plan quota epoch in UTC+08:00.
    let zone = FixedOffset::east_opt(8 * 3600)?;
    Some(zone.from_local_datetime(&local).single()?.timestamp() as f64)
}

fn clock_reset<T: TimeZone>(zone: T, at: f64, hour: u32, minute: u32) -> Option<f64> {
    let observed = DateTime::<Utc>::from_timestamp(at.floor() as i64, 0)?.with_timezone(&zone);
    let date = observed.date_naive();
    let local = date.and_hms_opt(hour, minute, 0)?;
    // A repeated wall-clock hour or a missing DST hour is not an exact deadline.
    let reset = zone.from_local_datetime(&local).single()?.timestamp() as f64;
    if reset + 60.0 >= at {
        return Some(reset);
    }
    let tomorrow = date.succ_opt()?.and_hms_opt(hour, minute, 0)?;
    Some(zone.from_local_datetime(&tomorrow).single()?.timestamp() as f64)
}

/// The native Codex upsell also says "credits". Only its complete reset
/// notice, from the agent's own failure channel, proves a temporary limit.
pub(super) fn codex_reset(error: &Value) -> Option<f64> {
    if !matches!(string(error, "source"), "codex_native_log" | "codex_native_transcript")
        || error["type"] != "StopFailure"
        || !matches!(string(error, "error_kind"), "quota" | "session_limit" | "rate_limit" | "provider")
        || ["native_error_type", "native_error_code"].iter().any(|key|
            error.get(*key).is_some_and(|value| !matches!(value.as_str(), Some("" | "429" | "usage_limit_reached"))))
    {
        return None;
    }
    static RESET: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(
        r"\AYou['’]ve hit your usage limit\. Visit https://chatgpt\.com/settings/usage ",
        r"to purchase more credits or try again at ",
        r"(?:([A-Z][a-z]+) ([0-9]{1,2})(?:st|nd|rd|th)?, ([0-9]{4}) )?",
        r"([0-9]{1,2}):([0-9]{2}) (AM|PM)\.\z"
    )).unwrap());
    let fields = RESET.captures(string(error, "detail").trim())?;
    let at = error["at"].as_f64().filter(|v| v.is_finite() && *v > 0.0)?;
    let hour: u32 = fields[4].parse().ok()?;
    if !(1..=12).contains(&hour) { return None; }
    let hour = hour % 12 + if &fields[6] == "PM" { 12 } else { 0 };
    let minute = fields[5].parse().ok()?;
    let reset = if fields.get(1).is_some() {
        let date = format!("{} {} {}", &fields[1], &fields[2], &fields[3]);
        let date = chrono::NaiveDate::parse_from_str(&date, "%B %d %Y")
            .or_else(|_| chrono::NaiveDate::parse_from_str(&date, "%b %d %Y")).ok()?;
        Local.from_local_datetime(&date.and_hms_opt(hour, minute, 0)?).single()?.timestamp() as f64
    } else {
        clock_reset(Local, at, hour, minute)?
    };
    (reset > at).then_some(reset)
}

pub(super) fn reset_at(error: &Value) -> Option<f64> {
    if let Some(time) = error["reset_at"]
        .as_f64()
        .filter(|v| v.is_finite() && *v > 0.0)
    {
        return Some(time);
    }
    codex_reset(error)
        .or_else(|| zai_reset(error))
        .or_else(|| reported_clock(error))
        .or_else(|| {
            error["retry_not_before"]
                .as_f64()
                .filter(|v| v.is_finite() && *v > 0.0)
        })
}

fn reported_clock(error: &Value) -> Option<f64> {
    static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bresets\s+(\d{1,2})(?::(\d{2}))?\s*(am|pm)?(?:\s*\(([^)\r\n]+)\))?\s*$")
            .unwrap()
    });
    let at = error["at"].as_f64().filter(|v| v.is_finite() && *v > 0.0)?;
    let text = string(error, "detail").trim();
    let clock = CLOCK.captures(text)?;
    let mut hour: u32 = clock[1].parse().ok()?;
    let minute = clock.get(2).map_or(Some(0), |v| v.as_str().parse().ok())?;
    if let Some(period) = clock.get(3) {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12
            + if period.as_str().eq_ignore_ascii_case("pm") {
                12
            } else {
                0
            };
    } else if clock.get(2).is_none() {
        return None;
    }
    if let Some(zone) = clock.get(4) {
        // Honor the provider's timezone, including when observing a remote host.
        clock_reset(
            zone.as_str().parse::<chrono_tz::Tz>().ok()?,
            at,
            hour,
            minute,
        )
    } else {
        clock_reset(Local, at, hour, minute)
    }
}

pub(super) fn enrich(error: &mut Value) {
    if error["error_kind"] == "session_limit" {
        if let Some(reset) = reset_at(error) {
            error["reset_at"] = json!(reset);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn error(detail: &str, at: &str) -> Value {
        json!({"detail":detail,"at":DateTime::parse_from_rfc3339(at).unwrap().timestamp() as f64})
    }
    #[test]
    fn native_codex_deadline_requires_the_whole_failure() {
        let notice = "You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase more credits or try again at Dec 27th, 2026 12:58 AM.";
        let expected = Local.with_ymd_and_hms(2026, 12, 27, 0, 58, 0).unwrap().timestamp() as f64;
        for source in ["codex_native_log", "codex_native_transcript"] {
            let error = provider_errors::event("failure", expected-3600.0, notice, source);
            assert_eq!(recovery::class(&error), "session_limit");
            assert_eq!(reset_at(&error), Some(expected));
            for (field, value) in [("detail", json!(format!("{notice} billing failed"))),
                ("source",json!("provider_hook")), ("native_error_type",json!("invalid_request_error")),
                ("at",json!(expected)),("detail",json!(notice.replace("Dec 27th","Feb 31st")))] {
                let mut other = error.clone();
                other[field]=value;
                assert_eq!(recovery::class(&other), "manual");
            }
        }
    }
    #[test]
    fn provider_clock_uses_event_date_zone_and_midnight_rollover() {
        for (text, at, reset) in [
            (
                "You've hit your session limit · resets 2:10pm (Europe/Moscow)",
                "2026-10-10T08:37:11Z",
                "2026-10-10T11:10:00Z",
            ),
            (
                "You've hit your session limit · resets 12am (Europe/Moscow)",
                "2026-10-10T20:00:00Z",
                "2026-10-10T21:00:00Z",
            ),
            (
                "You've hit your session limit · resets 00:10 (Asia/Tokyo)",
                "2026-10-10T16:00:00Z",
                "2026-10-11T15:10:00Z",
            ),
            (
                "You've hit your session limit · resets 12pm (UTC)",
                "2026-10-10T08:00:00Z",
                "2026-10-10T12:00:00Z",
            ),
            (
                "You've hit your session limit · resets 2:10pm (Europe/Moscow)",
                "2026-10-10T11:10:20Z",
                "2026-10-10T11:10:00Z",
            ),
        ] {
            assert_eq!(
                reset_at(&error(text, at)),
                Some(DateTime::parse_from_rfc3339(reset).unwrap().timestamp() as f64),
                "{text}"
            );
        }
    }
    #[test]
    fn unknown_or_ambiguous_deadlines_are_not_guessed() {
        for text in [
            "Try after reset",
            "resets 13pm (UTC)",
            "resets 25:10 (UTC)",
            "resets 2:70pm (UTC)",
            "resets 2pm (Unknown/Zone)",
            "resets 2pm (PST)",
            "resets 2 (UTC)",
            "resets 2pm tomorrow (UTC)",
            "resets 2pm (UTC) quoted prose",
        ] {
            assert_eq!(
                reset_at(&error(text, "2026-10-10T08:00:00Z")),
                None,
                "{text}"
            );
        }
        for (text, at) in [
            ("resets 1:30am (America/New_York)", "2026-11-01T04:00:00Z"),
            ("resets 2:30am (America/New_York)", "2026-03-08T05:00:00Z"),
        ] {
            assert_eq!(reset_at(&error(text, at)), None);
        }
    }
    #[test]
    fn reset_clock_is_distinct_from_a_short_retry_after() {
        let mut failure = error(
            "You've hit your session limit · resets 2:10pm (Europe/Moscow)",
            "2026-10-10T08:37:11Z",
        );
        failure["retry_not_before"] = json!(failure["at"].as_f64().unwrap() + 30.0);
        assert_eq!(
            reset_at(&failure),
            Some(
                DateTime::parse_from_rfc3339("2026-10-10T11:10:00Z")
                    .unwrap()
                    .timestamp() as f64
            )
        );
        failure["detail"] = json!("You've hit your session limit");
        assert_eq!(reset_at(&failure), failure["retry_not_before"].as_f64());
    }
}
