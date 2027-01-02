//! One Escape for one admitted provider send. The native receipt witnesses
//! submission even if the owner process exits before settling its own ledger.
use super::{
    root, session_id, snapshot, storage, uuid, Directory, FileIdentity, Origin, VerifiedLaunch,
};
use crate::state::{
    codex_questions, compact_context, input, input_queue, interrupt as native,
    lifecycle::native::{observe, Operation, Original},
    read_marks, recovery,
};
use serde_json::json;
use std::time::{Duration, Instant};

const RECEIPTS: &str = "interrupt_receipts";

fn submitted(
    origin: &Origin,
    send: &str,
    wire_digest: &str,
    marker: &str,
    request: &str,
) -> Option<(String, String)> {
    if !uuid(request)
        || !uuid(send)
        || request == send
        || !origin.name.starts_with("codex/")
        || !uuid(&origin.conversation_id)
        || marker.is_empty()
        || marker.len() > 256
        || wire_digest.len() != 64
        || !wire_digest.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    let data = json!({
        "request_id": request, "origin": "provider", "worker": origin,
        "send_request_id": send, "wire_sha256": wire_digest, "turn": marker, "status": "submitted"
    });
    Some((format!("{request}.json"), data.to_string()))
}

/// Read only the original receipt. This carries no evidence of job completion.
pub(crate) fn interrupt_submitted(
    origin: &Origin,
    send: &str,
    wire_digest: &str,
    marker: &str,
    request: &str,
) -> bool {
    let Some((leaf, expected)) = submitted(origin, send, wire_digest, marker, request) else {
        return false;
    };
    snapshot(&storage::root().join(RECEIPTS).join(leaf), 8192).as_deref()
        == Some(expected.as_bytes())
}

/// Hold the reservation itself through Escape. Neither a stranded reservation
/// nor a replacement file can authorize input or be promoted to submitted.
fn reserve_once(
    leaf: &str,
    receipt: &str,
    prepare: impl FnOnce() -> Result<(), &'static str>,
    escape: impl FnOnce() -> Result<(), String>,
) -> Result<(), &'static str> {
    let directory = Directory::open(&root().ok_or("refused")?)
        .and_then(|state| state.ensure_child(RECEIPTS))
        .map_err(|_| "refused")?;
    if directory.owner_controls_entries() != Ok(true) {
        return Err("refused");
    }
    let reservation = directory
        .write_new_file(leaf, br#"{"status":"in_progress"}"#)
        .map_err(|_| "unknown")?;
    let version = FileIdentity::of(&reservation).map_err(|_| "unknown")?;
    let check = || {
        let current = directory.read_private(leaf).map_err(|_| "unknown")?;
        (directory.verify().is_ok() && FileIdentity::of(&current).ok() == Some(version))
            .then_some(())
            .ok_or("unknown")
    };
    prepare()?;
    check()?;
    escape().map_err(|_| "unknown")?;
    check()?;
    directory
        .replace_file(leaf, receipt.as_bytes())
        .map_err(|_| "unknown")
}

