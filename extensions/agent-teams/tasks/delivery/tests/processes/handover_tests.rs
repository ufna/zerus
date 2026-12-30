//! A real report-attempt reaches Teams before an independent review borrows it.
use super::*;
use completion_tests::{lead, report_from_cli};
use ops::tests::{apply_fixture, request, service};
use ops::Operation::{self, Accept, ParkReview, Pause, ReclaimReview, Resume};

const NOTE: &str = "Checked the submitted answer against the example.";

fn reported() -> Fixture {
    let mut f = Fixture::with_review_probe("codex", true, None, true);
    report_from_cli(&mut f, "Result 42", false);
    f
}

fn revision(f: &Fixture) -> u64 {
    f.h.store.team(TEAM).unwrap().unwrap().revision
}

fn park(f: &Fixture) -> ops::Request {
    request(
        revision(f),
        ParkReview {
            node: f.body.node,
            task: f.task.clone(),
            history_revision: f.document().revision(),
            program: "ab".repeat(32),
        },
    )
}

fn reclaim(f: &Fixture, original: &ops::Request, receipt: Option<String>) -> ops::Request {
    request(
        revision(f),
        ReclaimReview {
            node: f.body.node,
            transfer: original.request_id.clone(),
            note: if receipt.is_some() {
                NOTE.into()
            } else {
                String::new()
            },
            receipt,
        },
    )
}

fn apply(f: &mut Fixture, r: &ops::Request) -> ops::Reply {
    apply_fixture(&mut f.h.store, &person(), r, now()).unwrap()
}

pub(super) fn restart(f: &mut Fixture) {
    f.h.store.db.take().unwrap().close().unwrap();
    f.h.store = Store::open(&f.config.state).unwrap();
}

fn assert_original(f: &Fixture, history: &str) {
    assert_eq!(f.count(), 1);
    let doc = f.document();
    assert_eq!(doc.stage().unwrap(), Stage::Review);
    assert_eq!(doc.revision(), history);
    let reports: (u32, String) =
        f.h.store
            .db
            .as_ref()
            .unwrap()
            .query_row(
                "SELECT count(*),min(text) FROM reports WHERE team=?1 AND node=?2",
                (TEAM, f.body.node),
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
    assert_eq!(reports, (1, "Result 42".into()));
}

#[test]
fn held_review_survives_lost_replies_and_only_a_fresh_decision_accepts_the_task() {
    let mut f = reported();
    let node = f.body.node;
    let history = f.document().revision();
    f.h.run(&person(), Pause).unwrap();
    let transfer = park(&f);
    let parked = apply(&mut f, &transfer);
    restart(&mut f);
    assert_eq!(apply(&mut f, &transfer), parked);

    crate::desktop::teams::tick_for_test(&mut f.h, now());
    assert_eq!(revision(&f), parked.revision);

    // Older desktop intake reserves an original before its first task write.
    let db = f.h.store.db.as_ref().unwrap();
    let err = db.execute(
        "INSERT INTO person_action_originals(request_id,team,task_project,task_uuid,intent,request,state)
         VALUES(?1,?2,?3,?4,'{}','{}','unknown')",
        (uuid::Uuid::new_v4().to_string(), TEAM, &f.task.project, uuid::Uuid::new_v4().to_string()),
    ).unwrap_err();
    assert!(
        err.to_string().contains("Reclaim the external review"),
        "{err}"
    );

    // These otherwise valid writes must not even reserve a request ID.
    for (actor, op) in [
        (person(), Resume),
        (person(), Accept { node }),
        (lead(&f), Accept { node }),
        (service(), Operation::ReconcileLeadQueue),
        (person(), park(&f).operation),
    ] {
        let r = request(revision(&f), op);
        assert!(
            apply_fixture(&mut f.h.store, &actor, &r, now()).is_err(),
            "{r:?}"
        );
        let saved: bool =
            f.h.store
                .db
                .as_ref()
                .unwrap()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM requests WHERE id=?1)",
                    [&r.request_id],
                    |row| row.get(0),
                )
                .unwrap();
        assert!(!saved, "{r:?}");
    }
    assert_eq!(revision(&f), parked.revision);
    assert_original(&f, &history);

    let receipt = uuid::Uuid::new_v4().to_string();
    let release = reclaim(&f, &transfer, Some(receipt.clone()));
    let returned = apply(&mut f, &release);
    restart(&mut f);
    assert_eq!(apply(&mut f, &release), returned);
    // A delayed replay answers the old request without parking the team again.
    assert_eq!(apply(&mut f, &transfer), parked);
    assert_eq!(revision(&f), returned.revision);
    assert_eq!(f.h.accept_decision(node), 0);
    let log = f.h.store.journal(TEAM, 100, None).unwrap();
    let entries: Vec<_> = log
        .rows
        .iter()
        .filter(|e| e.request_id == release.request_id)
        .collect();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].text.contains(NOTE));
    assert!(entries[0].text.contains(&transfer.request_id));
    assert!(entries[0].text.contains(&receipt));

    f.h.run(&person(), Resume).unwrap();
    let accept = request(revision(&f), Accept { node });
    let accepted = apply(&mut f, &accept);
    let decision = f.h.accept_decision(node);
    assert_ne!(decision, 0);
    assert_eq!(apply(&mut f, &accept), accepted);
    assert_eq!(f.h.accept_decision(node), decision);
    assert_original(&f, &history);
}

