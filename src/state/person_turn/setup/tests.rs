use super::*;
use sha2::{Digest, Sha256};

const SOURCE_SESSION_ID: &str = "11111111-1111-4111-8111-111111111111";
const OPEN: &str = "22222222-2222-4222-8222-222222222222";
const STEER: &str = "33333333-3333-4333-8333-333333333333";
const NEXT: &str = "44444444-4444-4444-8444-444444444444";
const BOUND: i64 = 10_000;

fn input(record: &Value, id: &str, body: &str, seconds: i64) -> Pending {
    let digest = hex::encode(Sha256::digest(body.as_bytes()));
    let target = session_graph::target_receipt_for_machine(record, SOURCE_SESSION_ID).unwrap();
    let receipt = json!({"request_id":id, "name":record["name"],"run_id":"run","conversation_id":"thread",
        "status":"submitted","transport":"terminal","first_message":false,"attachments":[],
        "submitted_at":seconds as f64,"submitted_text":body,"digest":digest,"graph_target":target});
    let mark = Mark {
        session: string(record, "name").to_owned(),
        run_id: "run".into(),
        conversation_id: "thread".into(),
        origin: "desktop".into(),
        input_sha256: digest,
        at: seconds * 1000 - 20,
    };
    (id.into(), receipt, mark)
}

fn receive(record: &mut Value, receipt: &Value) {
    record["input_pending_request"] = receipt["request_id"].clone();
    record["input_pending_digest"] = receipt["digest"].clone();
    record["input_pending_text_sha256"] = receipt["digest"].clone();
    record["input_pending_at"] = receipt["submitted_at"].clone();
}

fn fixture(run: impl FnOnce(Value, Pending, Pending)) {
    let dir = crate::platform::user_tempdir();
    with_test_state_root(dir.path(), || {
        let mut record = json!({"agent":"codex","name":"codex/example/setup","run_id":"run",
            "conversation_id":"thread","session_id":SOURCE_SESSION_ID,"launch_id":"launch",
            "activity":"busy","main_done":false,"active_tools":{"work":1},
            "advisor_codex_turn":{"run_id":"run","conversation_id":"thread","native_turn":"turn"},
            "input_seen_at":10.0, "person_turn_spent":OPEN,
            "person_turn":{"setup_session":"launch_id:launch","request_id":OPEN,"native_turn":"turn",
                "run_id":"run","conversation_id":"thread","origin":"desktop","admitted_at":8980,"bound_at":BOUND}});
        let mut first = input(&record, OPEN, "Enable the service", 9);
        first.1["codex_terminal_turn_id"] = json!("turn");
        receive(&mut record, &first.1);
        let files = dir.path().join("input_receipts");
        std::fs::create_dir(&files).unwrap();
        std::fs::write(files.join(format!("{OPEN}.json")), first.1.to_string()).unwrap();
        let next = input(&record, STEER, "Include notifications", 11);
        begin_input(&mut record, &next.1);
        assert!(record.get(FIELD).is_none());
        assert_eq!(record[SETUP]["request"], STEER);
        receive(&mut record, &next.1);
        run(record, first, next);
    });
}

fn hook(pending: &Pending) -> Value {
    json!({"hook_event_name":"UserPromptSubmit","turn_id":"turn","session_id":"thread","prompt":pending.1["submitted_text"]})
}

fn complete_steer(record: &mut Value, pending: &Pending, at: f64) {
    let original = record.clone();
    let before = before(record);
    assert!(before.tools);
    record["input_seen_at"] = json!(at + 0.25);
    assert!(accept_hook(record, &hook(pending), &before, Some(pending)));
    assert!(!complete(record, &record[SETUP]));
    assert!(observe_append(
        record,
        &original,
        &pending.1,
        &json!("turn"),
        at + 0.1,
        at + 0.3
    ));
    assert!(complete(record, &record[SETUP]));
    assert!(!delivered(record, &pending.1, &json!("turn")));
    assert!(record.get(FIELD).is_none());
}

