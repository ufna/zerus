//! A clarification can keep the *opening* desktop request available for
//! Windows setup on its original Codex turn. It never becomes a person
//! request. Keep one opening and one latest witness, without prompt text.
use super::*;
use crate::{
    caller::session_identity,
    config::Config,
    desktop::person_mark::{Mark, TURN_MS},
};
use std::time::{Duration, Instant};

type Pending = (String, Value, Mark);

fn live(record: &Value, opening: &Value) -> bool {
    let turn = &opening["turn"];
    record["agent"] == "codex"
        && record["state"] != "archived"
        && record["main_done"] == false
        && turn["origin"] == "desktop"
        && turn["run_id"] == record["run_id"]
        && turn["conversation_id"] == record["conversation_id"]
        && turn["setup_session"] == session_identity(record)
        && opening["session_id"] == record["session_id"]
        && opening["name"] == record["name"]
        && opening["transcript"] == record["transcript"]
        && current_turn_identity(record).is_some_and(|id| turn["native_turn"] == id)
}

fn submitted(record: &Value, receipt: &Value) -> bool {
    receipt["transport"] == "terminal"
        && receipt["status"] == "submitted"
        && receipt["delivery"].is_null()
        && receipt["conversation_id"] == record["conversation_id"]
        && receipt["sender"].is_null()
        && receipt["origin"].is_null()
        && receipt["first_message"] == false
}

/// Capture only an already witnessed opening, or a completed link to it.
/// A second input that overtakes either witness cannot carry that link on.
pub(super) fn candidate(record: &Value, next: &Value) -> Option<Value> {
    if record["agent"] != "codex"
        || record["activity"] != "busy"
        || next["transport"] != "terminal"
        || !next["sender"].is_null()
        || !next["origin"].is_null()
        || next["conversation_id"] != record["conversation_id"]
        || record[SPENT] != record["input_pending_request"]
        || record["input_seen_at"].as_f64()? >= next["submitted_at"].as_f64()?
    {
        return None;
    }
    let opening = if record[FIELD].is_object() {
        let turn = &record[FIELD];
        if turn["request_id"] != record[SPENT] || !turn["setup_session"].is_string() {
            return None;
        }
        let original = input::acceptance::pending_receipt_of(record)?;
        if !submitted(record, &original) || !delivered(record, &original, &turn["native_turn"]) {
            return None;
        }
        json!({"turn":turn,"name":record["name"],"agent":"codex","session_id":record["session_id"],
            "run_id":record["run_id"],"conversation_id":record["conversation_id"],"transcript":record["transcript"],
            "input_pending_request":record["input_pending_request"],"input_pending_at":record["input_pending_at"],
            "input_pending_digest":record["input_pending_digest"],"input_pending_text_sha256":record["input_pending_text_sha256"],
            "machine":original["graph_target"]["endpoint"]["machine"]})
    } else {
        let earlier = &record[SETUP];
        if !complete(record, earlier) {
            return None;
        }
        earlier["opening"].clone()
    };
    (live(record, &opening)
        && next["request_id"] != opening["input_pending_request"]
        && next["request_id"] != record[SPENT]
        && next["graph_target"]["endpoint"]["machine"] == opening["machine"]
        && opening["machine"].is_string())
    .then_some(opening)
}

/// The synchronous main hook runs before the user item is appended. It may
/// arrive inside a tool call. No caller can use this intermediate record.
pub(super) fn accept_hook(
    record: &mut Value,
    event: &Value,
    before: &Before,
    pending: Option<&Pending>,
) -> bool {
    let Some((id, receipt, mark)) = pending else {
        return false;
    };
    let link = &record[SETUP];
    let opening = &link["opening"];
    let Some(at) = record["input_pending_at"].as_f64() else {
        return false;
    };
    if event["hook_event_name"] != "UserPromptSubmit"
        || !main_event(record, event)
        || event["session_id"] != record["conversation_id"]
        || !string(event, "keep_warm").is_empty()
        || !live(record, opening)
        || record["input_pending_request"] != id.as_str()
        || !submitted(record, receipt)
        || record[SPENT] == id.as_str()
        || link["request"] != id.as_str()
        || link.get("hook_at").is_some()
        || !receipt["codex_terminal_turn_id"].is_null()
        || mark.origin != "desktop"
        || opening["turn"]["bound_at"].as_i64().is_none_or(|bound| bound > mark.at)
        || native_identity("codex", event).as_ref() != Some(&opening["turn"]["native_turn"])
        || !before.seen.as_f64().is_some_and(|seen| seen < at)
        || !record["input_seen_at"]
            .as_f64()
            .is_some_and(|seen| seen > at)
        || !same_text("codex", event, receipt)
    {
        return false;
    }
    record[SPENT] = json!(id);
    record[SETUP]["hook_at"] = record["input_seen_at"].clone();
    record[SETUP]["admitted_at"] = json!(mark.at);
    true
}