impl VerifiedLaunch<'_> {
    /// Only the owner that committed the unique interrupt admission calls
    /// this path. Its last eligibility read runs under the session writer.
    pub(crate) fn interrupt_turn(
        &self,
        send: &str,
        wire_digest: &str,
        expected_marker: &str,
        request: &str,
        final_check: impl Fn() -> bool,
    ) -> Result<(), &'static str> {
        let (leaf, receipt) =
            submitted(self.origin, send, wire_digest, expected_marker, request).ok_or("refused")?;
        let target = self.origin;
        session_id::select_guarded_route(
            &target.name,
            &target.session_id,
            &target.run_id,
            &target.conversation_id,
            storage::in_id_layout(&self.record),
        );
        let witness = observe(&self.record, Operation::Stop).ok_or("refused")?;
        let original = Original::pin(witness).map_err(|_| "refused")?;
        let _writer = storage::writer_until(Instant::now() + Duration::from_secs(1))
            .map_err(|_| "refused")?
            .ok_or("refused")?;
        // Check the saved hook, delivery, native turn and native SQLite queue
        // as well as the visible terminal. A draft belongs to the person.
        // A provider cannot cancel a recovery, change a compaction request
        // or rewrite the person's queue. Decline instead, without a write.
        let checked = || {
            let record = &self.record;
            if compact_context::pending(record)
                || record["phase"] == "compacting"
                || !matches!(recovery::input_cancellation(record), Ok(None))
                || native::check_original_turn(record, record, &original).is_err()
                || codex_questions::foreground_clear(record, read_marks::question_budget())
                    != Ok(true)
                || self.current_turn(send, wire_digest).as_deref() != Some(expected_marker)
                || input_queue::codex_waiting(record) != Ok(false)
                || input::checked_terminal(record, true).is_err()
                || !final_check()
            {
                return Err("refused");
            }
            Ok(())
        };
        checked()?;
        reserve_once(&leaf, &receipt, checked, || {
            original.interrupt_terminal(&self.record)
        })?;
        interrupt_submitted(target, send, wire_digest, expected_marker, request)
            .then_some(())
            .ok_or("unknown")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::with_test_state_root;
    use uuid::Uuid;

    fn id() -> String {
        Uuid::new_v4().to_string()
    }

    #[test]
    fn recovery_needs_exact_native_evidence_and_never_touches_a_terminal() {
        let state = tempfile::tempdir().unwrap();
        with_test_state_root(state.path(), || {
            let target = Origin {
                name: "codex/example/worker".into(),
                machine_id: id(),
                session_id: id(),
                run_id: id(),
                conversation_id: id(),
                launch_id: id(),
                fingerprint: "a".repeat(64),
            };
            let send = id();
            let digest = "b".repeat(64);
            let marker = r#"["2.5","turn"]"#;
            let request = id();
            let (leaf, receipt) = submitted(&target, &send, &digest, marker, &request).unwrap();
            let found = || interrupt_submitted(&target, &send, &digest, marker, &request);
            assert!(!found());
            assert!(!state.path().join(RECEIPTS).exists());
            assert!(submitted(&target, &send, &digest, marker, "../request").is_none());
            let mut calls = 0;
            reserve_once(
                &leaf,
                &receipt,
                || Ok(()),
                || {
                    calls += 1;
                    assert!(!found());
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(calls, 1);
            assert!(found());
            assert_eq!(
                reserve_once(&leaf, &receipt, || panic!(), || panic!()),
                Err("unknown")
            );
            assert!(found());
            let wrong = Origin {
                run_id: id(),
                ..target.clone()
            };
            assert!(!interrupt_submitted(
                &wrong, &send, &digest, marker, &request
            ));
            assert!(!interrupt_submitted(
                &target,
                &id(),
                &digest,
                marker,
                &request
            ));
            assert!(!interrupt_submitted(
                &target,
                &send,
                &"c".repeat(64),
                marker,
                &request
            ));
            assert!(!interrupt_submitted(
                &target,
                &send,
                &digest,
                r#"["2.5","next"]"#,
                &request
            ));
            assert!(!interrupt_submitted(&target, &send, &digest, marker, &id()));
            let path = state.path().join(RECEIPTS).join(&leaf);
            let duplicate = receipt.replacen('{', r#"{"status":"in_progress","#, 1);
            std::fs::write(&path, duplicate).unwrap();
            assert!(!found());
        });
    }

    #[test]
    fn refused_uncertain_and_replaced_reservations_cannot_issue_another_escape() {
        let state = tempfile::tempdir().unwrap();
        with_test_state_root(state.path(), || {
            let never = || -> Result<(), String> { panic!("unexpected Escape") };
            let pending = r#"{"status":"in_progress"}"#;
            let first = id();
            assert_eq!(
                reserve_once(&first, "ok", || Err("refused"), never),
                Err("refused")
            );
            let second = id();
            assert_eq!(
                reserve_once(&second, "ok", || Ok(()), || Err("lost reply".into())),
                Err("unknown")
            );
            let third = id();
            let replace = || {
                storage::atomic(&state.path().join(RECEIPTS).join(&third), pending).unwrap();
                Ok(())
            };
            assert_eq!(reserve_once(&third, "ok", replace, never), Err("unknown"));
            for name in [first, second, third] {
                assert_eq!(
                    reserve_once(&name, "ok", || panic!(), never),
                    Err("unknown")
                );
                assert_eq!(
                    std::fs::read_to_string(state.path().join(RECEIPTS).join(&name)).unwrap(),
                    pending
                );
            }
        });
    }
}
