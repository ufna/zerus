//! External placement on a native roster. The private test models availability,
//! terminal receipts and task observations. The real actor reserves every send.
use super::super::{
    ports::{DeliveryResult, Ports},
    Runtime,
};
use super::*;
use crate::teams::ops::{self, Actor, HandoutOutcome, Operation, TaskStage};
use zerus_team_plan::problem::code;
use zerus_team_plan::ready::{self, MemberView, PlanView};

#[derive(Default)]
struct Terminals(Vec<(u32, String, String)>);

impl Ports for Terminals {
    fn changes(&mut self, _: &str, _: &str, _: u64) -> Result<zerus_replica::Changes> {
        Ok(zerus_replica::Changes {
            generation: "fixture".into(),
            offset: 0,
            documents: Some(Default::default()),
        })
    }
    fn observe(&mut self, _: &mut Store, _: &TaskRef) -> Result<()> {
        Ok(())
    }
    fn free(&mut self, _: &Team, member: &Member) -> Result<bool> {
        Ok(member.session.is_some() && member.role == "developer")
    }
    fn deliver(&mut self, _: &Team, node: &Node, member: &Member, id: &str) -> DeliveryResult {
        assert!(self
            .0
            .iter()
            .all(|(n, _, request)| *n != node.id && request != id));
        self.0.push((node.id, member.id.clone(), id.into()));
        HandoutOutcome::Submitted { receipt: id.into() }.into()
    }
}

fn team(h: &Harness) -> Team {
    h.store.team(TEAM).unwrap().unwrap()
}

// Reopen the operation store and the service ledger on every pass.
fn tick(h: &mut Harness, ports: &mut Terminals) {
    h.store = Store::open(h.temp.path()).unwrap();
    let mut actor = Runtime::open(h.temp.path(), &team(h).home).unwrap();
    actor.begin_pass();
    actor.tick(&mut h.store, ports, TEAM, 2000, false).unwrap();
}

fn started(h: &mut Harness, ports: &Terminals, count: usize, node: u32, member: &str) {
    assert_eq!(ports.0.len(), count);
    let (actual, worker, id) = ports.0.last().unwrap();
    assert_eq!((*actual, worker.as_str()), (node, member));
    let mut observation = h.observation(node, TaskStage::InProgress);
    observation.attempt = 1;
    observation.attempt_id = id.clone();
    h.run(&service(), Operation::ObserveTask { node, observation })
        .unwrap();
    assert_eq!(h.node(node).state, NodeState::InProgress);
}

fn queue(h: &mut Harness, lead: &Actor, number: u32, predecessors: &[u32], path: &str) -> u32 {
    let node = h.add(lead, number);
    h.run(
        lead,
        Operation::Route {
            node,
            role: "developer".into(),
            pipeline: "reviewed".into(),
            deps: predecessors
                .iter()
                .map(|&node| Dep {
                    node,
                    kind: DepKind::Hard,
                })
                .collect(),
            writes: vec![path.into()],
            assignee: None,
        },
    )
    .unwrap();
    node
}

#[derive(Debug, PartialEq, Eq)]
struct Offer {
    revision: u64,
    nodes: Vec<u32>,
    workers: Vec<Member>,
}

