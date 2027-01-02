//! A guarded send can identify a current turn only when Enter, the main
//! prompt hook and the active native input all identify the same request.
use super::{delivery, exact_record, input, machine, origin, root, uuid, Origin, VerifiedLaunch};
use crate::state::{
    activity_pages::Journal, interrupt, launch_observation::unique_json, person_turn,
};
use rusqlite::params;
use serde_json::Value;
use std::{
    path::Path,
    time::{Duration, Instant},
};

impl VerifiedLaunch<'_> {
    /// Owner-only observation for established Codex sends on Linux and macOS.
    /// The caller supplies the admitted request and wire digest. No terminal
    /// state or permission to interrupt follows from this observation.
    pub(crate) fn current_turn(&self, request: &str, wire_digest: &str) -> Option<String> {
        let wanted = self.origin;
        if !wanted.name.starts_with("codex/") || wanted.conversation_id.is_empty() || !uuid(request)
        {
            return None;
        }
        let state = root()?;
        let record = &self.record;
        let receipt = input::acceptance::guarded_receipt(record)?;
        let (marker, turn) = native_turn(record, &receipt, wanted, request, wire_digest)?;
        if delivery(&state, wanted, request, wire_digest) != Some(true)
            || !self.prompt(&state, request, &turn)?
            || !input::acceptance::active_codex_input(
                record,
                &turn,
                receipt["submitted_text"].as_str()?,
            )?
        {
            return None;
        }
        // A hook, another send, a rename or a replacement during the reads
        // invalidates this snapshot. Never follow it to a new owner.
        (exact_record(&wanted.name, &wanted.session_id)? == *record
            && origin(record, &machine()?)? == *wanted)
            // Bind the opaque operator proof to the native turn ID as
            // well as the start time used by the terminal interrupt guard.
            .then(|| serde_json::json!([marker, turn]).to_string())
    }

    fn prompt(&self, state: &Path, request: &str, turn: &Value) -> Option<bool> {
        let deadline = Instant::now() + Duration::from_millis(250);
        let journal = Journal::indexed(state, deadline, &mut 0).ok()??;
        let tx = journal.snapshot().ok()?;
        // Use the writer's exact prompt proof. A later prompt, even on the
        // same turn or with identical text, cannot inherit this receipt.
        let row: String = tx.query_row(
            "SELECT CASE WHEN octet_length(payload)<=262144 THEN payload END
               FROM events INDEXED BY events_main_messages
              WHERE name=? AND conversation=?
                AND COALESCE(json_extract(payload, '$.agent_id'), '') IN ('', 'main')
                AND json_extract(payload, '$.type') IN ('UserPromptSubmit','UserPromptQueued','UserMessage','TurnStarted','QuestionAnswered','AgentMessage','Stop')
              ORDER BY seq DESC LIMIT 1",
            params![self.journal(), self.origin.conversation_id], |row| row.get(0),
        ).ok()?;
        tx.commit().ok()?;
        journal.check().ok()?;
        if !unique_json(row.as_bytes()) {
            return None;
        }
        let event: Value = serde_json::from_str(&row).ok()?;
        Some(
            event["type"] == "UserPromptSubmit"
                && event["agent_id"] == ""
                && event
                    .get("session_id")
                    .is_none_or(|id| id == &self.origin.session_id)
                && event
                    .get("stale_turn")
                    .is_none_or(|stale| stale.as_bool() == Some(false))
                && event.get("inherited_from").is_none()
                && event["run_id"] == self.origin.run_id
                && event["conversation_id"] == self.origin.conversation_id
                && event["codex_activity_turn"] == *turn
                && event["codex_terminal_request_id"] == request,
        )
    }
}

