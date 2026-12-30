//! A scheduler suggests a replacement and the owner applies it.
//! Deliveries and reports go through the ordinary private CLI children.
use super::*;
use handover_tests::{accept_and_finish, external_review, restart};
use ops::tests::{apply_fixture, request, service};
use ops::Operation::{self, HandoutIntent, ReassignAttempt};
use zerus_replica::execution::Phase;
use zerus_team_plan::model::{Dep, DepKind, NodeState};

const READY: &str = "Add 19 and 23\nResult 42";
const SUM: &str = "Add 19 and 23";
const CANDIDATES: [&str; 2] = ["m2", "m4"];

fn dependent(f: &mut Fixture) -> (u32, TaskRef) {
    let task = {
        let store = ProjectStore::open(&f.config.state.join("replica"), &f.task.project).unwrap();
        let (mut doc, _) = store
            .new_named_task(
                "Add 42 and 42",
                "Double the accepted result.",
                &[],
                Stage::Todo,
                Target::Any,
                Actor::Person,
                &Position::End,
                "example",
                now(),
                None,
                false,
            )
            .unwrap();
        store.save(&mut doc).unwrap();
        TaskRef {
            project: f.task.project.clone(),
            uuid: doc.uuid().into(),
        }
    };
    let node = crate::teams::tasks::models::send(
        &crate::teams::tasks::Caller {
            state: &f.config.state,
            machine: &f.lead.machine,
            actor: Actor::Person,
        },
        &task,
        TEAM,
        None,
        None,
    )
    .unwrap()
    .node
    .unwrap();
    f.h.run(
        &person(),
        Operation::SetDeps {
            node,
            deps: vec![Dep {
                node: f.body.node,
                kind: DepKind::Hard,
            }],
        },
    )
    .unwrap();
    (node, task)
}

fn handout(node: u32, member: &str) -> Operation {
    HandoutIntent {
        node,
        member: member.into(),
        effect_request_id: uuid::Uuid::new_v4().to_string(),
    }
}

fn revision(f: &Fixture) -> u64 {
    f.h.store.team(TEAM).unwrap().unwrap().revision
}

fn holder(f: &Fixture, member: &str, action: &str, attempt: &str, text: &str) -> Value {
    let mut args = vec![action.into(), f.task.uuid.clone()];
    if action == "report-attempt" {
        args.extend(["--attempt".into(), attempt.into()]);
    }
    args.extend(["--project".into(), f.task.project.clone(), "--json".into()]);
    let name = format!("codex/deliver-{member}");
    let run = format!("run-{member}");
    let (child, path) = f.spawn_with(
        "holder",
        &args,
        text,
        false,
        &[("HGS_SESSION", &name), ("HGS_RUN_ID", &run)],
    );
    let out = f.finish(child, path);
    assert_eq!(out["ok"], true, "{out}");
    out["reply"].clone()
}

fn deliver_and_start(f: &mut Fixture, reopen: bool) {
    let before = f.count();
    let submission = f.run("submitted", false);
    assert_eq!(submission["reply"]["state"], "submitted", "{submission}");
    assert_eq!(submission["reply"]["receipt"]["request_id"], f.body.id);
    assert_eq!(f.run("submitted", true)["reply"]["state"], "submitted");
    let outcome = ops::HandoutOutcome::Submitted {
        receipt: f.body.id.clone(),
    };
    if reopen {
        f.h.reopen_outcome(&f.body.id, outcome);
    } else {
        f.h.outcome(&f.body.id, outcome);
    }
    let ack = holder(f, &f.body.member, "start", &f.body.id, "");
    assert_eq!(ack["report_attempt"], f.body.id, "{ack}");
    crate::teams::tasks::observe(&f.config.state, &f.task).unwrap();
    let doc = f.document();
    assert_eq!(doc.stage().unwrap(), Stage::Active);
    assert_eq!(doc.attempt_phases().unwrap()[&f.body.id].1, Phase::Running);
    assert_eq!(f.h.node(f.body.node).state, NodeState::InProgress);
    assert_eq!(f.count(), before + 1);
}