#[test]
fn only_the_person_can_park_and_reclaim_their_own_pause() {
    let mut f = reported();
    let leader = lead(&f);
    let running = park(&f);
    assert!(f.h.run(&person(), running.operation).is_err());
    f.h.run(&leader, Pause).unwrap();
    let paused = park(&f);
    assert!(f.h.run(&person(), paused.operation).is_err());
    f.h.run(&person(), Resume).unwrap();
    f.h.run(&person(), Pause).unwrap();
    let transfer = park(&f);
    for actor in [&leader, &service()] {
        assert!(apply_fixture(&mut f.h.store, actor, &transfer, now()).is_err());
    }
    apply(&mut f, &transfer);
    let discard = reclaim(&f, &transfer, None);
    for actor in [&leader, &service()] {
        assert!(apply_fixture(&mut f.h.store, actor, &discard, now()).is_err());
    }
    apply(&mut f, &discard);
    let second = park(&f);
    apply(&mut f, &second);
    let stale = reclaim(&f, &transfer, Some(uuid::Uuid::new_v4().to_string()));
    assert!(f.h.run(&person(), stale.operation).is_err());
    assert!(f.h.run(&person(), Resume).is_err());
    let current = reclaim(&f, &second, None);
    let cancelled = apply(&mut f, &current);
    restart(&mut f);
    assert_eq!(apply(&mut f, &current), cancelled);
    f.h.run(&person(), Resume).unwrap();
    assert_eq!(f.h.accept_decision(f.body.node), 0);
}

#[test]
fn changed_task_history_requires_discard_even_without_a_new_team_observation() {
    let mut f = reported();
    f.h.run(&person(), Pause).unwrap();
    let transfer = park(&f);
    apply(&mut f, &transfer);
    let release = reclaim(&f, &transfer, Some(uuid::Uuid::new_v4().to_string()));
    let changed = {
        let store = crate::tasks::store(&f.config, &f.task.project).unwrap();
        let mut doc = store.load(&f.task.uuid).unwrap();
        doc.comment("New input while away", &Actor::Person, now())
            .unwrap();
        store.save(&mut doc).unwrap();
        doc.revision()
    };
    restart(&mut f);
    assert_eq!(revision(&f), release.expected_revision);
    assert!(apply_fixture(&mut f.h.store, &person(), &release, now()).is_err());
    assert!(f.h.run(&person(), Resume).is_err());
    let discard = reclaim(&f, &transfer, None);
    apply(&mut f, &discard);
    f.h.run(&person(), Resume).unwrap();
    assert_original(&f, &changed);
    assert_eq!(f.h.accept_decision(f.body.node), 0);
}