fn native_turn(
    record: &Value,
    receipt: &Value,
    worker: &Origin,
    request: &str,
    digest: &str,
) -> Option<(String, Value)> {
    let marker = interrupt::working_turn(record)?;
    let turn = Value::String(person_turn::current_turn_identity(record)?);
    let pending = record["input_pending_at"].as_f64()?;
    (record["agent"] == "codex"
        && record["session_id"] == worker.session_id
        && record["run_id"] == worker.run_id
        && record["conversation_id"] == worker.conversation_id
        && record["input_pending_request"] == request
        && record["input_pending_digest"] == digest
        && record["input_pending_text_sha256"].is_string()
        && pending > 0.0
        && record["input_seen_at"].as_f64()? > pending
        && record["input_seen_at"] == record["turn_started"]
        && record["pending_approval"].is_null()
        && record[person_turn::ADVISOR_CODEX_TURN].is_object()
        && receipt["request_id"] == request
        && receipt["digest"] == digest
        && receipt["run_id"] == worker.run_id
        && receipt["conversation_id"] == worker.conversation_id
        && receipt["first_message"] == false
        && receipt["attachments"].as_array().is_some_and(Vec::is_empty)
        && receipt["delivery"].is_null()
        && (receipt["queued"].is_null() || receipt["queued"] == false)
        && receipt["native_queued_message_id"].is_null()
        && person_turn::delivered(record, receipt, &turn))
    .then_some((marker, turn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{journal, with_test_state_root};
    use serde_json::json;

    fn worker() -> Origin {
        Origin {
            name: "codex/example/current".into(),
            machine_id: "owner".into(),
            session_id: "session".into(),
            run_id: "run".into(),
            conversation_id: "conversation".into(),
            launch_id: "launch".into(),
            fingerprint: "fingerprint".into(),
        }
    }

    #[test]
    fn only_a_submitted_live_terminal_turn_binds_the_original_request() {
        let worker = worker();
        let record = json!({
            "agent":"codex","session_id":"session","run_id":"run","conversation_id":"conversation",
            "run_identity_version":1,"supervisor":{},"activity":"busy","phase":"tool",
            "last_event_at":3.0,"main_done":false,"turn_started":2.5,"input_seen_at":2.5,
            "input_pending_request":"request","input_pending_digest":"digest",
            "input_pending_text_sha256":"hash","input_pending_at":1.0,
            "advisor_codex_turn":{"run_id":"run","conversation_id":"conversation","native_turn":"turn"}
        });
        let receipt = json!({"request_id":"request","digest":"digest","transport":"terminal",
            "run_id":"run","conversation_id":"conversation","first_message":false,
            "attachments":[],"status":"submitted","codex_terminal_turn_id":"turn"});
        let proof = |row: &Value, original: &Value| {
            native_turn(row, original, &worker, "request", "digest")
        };
        assert_eq!(
            proof(&record, &receipt),
            Some(("2.5".into(), json!("turn")))
        );
        for (field, invalid) in [
            ("agent", json!("claude")),
            ("session_id", json!("other")),
            ("run_id", json!("other")),
            ("conversation_id", json!("other")),
            ("input_pending_request", json!("other")),
            ("input_pending_digest", json!("other")),
            ("input_seen_at", json!(3.0)),
            ("turn_started", json!(3.0)),
            ("advisor_codex_turn", Value::Null),
            ("phase", json!("input")),
            ("phase", json!("approval")),
            ("pending_questions", json!({"call":{}})),
            ("pending_approval", json!({})),
            ("main_done", json!(true)),
        ] {
            let mut changed = record.clone();
            changed[field] = invalid;
            assert!(proof(&changed, &receipt).is_none(), "{field}");
        }
        for (field, invalid) in [
            ("status", json!("in_progress")),
            ("delivery", json!("unknown")),
            ("transport", json!("codex_queue")),
            ("queued", json!(true)),
            ("native_queued_message_id", json!("queued")),
            ("first_message", json!(true)),
            ("codex_terminal_turn_id", Value::Null),
            ("codex_terminal_turn_id", json!("other")),
        ] {
            let mut changed = receipt.clone();
            changed[field] = invalid;
            assert!(proof(&record, &changed).is_none(), "{field}");
        }
    }

    #[test]
    fn a_repeated_main_prompt_cannot_reuse_a_terminal_hook_binding() {
        let dir = tempfile::tempdir().unwrap();
        with_test_state_root(dir.path(), || {
            let launch = VerifiedLaunch {
                origin: &worker(),
                record: json!({"name":"original"}),
            };
            let record = json!({"agent":"codex","name":"original","run_id":"run","conversation_id":"conversation"});
            let hook = json!({"hook_event_name":"UserPromptSubmit","session_id":"conversation",
                "turn_id":"turn","prompt":"same text"});
            let matches = |id| launch.prompt(dir.path(), id, &json!("turn")) == Some(true);
            journal::log_event_with_send(
                &record,
                &hook,
                journal::HookEffect::Normal,
                None,
                None,
                Some("request"),
                None,
            )
            .unwrap();
            assert!(matches("request"));
            assert!(!matches("another"));
            let db = journal::event_db().unwrap();
            let original: String = db
                .query_row("SELECT payload FROM events", [], |row| row.get(0))
                .unwrap();
            for extra in [
                r#""session_id":"foreign""#,
                r#""inherited_from":"other""#,
                r#""stale_turn":true"#,
                r#""run_id":"foreign""#,
                r#""codex_terminal_request_id":"another""#,
            ] {
                let changed = format!("{{{extra},{}", &original[1..]);
                db.execute("UPDATE events SET payload=?", [changed])
                    .unwrap();
                assert!(!matches("request"), "{extra}");
            }
            db.execute("UPDATE events SET payload=?", [original])
                .unwrap();
            assert!(matches("request"));
            journal::log_event(&record, &hook).unwrap();
            assert!(!matches("request"));
        });
    }
}