fn exchange(marker: &str, data: Value) -> Value {
    use std::io::{BufRead, Read};
    println!("{marker}={data}");
    std::io::stdout().flush().unwrap();
    let mut line = Vec::new();
    std::io::stdin()
        .lock()
        .take(4096)
        .read_until(b'\n', &mut line)
        .unwrap();
    assert!(line.ends_with(b"\n"));
    serde_json::from_slice(&line).unwrap()
}

fn proposal(f: &Fixture, selected: Option<&str>) -> ops::Request {
    let task = f.document();
    let history = task.revision();
    let expected_revision = revision(f);
    if let Some(member) = selected {
        return request(
            expected_revision,
            ReassignAttempt {
                node: f.body.node,
                member: member.into(),
                reason: "Replace the original worker".into(),
                task: f.task.clone(),
                history_revision: history,
                attempt: f.body.id.clone(),
                from_member: f.body.member.clone(),
            },
        );
    }
    let snapshot = json!({
        "team": TEAM, "expected_revision": expected_revision, "node": f.body.node,
        "task": f.task, "history_revision": history, "attempt": f.body.id,
        "member": f.body.member, "candidates": CANDIDATES, "title": task.view().unwrap().title
    });
    let mut selection = exchange("REPLACE_SNAPSHOT", snapshot);
    assert!(CANDIDATES.contains(&selection["member"].as_str().unwrap()));
    selection["op"] = json!("reassign_attempt");
    serde_json::from_value(selection).unwrap()
}

fn replace(f: &mut Fixture, choice: &ops::Request) {
    let rev = revision(f);
    let unauthorized = request(rev, choice.operation.clone());
    assert!(apply_fixture(&mut f.h.store, &service(), &unauthorized, now()).is_err());
    // The bound reviewer is not a second developer. The owner checks both
    // the suggested recipient and every pin on the original work.
    for (field, wrong) in [
        ("member", json!("m3")),
        ("from_member", json!("m3")),
        ("attempt", json!(uuid::Uuid::new_v4().to_string())),
        ("history_revision", json!("ac".repeat(32))),
        ("task", json!(ops::tests::task(9))),
    ] {
        let mut changed = serde_json::to_value(choice).unwrap();
        changed["request_id"] = json!(uuid::Uuid::new_v4().to_string());
        changed[field] = wrong;
        let invalid = serde_json::from_value(changed).unwrap();
        assert!(
            apply_fixture(&mut f.h.store, &person(), &invalid, now()).is_err(),
            "{field}"
        );
        assert_eq!(revision(f), rev);
    }
    // Exercise the same JSON parser, writer and reply that a local terminal
    // would use. The simulated caller is confined to this private test store.
    let mut command = serde_json::to_value(choice).unwrap();
    assert_eq!(
        command.as_object_mut().unwrap().remove("op"),
        Some(json!("reassign_attempt"))
    );
    let (applied, exit) = crate::teams::fixture_terminal(&f.config, "reassign-attempt", &command);
    assert_eq!(exit, 0, "{applied}");
    assert_eq!(applied["ok"], true);
    restart(f);
    assert_eq!(
        (applied, 0),
        crate::teams::fixture_terminal(&f.config, "reassign-attempt", &command)
    );
    let ReassignAttempt { member, .. } = &choice.operation else {
        unreachable!()
    };
    assert_eq!(f.h.node(f.body.node).assignee.as_ref(), Some(member));
    let page = f.h.store.journal(TEAM, 100, None).unwrap();
    let mut matching = page
        .rows
        .iter()
        .filter(|e| e.request_id == choice.request_id);
    let entry = matching.next().unwrap();
    assert!(entry.refs.contains(&format!("effect:{}", f.body.id)));
    assert!(entry.refs.contains(&"from_member:m1".to_string()));
    assert!(matching.next().is_none());
    f.body.id = f.h.reopen(f.body.node, member);
    f.body.member = member.clone();
    deliver_and_start(f, true);
}