#[test]
fn malformed_pins_and_changed_replays_never_move_the_review() {
    let mut f = reported();
    f.h.run(&person(), Pause).unwrap();
    let history = f.document().revision();
    let transfer = park(&f);
    for (task, history_revision, program) in [
        (ops::tests::task(42), history.clone(), "ab".repeat(32)),
        (f.task.clone(), "00".repeat(32), "ab".repeat(32)),
        (f.task.clone(), history.clone(), "AB".repeat(32)),
    ] {
        let op = ParkReview {
            node: f.body.node,
            task,
            history_revision,
            program,
        };
        assert!(f.h.run(&person(), op).is_err());
    }
    let parked = apply(&mut f, &transfer);
    let receipt = uuid::Uuid::new_v4().to_string();
    for (id, note) in [
        (None, NOTE.to_owned()),
        (Some("wrong".to_owned()), NOTE.to_owned()),
        (Some(receipt.clone()), String::new()),
        (Some(receipt.clone()), "é".repeat(513)),
    ] {
        let op = ReclaimReview {
            node: f.body.node,
            transfer: transfer.request_id.clone(),
            receipt: id,
            note,
        };
        assert!(f.h.run(&person(), op).is_err());
        assert_eq!(revision(&f), parked.revision);
    }
    let release = reclaim(&f, &transfer, Some(receipt));
    let returned = apply(&mut f, &release);
    let mut changed = release.clone();
    let ReclaimReview { note, .. } = &mut changed.operation else {
        unreachable!()
    };
    note.push('!');
    let conflict = apply_fixture(&mut f.h.store, &person(), &changed, now()).unwrap_err();
    assert_eq!(conflict.code, zerus_team_plan::problem::code::DUPLICATE);
    assert_eq!(apply(&mut f, &release), returned);
    assert_original(&f, &history);
}

#[test]
fn an_unsettled_effect_or_intake_prevents_exclusive_handover() {
    let mut f = reported();
    f.h.run(&person(), Pause).unwrap();
    let before = revision(&f);
    for state in [
        "uncertain",
        "submitted",
        "reserved",
        "cutting_over",
        "reported",
    ] {
        let db = f.h.store.db.as_ref().unwrap();
        assert_eq!(
            db.execute("UPDATE effects SET state=?1 WHERE team=?2", (state, TEAM))
                .unwrap(),
            1
        );
        if state == "reported" {
            db.execute("INSERT INTO person_action_originals(request_id,team,task_project,task_uuid,intent,request,state)
                VALUES(?1,?2,?3,?4,'{}','{}','unknown')",
                (uuid::Uuid::new_v4().to_string(),TEAM,&f.task.project,uuid::Uuid::new_v4().to_string())).unwrap();
        }
        let transfer = park(&f);
        let refused = apply_fixture(&mut f.h.store, &person(), &transfer, now()).unwrap_err();
        assert!(
            refused.message.contains("settle outstanding work"),
            "{refused:?}"
        );
        assert_eq!(revision(&f), before);
        assert!(ops::handover::current(f.h.store.db.as_ref().unwrap(), TEAM)
            .unwrap()
            .is_none());
    }
}

#[test]
fn refuse_a_park_that_could_never_be_reclaimed() {
    let mut f = reported();
    f.h.run(&person(), Pause).unwrap();
    f.h.store
        .db
        .as_ref()
        .unwrap()
        .execute(
            "UPDATE teams SET revision=?2 WHERE id=?1",
            (TEAM, i64::MAX - 1),
        )
        .unwrap();
    let transfer = park(&f);
    assert!(apply_fixture(&mut f.h.store, &person(), &transfer, now()).is_err());
    assert!(ops::handover::current(f.h.store.db.as_ref().unwrap(), TEAM)
        .unwrap()
        .is_none());
}

#[test]
fn damaged_hold_or_legacy_fence_prevents_resume() {
    let mut f = reported();
    f.h.run(&person(), Pause).unwrap();
    let transfer = park(&f);
    apply(&mut f, &transfer);
    for damage in [
        "DROP TABLE team_review_holds",
        "DROP TRIGGER team_review_paused;
         CREATE TRIGGER team_review_paused BEFORE UPDATE ON teams BEGIN SELECT 1; END",
        "DROP INDEX pending_team_intakes;
         CREATE INDEX pending_team_intakes ON person_action_originals(state)",
        "UPDATE team_review_holds SET program='not a digest'",
    ] {
        let db = f.h.store.db.as_ref().unwrap();
        db.execute_batch("SAVEPOINT damage").unwrap();
        db.execute_batch(damage).unwrap();
        assert!(ops::handover::current(db, TEAM).is_err(), "{damage}");
        db.execute_batch("ROLLBACK TO damage; RELEASE damage")
            .unwrap();
        assert!(ops::handover::current(db, TEAM).unwrap().is_some());
    }
}

/// The ordinary test binary owns a fresh local team. The second program can
/// only recommend a result for the task created inside this test. Never open
/// a caller-supplied profile, forward an attempt or give it the team store.
#[test]
#[ignore = "tests/handover_fixture.py supplies an isolated SDK reviewer"]
fn external_review_round_trip() {
    let mut f = Fixture::with_review_probe("codex", true, None, true);
    report_from_cli(&mut f, "Add 19 and 23\nResult 42", false);
    accept_and_finish(external_review(f), 1);
    println!("HANDOVER_RETURNED=1");
}

