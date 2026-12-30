//! Native queue intake, an independent scheduler and an explicit return.
//! A result is a note under a person's hold, never an attempt by a team member.
use super::*;
use ops::tests::{apply_fixture, request, service};
use ops::Operation::{self, ParkQueue, Pause, ReclaimQueue, Resume};
use ops::{QueuePin, QueueResult};
use zerus_team_plan::model::{Dep, DepKind, Integration, NodeState};

const PROJECT: &str = "example-project";
const TITLES: [&str; 5] = ["Add 19", "Add 23", "Add 7", "Add 11", "Add 13"];
const DEPS: [&[u32]; 5] = [&[], &[], &[1, 2], &[3], &[]];

struct Queue {
    h: Harness,
    lead: ops::Actor,
    tasks: Vec<TaskRef>,
}

fn project(h: &Harness) -> ProjectStore {
    ProjectStore::open(&h.temp.path().join("replica"), PROJECT).unwrap()
}

fn dependencies(node: u32, ids: &[u32]) -> Operation {
    Operation::SetDeps {
        node,
        deps: ids
            .iter()
            .map(|&node| Dep {
                node,
                kind: DepKind::Hard,
            })
            .collect(),
    }
}

fn dispatch(node: u32) -> Operation {
    Operation::HandoutIntent {
        node,
        member: "m1".into(),
        effect_request_id: uuid::Uuid::new_v4().to_string(),
    }
}

fn result(node: u32, value: u32) -> QueueResult {
    QueueResult {
        node,
        receipt: uuid::Uuid::new_v4().to_string(),
        note: format!("Result {value}"),
    }
}

fn partial() -> Vec<QueueResult> {
    vec![result(1, 19), result(2, 23), result(3, 49)]
}

impl Queue {
    fn new() -> Self {
        let mut h = Harness::new();
        h.settings(|settings| settings.integration = Integration::None);
        let lead = h.bind("lead");
        h.bind("m1");
        let home = h.store.team(TEAM).unwrap().unwrap().home;
        let mut tasks = Vec::new();
        for (i, title) in TITLES.iter().enumerate() {
            let task = {
                let store = project(&h);
                let (mut doc, _) = store
                    .new_named_task(
                        title,
                        "Add this value to the results of its dependencies.",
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
                    project: PROJECT.into(),
                    uuid: doc.uuid().into(),
                }
            };
            let intake = crate::teams::tasks::models::send(
                &crate::teams::tasks::Caller {
                    state: h.temp.path(),
                    machine: &home,
                    actor: Actor::Person,
                },
                &task,
                TEAM,
                None,
                None,
            )
            .unwrap();
            let node = intake.node.unwrap();
            assert_eq!(node as usize, i + 1);
            assert_eq!(h.node(node).state, NodeState::Pending);
            if !DEPS[i].is_empty() {
                h.run(&person(), dependencies(node, DEPS[i])).unwrap();
            }
            tasks.push(task);
        }
        Self { h, lead, tasks }
    }

    fn revision(&self) -> u64 {
        self.h.store.team(TEAM).unwrap().unwrap().revision
    }

    fn history(&self) -> Vec<String> {
        let store = project(&self.h);
        self.tasks
            .iter()
            .map(|task| store.load(&task.uuid).unwrap().revision())
            .collect()
    }

    fn park(&self) -> ops::Request {
        let items = self
            .tasks
            .iter()
            .zip(self.history())
            .enumerate()
            .map(|(i, (task, history_revision))| QueuePin {
                node: (i + 1) as u32,
                task: task.clone(),
                history_revision,
                deps: DEPS[i].to_vec(),
            })
            .collect();
        request(
            self.revision(),
            ParkQueue {
                items,
                program: "ab".repeat(32),
            },
        )
    }

    fn reclaim(&self, park: &ops::Request, results: Vec<QueueResult>) -> ops::Request {
        request(
            self.revision(),
            ReclaimQueue {
                transfer: park.request_id.clone(),
                results,
            },
        )
    }

    fn apply(&mut self, r: &ops::Request) -> ops::Reply {
        apply_fixture(&mut self.h.store, &person(), r, now()).unwrap()
    }

    fn refuse(&mut self, r: &ops::Request) {
        let before = self.revision();
        assert!(
            apply_fixture(&mut self.h.store, &person(), r, now()).is_err(),
            "{r:?}"
        );
        assert_eq!(self.revision(), before);
    }

    fn restart(&mut self) {
        self.h.store.db.take().unwrap().close().unwrap();
        self.h.store = Store::open(self.h.temp.path()).unwrap();
    }

    fn hold(&self) -> Option<Value> {
        ops::handover::queue_hold(self.h.store.db.as_ref().unwrap(), TEAM)
            .unwrap()
            .map(|hold| json!(hold))
    }