fn report(f: &mut Fixture, old: &str, external: bool) {
    let expected =
        json!({"attempt": f.body.id, "replaced": old, "old_result": 42, "new_result": 42});
    let answer = if external {
        exchange(
            "ASSIGNMENT",
            json!({
                "node": f.body.node, "attempt": f.body.id, "member": f.body.member,
                "replaced": old, "task": f.task
            }),
        )
    } else {
        expected.clone()
    };
    assert_eq!(answer, expected);
    // Both workers give exactly the same answer. Only the pinned attempt
    // determines which one can move the task.
    let title = f.document().view().unwrap().title;
    assert_eq!(title, SUM);
    let message = |key: &str| format!("{title}\nResult {}", answer[key]);
    let late = holder(f, "m1", "report-attempt", old, &message("old_result"));
    assert_eq!(late["outcome"], "not_applied", "{late}");
    assert_eq!(late["history_saved"], true);
    assert_eq!(late["moved_to_review"], false);
    assert!(!late.to_string().contains(&f.body.id));
    crate::teams::tasks::observe(&f.config.state, &f.task).unwrap();
    assert_eq!(f.document().stage().unwrap(), Stage::Active);
    assert_eq!(
        f.document().attempt_phases().unwrap()[&f.body.id].1,
        Phase::Running
    );
    assert_eq!(f.h.node(f.body.node).state, NodeState::InProgress);

    record(f, &message("new_result"));
}

fn record(f: &mut Fixture, result: &str) {
    let latest = holder(f, &f.body.member, "report-attempt", &f.body.id, result);
    assert_eq!(latest["report"], "ready", "{latest}");
    assert_eq!(latest["moved_to_review"], true);
    crate::teams::tasks::observe(&f.config.state, &f.task).unwrap();
    let text = crate::teams::tasks::report(&f.config.state, &f.task)
        .unwrap()
        .unwrap();
    assert_eq!(text, result);
    let node = f.body.node;
    f.h.run(
        &service(),
        Operation::RecordReport {
            node,
            generation: f.h.store.generation(TEAM, node).unwrap().unwrap(),
            member: f.body.member.clone(),
            text,
            commit: ops::tests::COMMIT.into(),
            notes: vec![],
        },
    )
    .unwrap();
    assert_eq!(f.h.node(node).state, NodeState::Reported);
}

fn staffed() -> Fixture {
    let mut f = Fixture::with_task(
        "codex",
        true,
        None,
        true,
        false,
        SUM,
        "Return the sum of these two numbers.",
    );
    let home = f.lead.machine.clone();
    f.bind("m2", &home);
    f.bind("m3", &home);
    let extra =
        f.h.run(
            &person(),
            Operation::AddMember {
                role: "developer".into(),
                agent: "codex".into(),
                model: "example-model".into(),
                effort: "high".into(),
                account: zerus_team_plan::catalog::AccountChoice::Named {
                    account: "fixture".into(),
                },
            },
        )
        .unwrap();
    assert_eq!(extra.member.as_deref(), Some("m4"));
    f.bind_worktree("m4", &home, "/workspace/example-team-m4".into());
    f
}

fn round_trip(selected: Option<&str>) {
    let external = selected.is_none();
    let mut f = staffed();
    let (next, task) = dependent(&mut f);
    deliver_and_start(&mut f, false);
    let old = f.body.id.clone();
    // Both alternatives are idle here, but the dependency is not done.
    for member in CANDIDATES {
        assert!(f.h.run(&service(), handout(next, member)).is_err());
    }
    let decision = proposal(&f, selected);
    replace(&mut f, &decision);
    assert_ne!(old, f.body.id);
    report(&mut f, &old, external);
    if external {
        f = external_review(f);
    }
    assert_eq!(f.h.accept_decision(f.body.node), 0);
    assert!(f.h.run(&service(), handout(next, &f.body.member)).is_err());
    f = accept_and_finish(f, 2);
    crate::teams::tasks::observe(&f.config.state, &f.task).unwrap();
    assert_eq!(f.h.node(f.body.node).state, NodeState::Accepted);
    let view = f.document().view().unwrap();
    assert_eq!(view.title, SUM);
    let reports: Vec<_> = view
        .log
        .iter()
        .filter(|row| row.kind == "report")
        .map(|r| {
            (
                r.reported_attempt.as_deref(),
                r.report_applied,
                r.text.as_str(),
            )
        })
        .collect();
    assert_eq!(
        reports,
        [
            (Some(old.as_str()), Some(false), READY),
            (Some(f.body.id.as_str()), Some(true), READY),
        ]
    );
    let input: u32 = reports[1]
        .2
        .strip_prefix("Add 19 and 23\nResult ")
        .unwrap()
        .parse()
        .unwrap();
    finish_dependent(f, next, task, input, external);
}