fn complete(record: &Value, link: &Value) -> bool {
    link["request"].is_string()
        && link["request"] == record["input_pending_request"]
        && link["request"] == record[SPENT]
        && link["hook_at"] == record["input_seen_at"]
        && link["append_at"].is_number()
        && live(record, &link["opening"])
}

fn observe_append(
    current: &mut Value,
    original: &Value,
    receipt: &Value,
    turn: &Value,
    enter: f64,
    append: f64,
) -> bool {
    let link = &current[SETUP];
    let Some(at) = link["hook_at"].as_f64() else {
        return false;
    };
    if !live(current, &link["opening"])
        || link["opening"] != original[SETUP]["opening"]
        || current["transcript"] != original["transcript"]
        || current["input_seen_at"] != at
        || current["input_pending_request"] != link["request"]
        || current[SPENT] != link["request"]
        || link["request"] != receipt["request_id"]
        || link.get("append_at").is_some()
        || link["opening"]["turn"]["native_turn"] != *turn
        || !submitted(current, receipt)
        || receipt["submitted_at"].as_f64().is_none_or(|start| start > enter)
        || !(enter..=append).contains(&at)
        || append > enter + 2.0
    {
        return false;
    }
    current[SETUP]["append_at"] = json!(append);
    true
}

/// Called only from the fenced Enter's original held rollout observer. A
/// missing hook, lost race, or unavailable writer leaves no continuation.
/// No receipt is changed and no journal reconciliation can finish this.
pub(in crate::state) fn finish(
    original: &Value,
    receipt: &Value,
    turn: &Value,
    enter: f64,
    append: f64,
) {
    if original.get(SETUP).is_none() {
        return;
    }
    let Ok(Some(_guard)) = storage::writer_until(Instant::now() + Duration::from_millis(250))
    else {
        return;
    };
    let Ok(mut current) = storage::read_bounded(string(original, "name"), storage::ID_RECORD_BYTES)
    else {
        return;
    };
    if observe_append(&mut current, original, receipt, turn, enter, append) {
        let _ = storage::write(&mut current);
    }
}

/// Both private receipt/mark pairs are read again under the signing lock.
/// The opening is immutable across any number of consecutive clarifications.
pub(crate) fn confirmed(
    config: &Config,
    record: &Value,
    source: &str,
    now: i64,
) -> Option<(String, String, i64)> {
    let link = &record[SETUP];
    if record.get(FIELD).is_some() || !complete(record, link) {
        return None;
    }
    let opening = &link["opening"];
    let target = session_graph::target_receipt_for_machine(record, source)?;
    let initial = marked_pending(config, opening)?;
    let current = marked_pending(config, record)?;
    verified(link, &target, &initial, &current, now)
}

fn verified(
    link: &Value,
    target: &Value,
    initial: &Pending,
    current: &Pending,
    now: i64,
) -> Option<(String, String, i64)> {
    let opening = &link["opening"];
    let turn = &opening["turn"];
    let bound = turn["bound_at"].as_i64()?;
    let (id, receipt, mark) = initial;
    let (latest, followup, fresh) = current;
    (id != latest
        && turn["request_id"] == id.as_str()
        && link["request"] == latest.as_str()
        && mark.origin == "desktop"
        && fresh.origin == "desktop"
        && turn["admitted_at"] == mark.at
        && link["admitted_at"] == fresh.at
        && (mark.at..=fresh.at).contains(&bound)
        && fresh.at <= now
        && (0..TURN_MS).contains(&(now.checked_sub(bound)?))
        && receipt["graph_target"] == *target
        && followup["graph_target"] == *target
        && submitted(opening, receipt)
        && submitted(opening, followup)
        && followup["codex_terminal_turn_id"].is_null()
        && delivered(opening, receipt, &turn["native_turn"]))
    .then(|| (id.clone(), latest.clone(), bound))
}

#[cfg(test)]
mod tests;
