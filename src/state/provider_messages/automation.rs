//! Recorded ChatGPT task facts. Only completed native connector calls on the
//! selected thread qualify. Never parse tool text, instructions or agent prose.
use super::*;
use chrono::DateTime;

// Only report the cadence when the connector supplied a VEVENT. Never
// calculate the next date locally or forward arbitrary calendar fields.
fn repeating(schedule: &str) -> Option<bool> {
    let mut lines = schedule.trim().lines();
    if lines.next()? != "BEGIN:VEVENT" || lines.next_back()? != "END:VEVENT" {
        return None;
    }
    let mut start = false;
    for line in lines {
        match line.split([':', ';']).next()? {
            "RRULE" | "RDATE" => return Some(true),
            "DTSTART" => start = true,
            _ => (),
        }
    }
    start.then_some(false)
}

pub(super) fn snapshot(event: &Value, thread: &str, since: f64) -> Option<Value> {
    let payload = &event["payload"];
    let item = &payload["item"];
    if event["type"] != "event_msg"
        || payload["type"] != "item_completed"
        || payload["thread_id"] != thread
        || item["type"] != "McpToolCall"
        || item["server"] != "codex_apps"
        || !matches!(
            string(item, "tool"),
            "automations.create" | "automations.update"
        )
        || item["status"] != "completed"
    {
        return None;
    }
    let at = payload["completed_at_ms"].as_i64()?;
    if at <= 0 || (at as f64) < since * 1000.0 {
        return None;
    }
    let result = &item["result"];
    if result["isError"] != false {
        return None;
    }
    // Codex can wrap the connector's MCP envelope in its own tool result.
    let data = &result["structuredContent"];
    let data = if let Some(inner) = data.get("structuredContent") {
        if data["isError"] != false {
            return None;
        }
        inner
    } else {
        data
    };
    let task = &data["automation"];
    let id = string(task, "id");
    let key = id.strip_prefix("Automation_")?;
    if data["success"] != true
        || data["automation_id"] != id
        || !(1..=128).contains(&key.len())
        || !key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return None;
    }
    let title = string(task, "title").trim();
    if title.is_empty() || title.len() > 512 || title.chars().any(char::is_control) {
        return None;
    }
    let status = match (
        string(task, "schedule_status"),
        task["is_enabled"].as_bool(),
    ) {
        ("completed", _) => "completed",
        ("active", Some(true)) => "scheduled",
        ("paused" | "disabled", Some(false)) => "paused",
        _ => "unknown",
    };
    let time = |key| {
        DateTime::parse_from_rfc3339(string(task, key))
            .ok()
            .map(|t| t.timestamp_millis())
    };
    // This is a display projection, never a request to reconstruct the job.
    // In particular, do not forward its prompt, environment, arguments or result.
    Some(json!({
        "id":id, "title":title, "recorded_ms":at, "status":status,
        "next_ms":time("next_run_time"), "last_ms":time("last_run_time"),
        "repeating":repeating(string(task,"schedule"))
    }))
}