    fn snapshot(&self) -> Value {
        let store = &self.h.store;
        let team = store.team(TEAM).unwrap().unwrap();
        let roster = store.members(TEAM, 100, None).unwrap();
        let journal = store.journal(TEAM, 100, None).unwrap();
        let queue = store.queue(TEAM, 100, None).unwrap();
        assert!(roster.next.is_none() && journal.next.is_none() && queue.next.is_none());
        let docs = project(&self.h);
        let tasks: Vec<_> = self
            .tasks
            .iter()
            .map(|task| {
                let doc = docs.load(&task.uuid).unwrap();
                let mut view = json!(doc.view().unwrap());
                view["history_revision"] = json!(doc.revision());
                view
            })
            .collect();
        json!({"hold":self.hold().unwrap(),"snapshot":{"team_id":TEAM,"project":PROJECT,
            "team":team,"roster":roster.rows,"journal":journal.rows,
            "queue":queue.rows,"tasks":tasks}})
    }

    fn assert_protected(&mut self, held: &[u32], history: &[String]) {
        assert_eq!(
            self.h.store.team(TEAM).unwrap().unwrap().status,
            TeamStatus::Paused
        );
        assert!(self.hold().is_none());
        assert_eq!(self.history(), history);
        for (i, deps) in DEPS.iter().enumerate() {
            let id = (i + 1) as u32;
            let n = self.h.node(id);
            assert_eq!(n.state, NodeState::Pending);
            assert_eq!(n.hold, held.contains(&id));
            assert_eq!(n.deps.iter().map(|d| d.node).collect::<Vec<_>>(), *deps);
            if n.hold {
                assert!(self
                    .h
                    .run(&self.lead, Operation::Release { node: id })
                    .is_err());
            }
        }
        let counts: (u32, u32, u32) = self
            .h
            .store
            .db
            .as_ref()
            .unwrap()
            .query_row(
                "SELECT (SELECT count(*) FROM effects WHERE team=?1),
                    (SELECT count(*) FROM reports WHERE team=?1),
                    (SELECT count(*) FROM decisions WHERE team=?1)",
                [TEAM],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(counts, (0, 0, 0));
    }

    fn finish(&mut self, park: &ops::Request, reclaim: &ops::Request, history: &[String]) {
        let returned = self.apply(reclaim);
        self.restart();
        assert_eq!(self.apply(reclaim), returned);
        assert_eq!(self.apply(park).revision, park.expected_revision + 1);
        assert_eq!(self.revision(), returned.revision);
        self.assert_protected(&[1, 2, 3], history);
        let rows = self.h.store.journal(TEAM, 100, None).unwrap().rows;
        let mut entries = rows.iter().filter(|r| r.request_id == reclaim.request_id);
        let entry = entries.next().unwrap();
        assert!(entries.next().is_none());
        assert!(entry.text.contains(&park.request_id));
        let ReclaimQueue { results, .. } = &reclaim.operation else {
            unreachable!()
        };
        for r in results {
            let line = format!("#{} ({}) {}", r.node, r.receipt, r.note);
            assert!(entry.text.lines().any(|text| text == line));
        }
        self.h.run(&person(), Resume).unwrap();
        // The returned items are protected, and item 4 still depends on 3.
        // Prove these refusals before reserving item 5 for the same member.
        for id in 1..=4 {
            assert!(self.h.run(&service(), dispatch(id)).is_err(), "{id}");
        }
        self.h.intent(5, "m1");
        assert_eq!(self.apply(reclaim), returned);
        assert_eq!(self.history(), history);
    }
}

#[test]
fn returned_results_hold_only_their_own_tasks_across_restarts() {
    let mut q = Queue::new();
    q.h.run(&person(), Pause).unwrap();
    let history = q.history();
    let park = q.park();
    let parked = q.apply(&park);
    q.restart();
    assert_eq!(q.apply(&park), parked);
    let frozen = q.snapshot();
    assert!(q.h.run(&person(), Resume).is_err());
    assert!(q.h.run(&person(), dependencies(4, &[])).is_err());
    assert!(q.h.run(&person(), q.park().operation).is_err());
    assert_eq!(q.snapshot(), frozen);
    let reclaim = q.reclaim(&park, partial());
    q.finish(&park, &reclaim, &history);
    let mut changed = reclaim;
    let ReclaimQueue { results, .. } = &mut changed.operation else {
        unreachable!()
    };
    results[0].note.push('!');
    q.refuse(&changed);
}

#[test]
fn only_the_owner_can_transfer_an_exact_closed_queue() {
    let mut q = Queue::new();
    q.refuse(&q.park());
    q.h.run(&q.lead, Pause).unwrap();
    q.refuse(&q.park());
    q.h.run(&person(), Resume).unwrap();
    q.h.run(&person(), Pause).unwrap();
    for edit in 0..9 {
        let mut broken = q.park();
        let ParkQueue { items, program } = &mut broken.operation else {
            unreachable!()
        };
        match edit {
            0 => items.clear(),
            1 => {
                items.remove(0);
            }
            2 => {
                items[2].deps.pop().unwrap();
            }
            3 => items[2].task.uuid = items[1].task.uuid.clone(),
            4 => items[3].history_revision = "ff".repeat(32),
            5 => items[4].node = 1,
            6 => items[0].deps.push(4),
            7 => items[2].deps.reverse(),
            _ => *program = "XX".repeat(32),
        }
        q.refuse(&broken);
        assert!(q.hold().is_none());
    }
    let park = q.park();
    for actor in [&q.lead, &service()] {
        assert!(apply_fixture(&mut q.h.store, actor, &park, now()).is_err());
    }
    q.apply(&park);
    let discard = q.reclaim(&park, Vec::new());
    for actor in [&q.lead, &service()] {
        assert!(apply_fixture(&mut q.h.store, actor, &discard, now()).is_err());
    }
    let mut repeated = partial();
    repeated[1].receipt = repeated[0].receipt.clone();
    for attempts in [
        vec![result(3, 49)],
        vec![result(1, 19), result(1, 20)],
        repeated,
        vec![result(6, 19)],
        vec![QueueResult {
            note: String::new(),
            ..result(1, 19)
        }],
        vec![QueueResult {
            note: "Result 19\n#2 Result 23".into(),
            ..result(1, 19)
        }],
        vec![QueueResult {
            receipt: uuid::Uuid::nil().to_string(),
            ..result(1, 19)
        }],
    ] {
        q.refuse(&q.reclaim(&park, attempts));
    }
    let mut wrong = q.reclaim(&park, partial());
    let ReclaimQueue { transfer, .. } = &mut wrong.operation else {
        unreachable!()
    };
    *transfer = uuid::Uuid::new_v4().to_string();
    q.refuse(&wrong);
    assert!(q.h.run(&person(), Resume).is_err());
    let history = q.history();
    let returned = q.apply(&discard);
    q.restart();
    assert_eq!(q.apply(&discard), returned);
    q.assert_protected(&[1, 2, 3, 4, 5], &history);
    q.h.run(&person(), Resume).unwrap();
    assert!(q.h.run(&service(), dispatch(5)).is_err());
    q.h.run(&person(), Operation::Release { node: 5 }).unwrap();
    q.h.intent(5, "m1");
}

#[test]
fn a_restored_task_with_an_earlier_generation_is_not_fresh_work() {
    let mut q = Queue::new();
    q.h.run(&person(), Pause).unwrap();
    // A legacy task can come back without a current attempt or a
    // recorded effect. The retained generation still rules out a loan.
    let db = q.h.store.db.as_ref().unwrap();
    assert_eq!(
        db.execute(
            "UPDATE nodes SET generation=2 WHERE team=?1 AND id=2",
            [TEAM]
        )
        .unwrap(),
        1
    );
    q.refuse(&q.park());
    assert!(q.hold().is_none());
}

#[test]
fn changed_input_blocks_import_but_an_owner_can_discard_and_keep_every_item_held() {
    let mut q = Queue::new();
    q.h.run(&person(), Pause).unwrap();
    let park = q.park();
    q.apply(&park);
    let import = q.reclaim(&park, partial());
    {
        let store = project(&q.h);
        let mut doc = store.load(&q.tasks[0].uuid).unwrap();
        doc.comment("New input while away", &Actor::Person, now())
            .unwrap();
        store.save(&mut doc).unwrap();
    }
    let edited = q.history();
    q.restart();
    q.refuse(&import);
    assert!(q.hold().is_some());
    assert!(q.h.run(&person(), Resume).is_err());
    q.apply(&q.reclaim(&park, Vec::new()));
    q.assert_protected(&[1, 2, 3, 4, 5], &edited);
}

#[test]
#[ignore = "tests/queue_handover_fixture.py supplies an isolated queue scheduler"]
fn external_queue_round_trip() {
    use std::io::Read;
    let mut q = Queue::new();
    q.h.run(&person(), Pause).unwrap();
    let history = q.history();
    let mut park = q.park();
    let ParkQueue { program, .. } = &mut park.operation else {
        unreachable!()
    };
    *program = std::env::var("ZERUS_HANDOVER_DIGEST").unwrap();
    q.apply(&park);
    q.restart();
    let frozen = q.snapshot();
    assert!(frozen.to_string().len() < 524288);
    println!("HANDOVER_SNAPSHOT={frozen}");
    std::io::stdout().flush().unwrap();
    let mut data = String::new();
    std::io::stdin()
        .take(16385)
        .read_to_string(&mut data)
        .unwrap();
    assert!(data.len() <= 16384);
    let mut reply: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(reply["transfer"], park.request_id);
    reply["op"] = json!("reclaim_queue");
    let reclaim: ops::Request = serde_json::from_value(reply).unwrap();
    let ReclaimQueue { results, .. } = &reclaim.operation else {
        unreachable!()
    };
    assert_eq!(results.len(), 3);
    for (r, expected) in results
        .iter()
        .zip([(1, "Result 19"), (2, "Result 23"), (3, "Result 49")])
    {
        assert_eq!((r.node, r.note.as_str()), expected);
    }
    q.restart();
    assert_eq!(frozen, q.snapshot());
    q.finish(&park, &reclaim, &history);
    println!("QUEUE_RETURNED=1");
}