fn offer(h: &Harness, ports: &mut Terminals) -> Offer {
    let team = team(h);
    assert_eq!(team.status, TeamStatus::Paused);
    assert!(h.store.open_effects(TEAM, 1, None).unwrap().rows.is_empty());
    let state = ops::readiness(&h.store, TEAM).unwrap();
    let workers: Vec<_> = h
        .store
        .members(TEAM, 20, None)
        .unwrap()
        .rows
        .into_iter()
        .filter(|m| m.state == MemberState::Active && ports.free(&team, m).unwrap())
        .collect();
    let members: Vec<_> = workers
        .iter()
        .map(|m| MemberView {
            id: m.id.clone(),
            role: m.role.clone(),
            state: m.state,
            free: true,
        })
        .collect();
    let view = PlanView {
        phases: &state.phases,
        nodes: &state.nodes,
        members: &members,
        lead: &team.lead,
        integration: team.settings.integration,
    };
    let nodes = ready::ready(&view);
    // Both tasks are eligible separately, but share a write. Native order
    // alone would give the earlier one to the first free developer.
    let native = ready::team_handouts(&view, Some(&team));
    assert_eq!(nodes.len(), 2);
    assert_eq!(workers.len(), 2);
    assert_eq!(native.len(), 1);
    assert_eq!(native[0].node, nodes[0]);
    assert_eq!(native[0].member, workers[0].id);
    for &id in &nodes {
        let n = h.node(id);
        assert!(n.assignee.is_none() && workers.iter().all(|m| m.role == n.role));
    }
    Offer {
        revision: team.revision,
        nodes,
        workers,
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    node: u32,
    member: u32,
}

fn external(offer: &Offer) -> Choice {
    use std::io::{BufRead, Read, Write};
    // One-based positions only. No raw session, task or team identifiers.
    let positions = |count: usize| json!((1..=count).collect::<Vec<_>>());
    println!(
        r#"SCHEDULE_SNAPSHOT={{"ready":{},"members":{}}}"#,
        positions(offer.nodes.len()),
        positions(offer.workers.len())
    );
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

fn round_trip(choose: impl FnOnce(&Offer) -> Choice) {
    let mut h = Harness::new();
    h.settings(|s| s.integration = Integration::None);
    let lead = h.bind("lead");
    let worker = h.bind("m1");
    h.bind("m2");
    let roster = h.store.members(TEAM, 20, None).unwrap().rows;
    let initial = h.add(&lead, 1);
    let earlier = queue(&mut h, &lead, 2, &[initial], "src/shared.rs");
    let later = queue(&mut h, &lead, 3, &[initial], "src/shared.rs");
    let last = queue(&mut h, &lead, 4, &[earlier, later], "src/other.rs");
    let mut ports = Terminals::default();
    tick(&mut h, &mut ports);
    started(&mut h, &ports, 1, initial, "m1");
    h.run(&lead, Operation::Pause).unwrap();
    h.observe(initial, TaskStage::Done);
    let prior = h.store.effects(TEAM, 20, None).unwrap().rows.remove(0);
    let original = offer(&h, &mut ports);
    let selected = choose(&original);
    // The test policy must change both axes of the default choice.
    assert_eq!((selected.node, selected.member), (2, 2));
    assert_eq!(original, offer(&h, &mut ports));
    let node = original.nodes[(selected.node - 1) as usize];
    let member = &original.workers[(selected.member - 1) as usize].id;
    assert_eq!((node, member.as_str()), (later, "m2"));
    let work = h.node(node);
    let hold = request(original.revision, Operation::Hold { node: earlier });
    let held = ops::apply(&mut h.store, &lead, &hold, 2100).unwrap();
    let placement = Operation::Route {
        node,
        role: work.role,
        pipeline: work.pipeline,
        deps: work.deps.clone(),
        writes: work.writes.clone(),
        assignee: Some(member.clone()),
    };
    let stale = request(original.revision, placement.clone());
    refused(
        ops::apply(&mut h.store, &lead, &stale, 2100),
        code::STALE_REVISION,
    );
    let untrusted = request(held.revision, placement.clone());
    refused(
        ops::apply(&mut h.store, &worker, &untrusted, 2100),
        code::NOT_ALLOWED,
    );
    let route = request(held.revision, placement);
    let applied = ops::apply(&mut h.store, &lead, &route, 2100).unwrap();
    h.store = Store::open(h.temp.path()).unwrap();
    assert_eq!(
        applied,
        ops::apply(&mut h.store, &lead, &route, 2101).unwrap()
    );
    assert_eq!(h.node(node).deps, work.deps);
    assert_eq!(h.node(node).writes, work.writes);
    let resume = request(applied.revision, Operation::Resume);
    ops::apply(&mut h.store, &lead, &resume, 2102).unwrap();
    tick(&mut h, &mut ports);
    started(&mut h, &ports, 2, node, member);

    // Return the unassigned task to native dispatch. Its shared file is
    // occupied, and the final task still needs both predecessors.
    h.run(&lead, Operation::Release { node: earlier }).unwrap();
    assert!(h.node(earlier).assignee.is_none() && !h.node(earlier).hold);
    tick(&mut h, &mut ports);
    assert_eq!(ports.0.len(), 2);
    h.observe(node, TaskStage::Done);
    tick(&mut h, &mut ports);
    started(&mut h, &ports, 3, earlier, "m1");
    tick(&mut h, &mut ports);
    assert_eq!(ports.0.len(), 3);
    h.observe(earlier, TaskStage::Done);
    tick(&mut h, &mut ports);
    started(&mut h, &ports, 4, last, "m1");
    h.observe(last, TaskStage::Done);
    tick(&mut h, &mut ports);
    assert_eq!(h.store.members(TEAM, 20, None).unwrap().rows, roster);
    let effects = h.store.effects(TEAM, 20, None).unwrap().rows;
    assert_eq!(effects.len(), 4);
    assert!(effects.contains(&prior));
    for (node, member, request_id) in &ports.0 {
        let effect = effects
            .iter()
            .find(|e| e.request_id == *request_id)
            .unwrap();
        assert_eq!((effect.node, &effect.member), (*node, member));
        assert_eq!(effect.kind, "handout");
        assert_eq!(effect.state, "observed_done");
        assert_eq!(
            effect.outcome,
            Some(json!({"status":"submitted","receipt":request_id}))
        );
        assert_eq!(h.node(*node).state, NodeState::Accepted);
    }
}

#[test]
fn lead_chooses_one_handout_and_returns_the_rest() {
    round_trip(|_| Choice { node: 2, member: 2 });
}

#[test]
#[ignore = "the external scheduling controller supplies one choice"]
fn external_scheduling_round_trip() {
    round_trip(external);
    println!("SCHEDULE_RETURNED=1");
}