pub(super) fn external_review(mut f: Fixture) -> Fixture {
    use std::io::{BufRead, Read};
    let history = f.document().revision();
    let node = f.body.node;
    f.h.run(&person(), Pause).unwrap();
    let mut transfer = park(&f);
    if let ParkReview { program, .. } = &mut transfer.operation {
        *program = std::env::var("ZERUS_HANDOVER_DIGEST").unwrap();
    }
    let parked = apply(&mut f, &transfer);
    restart(&mut f);
    assert_eq!(parked, apply(&mut f, &transfer));
    let snapshot = |f: &Fixture| {
        let store = &f.h.store;
        let team = store.team(TEAM).unwrap().unwrap();
        let roster = store.members(TEAM, 100, None).unwrap();
        let journal = store.journal(TEAM, 100, None).unwrap();
        let queue = store.queue(TEAM, 100, None).unwrap();
        assert!(roster.next.is_none() && journal.next.is_none() && queue.next.is_none());
        let doc = f.document();
        let view = doc.view().unwrap();
        assert!(view.log.len() <= 80);
        let held = ops::handover::current(store.db.as_ref().unwrap(), TEAM)
            .unwrap()
            .unwrap();
        json!({"hold":held, "snapshot":{"team_id":TEAM,"team":team,"roster":roster.rows,
            "journal":journal.rows, "queue":queue.rows, "history_revision":doc.revision(),
            "uuid":f.task.uuid, "project":f.task.project,"task":view}})
    };
    let frozen = snapshot(&f);
    assert!(frozen.to_string().len() < 524288);
    assert!(f.h.run(&person(), Resume).is_err());
    // Simulate an older process with no knowledge of the operation.
    assert!(f
        .h
        .store
        .db
        .as_ref()
        .unwrap()
        .execute(
            "UPDATE teams SET person_paused=0, revision=revision+1 WHERE id=?1",
            [TEAM]
        )
        .is_err());
    println!("HANDOVER_SNAPSHOT={frozen}");
    std::io::stdout().flush().unwrap();
    let mut data = String::new();
    std::io::stdin()
        .lock()
        .take(4097)
        .read_line(&mut data)
        .unwrap();
    assert!(data.len() <= 4096);
    let mut result: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(result["transfer"], transfer.request_id);
    assert_eq!(result["note"], "Recommendation accept. Worker result 42.");
    assert!(result["receipt"].is_string());
    result["op"] = json!("reclaim_review");
    let release: ops::Request = serde_json::from_value(result).unwrap();
    restart(&mut f);
    assert_eq!(frozen, snapshot(&f));
    let returned = apply(&mut f, &release);
    restart(&mut f);
    assert_eq!(returned, apply(&mut f, &release));
    assert_eq!(f.h.accept_decision(node), 0);
    let entries = f.h.store.journal(TEAM, 100, None).unwrap().rows;
    assert_eq!(
        entries
            .iter()
            .filter(|r| r.request_id == release.request_id && r.text.contains("Worker result 42."))
            .count(),
        1
    );
    f.h.run(&person(), Resume).unwrap();
    assert_eq!(f.document().revision(), history);
    f
}

pub(super) fn accept_and_finish(mut f: Fixture, submissions: usize) -> Fixture {
    let node = f.body.node;
    let history = f.document().revision();
    let decision = request(revision(&f), Accept { node });
    let accepted = apply(&mut f, &decision);
    assert_ne!(f.h.accept_decision(node), 0);
    assert_eq!(accepted, apply(&mut f, &decision));
    assert_eq!(f.document().revision(), history);
    assert_eq!(f.count(), submissions);
    f.h.run(
        &service(),
        Operation::RecordIntegration {
            node,
            decision: f.h.accept_decision(node),
            commit: ops::tests::COMMIT.into(),
        },
    )
    .unwrap();
    let done = completion_tests::call(&f, "team-done");
    assert_eq!(done["reply"]["state"], "done", "{done}");
    let doc = f.document();
    assert_eq!(doc.stage().unwrap(), Stage::Done);
    let completed = doc.revision();
    assert_eq!(
        completion_tests::call(&f, "team-done")["reply"]["state"],
        "done"
    );
    assert_eq!(f.document().revision(), completed);
    f
}