#[test]
fn consecutive_owner_clarifications_retain_one_id_and_deadline_only_for_setup() {
    fixture(|mut record, first, next| {
        complete_steer(&mut record, &next, 11.0);
        let target = &first.1["graph_target"];
        assert_eq!(
            verified(&record[SETUP], target, &first, &next, 12_000),
            Some((OPEN.into(), STEER.into(), BOUND))
        );
        let last = input(&record, NEXT, "Keep the current task", 13);
        begin_input(&mut record, &last.1);
        receive(&mut record, &last.1);
        assert!(!complete(&record, &record[SETUP]));
        complete_steer(&mut record, &last, 13.0);
        assert_eq!(
            verified(&record[SETUP], target, &first, &last, 14_000),
            Some((OPEN.into(), NEXT.into(), BOUND))
        );
        assert!(verified(&record[SETUP], target, &first, &last, BOUND + TURN_MS).is_none());
        assert!(verified(&record[SETUP], target, &first, &next, 14_000).is_none());
        let mut changed = record.clone();
        changed["advisor_codex_turn"]["native_turn"] = json!("other");
        assert!(!complete(&changed, &changed[SETUP]));
        for field in [
            "session_id",
            "run_id",
            "conversation_id",
            "launch_id",
            "transcript",
            "name",
        ] {
            let mut changed = record.clone();
            changed[field] = json!("changed");
            assert!(!complete(&changed, &changed[SETUP]), "{field}");
        }
        observe(
            &mut record,
            &json!({"hook_event_name":"Stop"}),
            &Before {
                tools: false,
                seen: Value::Null,
            },
            true,
        );
        assert!(!has_input_proof(&record));
    });
}

#[test]
fn clarification_needs_the_first_exact_hook_and_original_append() {
    fixture(|mut record, first, mut next| {
        let before = before(&record);
        let original = record.clone();
        record["input_seen_at"] = json!(11.25);
        assert!(!accept_hook(&mut record, &hook(&next), &before, None));
        for (key, value) in [
            ("prompt", "other"),
            ("agent_id", "child"),
            ("turn_id", "other"),
            ("session_id", "other"),
            ("hook_event_name", "UserPromptQueued"),
            ("keep_warm", "yes"),
        ] {
            let mut event = hook(&next);
            event[key] = json!(value);
            assert!(
                !accept_hook(&mut record, &event, &before, Some(&next)),
                "{key}"
            );
        }
        for (key, value) in [
            ("status", "in_progress"),
            ("transport", "codex_queue"),
            ("delivery", "uncertain"),
            ("origin", "keep_warm"),
            ("sender", "another"),
            ("codex_terminal_turn_id", "other"),
        ] {
            next.1[key] = json!(value);
            assert!(
                !accept_hook(&mut record, &hook(&next), &before, Some(&next)),
                "{key}"
            );
            next.1.as_object_mut().unwrap().remove(key);
            next.1["status"] = json!("submitted");
            next.1["transport"] = json!("terminal");
        }
        assert!(accept_hook(&mut record, &hook(&next), &before, Some(&next)));
        assert!(!accept_hook(
            &mut record,
            &hook(&next),
            &before,
            Some(&next)
        ));
        for (turn, enter, append) in [
            ("other", 11.1, 11.3),
            ("turn", 11.4, 11.5),
            ("turn", 11.1, 11.2),
            ("turn", 11.1, 15.0),
        ] {
            assert!(!observe_append(
                &mut record,
                &original,
                &next.1,
                &json!(turn),
                enter,
                append
            ));
        }
        let mut interrupted = record.clone();
        end(&mut interrupted);
        assert!(!observe_append(
            &mut interrupted,
            &original,
            &next.1,
            &json!("turn"),
            11.1,
            11.3
        ));
        let later = input(&record, NEXT, "New input", 13);
        begin_input(&mut record, &later.1);
        assert!(!has_input_proof(&record));
        assert!(!observe_append(
            &mut record,
            &original,
            &first.1,
            &json!("turn"),
            11.1,
            11.3
        ));
    });
}
