//! One placement recommendation, applied by the original lead's CLI.
use super::*;
use zerus_team_plan::model::{NodeState, Routing};

fn enqueue(f: &Fixture, title: &str) -> u32 {
    let args = [
        "add",
        "--project",
        &f.task.project,
        "--team",
        TEAM,
        "--title",
        title,
        "--json",
    ]
    .map(String::from);
    let (child, path) = f.spawn("agent", &args, title, false);
    let result = f.finish(child, path);
    let team = &result["reply"]["team"];
    assert_eq!(team["queued"], true, "{result}");
    let node = u32::try_from(team["node"].as_u64().unwrap()).unwrap();
    let row = f.h.node(node);
    assert!(row.admitted && !row.hold && row.assignee.is_none());
    assert_eq!(row.state, NodeState::Waiting);
    assert!(row.role.is_empty() && row.pipeline.is_empty());
    node
}

fn placement(f: &Fixture, node: u32, member: Option<&str>) -> Value {
    let revision = f.h.store.team(TEAM).unwrap().unwrap().revision;
    json!({"request_id":uuid::Uuid::new_v4().to_string(), "team":TEAM,
           "expected_revision":revision, "node":node, "role":"developer",
           "pipeline":"reviewed", "assignee":member, "deps":[], "writes":[]})
}

fn route(f: &Fixture, caller: &str, request: &Value, refusal: Option<&str>) -> Value {
    let args = ["route".into(), "--session-only".into(), "--json".into()];
    let (child, path) = f.spawn(caller, &args, &request.to_string(), false);
    let result = f.finish(child, path);
    let reply = &result["reply"];
    if let Some(code) = refusal {
        assert_eq!(result["exit"], 1, "{result}");
        assert_eq!(reply["error"]["code"], code, "{result}");
    } else {
        assert_eq!(result["exit"], 0, "{result}");
        assert_eq!(
            reply["actor"],
            json!({"kind":"session","person":"local","team":TEAM,"member":"lead"})
        );
    }
    reply.clone()
}

#[test]
fn lead_route_is_fenced_and_replays_without_claiming_the_rest() {
    let mut f = Fixture::new();
    completion_tests::accepted(&mut f);
    assert_eq!(call(&f, "team-done")["reply"]["state"], "done");
    crate::teams::tasks::observe(&f.config.state, &f.task).unwrap();
    f.bind("m2", &f.lead.machine.clone());
    f.h.settings(|s| s.routing = Routing::Lead);

    let selected = enqueue(&f, "Selected work");
    let stale = placement(&f, selected, Some("m2"));
    let other = enqueue(&f, "Ordinary work");
    let waiting = f.h.node(other);
    route(&f, "team-lead", &stale, Some("stale_revision"));
    route(
        &f,
        "team-member",
        &placement(&f, selected, Some("m2")),
        Some("not_allowed"),
    );
    assert_eq!(f.h.node(selected).state, NodeState::Waiting);

    let request = placement(&f, selected, Some("m2"));
    let receipt = route(&f, "team-lead", &request, None);
    assert_eq!(f.h.node(selected).assignee.as_deref(), Some("m2"));
    assert_eq!(f.h.node(other), waiting);
    // The service has already reserved this handout when the lead recovers
    // its lost reply in a new process. No new placement or handout follows.
    let id = f.h.intent(selected, "m2");
    let before = f.h.store.team(TEAM).unwrap().unwrap().revision;
    let args = ["route", "--session-only", "--check", "--json"].map(String::from);
    let (child, path) = f.spawn("team-lead", &args, &request.to_string(), false);
    let recovered = f.finish(child, path);
    assert_eq!(recovered["exit"], 0, "{recovered}");
    assert_eq!(recovered["reply"], receipt);
    assert_eq!(route(&f, "team-lead", &request, None), receipt);
    let mut changed = request;
    changed["assignee"] = json!("m1");
    route(&f, "team-lead", &changed, Some("duplicate"));
    assert_eq!(f.h.store.team(TEAM).unwrap().unwrap().revision, before);
    let open = f.h.store.open_effects(TEAM, 2, None).unwrap().rows;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].request_id, id);
    assert_eq!(open[0].member, "m2");

    assert_eq!(f.h.node(other), waiting);
    route(&f, "team-lead", &placement(&f, other, None), None);
    let ordinary = f.h.node(other);
    assert_eq!(ordinary.state, NodeState::Pending);
    assert!(ordinary.assignee.is_none() && !ordinary.hold);
    f.h.intent(other, "m1");
}