fn finish_dependent(mut f: Fixture, next: u32, task: TaskRef, input: u32, external: bool) {
    let request = request(revision(&f), handout(next, &f.body.member));
    let reserved = apply_fixture(&mut f.h.store, &service(), &request, now()).unwrap();
    restart(&mut f);
    assert_eq!(
        reserved,
        apply_fixture(&mut f.h.store, &service(), &request, now()).unwrap()
    );
    assert!(f.h.run(&service(), handout(next, &f.body.member)).is_err());
    let count: u32 =
        f.h.store
            .db
            .as_ref()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM effects WHERE team=?1 AND node=?2 AND kind='handout'",
                (TEAM, next),
                |row| row.get(0),
            )
            .unwrap();
    assert_eq!(count, 1);
    assert_eq!(f.count(), 2);
    let HandoutIntent {
        effect_request_id, ..
    } = request.operation
    else {
        unreachable!()
    };
    f.body.node = next;
    f.body.id = effect_request_id;
    f.task = task;
    deliver_and_start(&mut f, false);
    let title = f.document().view().unwrap().title;
    assert_eq!(title, format!("Add {input} and {input}"));
    let expected = json!({"attempt": f.body.id, "result": input * 2});
    let answer = if external {
        exchange(
            "DEPENDENT",
            json!({
                "attempt": f.body.id, "node": next, "member": f.body.member, "input": input,
                "title": title
            }),
        )
    } else {
        expected.clone()
    };
    assert_eq!(answer, expected);
    record(&mut f, &format!("Result {}", answer["result"]));
    let f = accept_and_finish(f, 3);
    crate::teams::tasks::observe(&f.config.state, &f.task).unwrap();
    assert_eq!(f.h.node(next).state, NodeState::Accepted);
}

#[test]
fn original_worker_cannot_finish_the_replacement_or_release_dependents() {
    for member in CANDIDATES {
        round_trip(Some(member));
    }
}

#[test]
fn task_edit_without_a_new_team_observation_refuses_reassignment() {
    let mut f = Fixture::with_review_probe("codex", true, None, true);
    f.bind("m2", &f.lead.machine.clone());
    deliver_and_start(&mut f, false);
    let approved = proposal(&f, Some("m2"));
    let before = f.document().revision();
    {
        let store = ProjectStore::open(&f.config.state.join("replica"), &f.task.project).unwrap();
        let mut doc = store.load(&f.task.uuid).unwrap();
        doc.set_title("Changed after approval", &Actor::Person, now())
            .unwrap();
        store.save(&mut doc).unwrap();
    }
    let after = f.document().revision();
    assert_ne!(before, after);
    assert_eq!(revision(&f), approved.expected_revision);
    assert!(apply_fixture(&mut f.h.store, &person(), &approved, now()).is_err());
    assert_eq!(revision(&f), approved.expected_revision);
    assert_eq!(f.document().revision(), after);
    assert_eq!(f.count(), 1);
}

#[test]
#[ignore = "tests/replacement_fixture.py supplies an external scheduler and reviewer"]
fn external_replacement_round_trip() {
    round_trip(None);
    println!("HANDOVER_RETURNED=1");
}
