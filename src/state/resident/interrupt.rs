//! One reviewed Escape for a particular working Codex turn. No generic
//! terminal input, process control, or fallback to a label-selected agent.
use super::{input, live, private_bytes, session_id, storage, Admission, SendFailure, Target};
use crate::state::{
    codex_questions, codex_tasks, compact_context, input_queue, interrupt as native,
    lifecycle::native::{observe, Operation, Original},
    read_marks, supervisor,
};
use serde_json::{json, Value};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use uuid::Uuid;
use SendFailure::{NotOffered, Unknown};

/// Keep the exact native seconds value across JSON and the renderer. No
/// rounding to milliseconds, alternate spellings or non-finite sentinels.
pub(crate) fn valid_turn(turn: &str) -> bool {
    turn.len() <= 22
        && turn
            .split_once('.')
            .is_none_or(|(_, digits)| digits.len() <= 9)
        && turn.parse::<f64>().is_ok_and(|seconds| {
            seconds > 0.0 && seconds < 253_402_300_800.0 && seconds.to_string() == turn
        })
}

fn working(record: &Value) -> Option<String> {
    if !native::eligible(record)
        || !input::native_readiness::established(record)
        || supervisor::owned_pending(record)
        || codex_tasks::unresolved(record)
        || input::input_typing(record).is_some()
        || input::input_unconfirmed(record)
        || input::settings_unconfirmed_metadata(record)
        || !(record["main_done"].is_null() || record["main_done"] == false)
        || !(record["attention_id"].is_null() || record["attention_id"] == "")
        || !(record["pending_questions"].is_null()
            || record["pending_questions"]
                .as_object()
                .is_some_and(|cards| cards.is_empty()))
    {
        return None;
    }
    live(record)?;
    let turn = record["turn_started"].as_f64()?.to_string();
    valid_turn(&turn).then_some(turn)
}

/// The background projection never opens a terminal or selects a CLI route.
pub(crate) fn interrupt_turn(target: &Target) -> Option<String> {
    target.valid().then_some(())?;
    working(&target.binding()?)
}

fn path(token: Uuid) -> PathBuf {
    storage::root()
        .join("interrupt_receipts")
        .join(format!("{token}.json"))
}

fn receipt(target: &Target, token: Uuid, turn: &str) -> Option<Value> {
    if !target.valid() || token.is_nil() || !valid_turn(turn) {
        return None;
    }
    Some(json!({
        "request_id":token.to_string(), "name":target.name, "run_id":target.run_id,
        "conversation_id":target.conversation_id, "extension_session_id":target.session_id,
        "origin":"extension", "turn_started":turn, "status":"submitted"
    }))
}

/// A durable submission can be reconciled after the turn or run ends. It
/// does not assert that Codex acted on Escape or that any jobs stopped.
pub(crate) fn interrupted(target: &Target, token: Uuid, turn: &str) -> bool {
    let Some(expected) = receipt(target, token, turn) else {
        return false;
    };
    private_bytes(&path(token), 8192)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|actual| actual == expected)
}

fn checked(
    target: &Target,
    record: &Value,
    original: &Original,
    turn: &str,
) -> Result<Value, SendFailure> {
    // Unlike the manual command, never search all sessions for a missing run.
    let current = target.same_slot(record).ok_or(NotOffered)?;
    if working(&current).as_deref() != Some(turn)
        || native::check_original_turn(record, &current, original).is_err()
        || codex_questions::outbox_questions_clear(&current, read_marks::question_budget())
            != Ok(true)
        || input_queue::codex_waiting(&current) != Ok(false)
        || input::checked_terminal(&current, true).is_err()
        || !input::codex_queue_empty(&current)
    {
        return Err(NotOffered);
    }
    Ok(current)
}

pub(crate) fn interrupt(
    _permit: &Admission,
    target: &Target,
    token: Uuid,
    turn: &str,
) -> Result<(), SendFailure> {
    let submitted = receipt(target, token, turn).ok_or(NotOffered)?;
    let record = target
        .binding()
        .filter(|r| working(r).as_deref() == Some(turn))
        .ok_or(NotOffered)?;
    session_id::select_guarded_route(
        &target.name,
        &target.session_id,
        &target.run_id,
        &target.conversation_id,
        storage::in_id_layout(&record),
    );
    let witness = observe(&record, Operation::Stop).ok_or(NotOffered)?;
    let original = Original::pin(witness).map_err(|_| NotOffered)?;
    let _writer = storage::writer_until(Instant::now() + Duration::from_secs(1))
        .map_err(|_| NotOffered)?
        .ok_or(NotOffered)?;
    let path = path(token);
    if !matches!(path.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound) {
        return Err(Unknown);
    }
    // Keep the normal writer through reservation, native input and receipt.
    // A pre-existing or stranded reservation never grants a second Escape.
    let mut current = checked(target, &record, &original, turn)?;
    native::reserve(&current, &path).map_err(|_| NotOffered)?;
    compact_context::observe(&mut current, &json!({"hook_event_name":"Interrupt"}));
    native::prepare_escape(&mut current).map_err(|_| NotOffered)?;
    let current = checked(target, &record, &original, turn)?;
    original.interrupt_terminal(&current).map_err(|_| Unknown)?;
    storage::atomic(&path, &submitted.to_string()).map_err(|_| Unknown)?;
    interrupted(target, token, turn)
        .then_some(())
        .ok_or(Unknown)
}

#[test]
fn turn_marker_has_one_spelling_per_native_timestamp() {
    for turn in ["0.000000001", "1", "1793000000.1234567", "253402300799"] {
        assert!(valid_turn(turn), "{turn}");
    }
    for turn in [
        "",
        "0",
        "-1",
        "NaN",
        "inf",
        "1e2",
        "+2",
        "01",
        ".5",
        "1.0",
        "0.0000000001",
        "1793000000.123456789",
        "253402300800",
    ] {
        assert!(!valid_turn(turn), "{turn}");
    }
}
