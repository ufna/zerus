use super::*;
use serde_json::{json, Value};

const A: &str = "10000000-0000-4000-8000-000000000001";
const B: &str = "10000000-0000-4000-8000-000000000002";
const C: &str = "10000000-0000-4000-8000-000000000003";

// Persisted rows from different stages must survive a read without a tick,
// a live membership lookup or a reinterpretation under a new workflow.
fn stored() -> Value {
    let workflow = json!({
        "api":"board.workflow/1","maxRounds":2,
        "stages":[{"id":"write","onReturn":"write"},{"id":"verify","onReturn":"write"}]
    });
    json!({
        "members":[{"memberId":A,"roles":["developer","reviewer"]},
                   {"memberId":B,"roles":["reviewer"]}],
        "tasks":[
            {"id":"docs","title":"Docs","dependsOn":[],"workflow":workflow,
             "roles":["developer","reviewer"],"stage":2,"role":"reviewer","round":1,
             "status":"assigned","attempt":2,"memberId":B,"implementers":[A]},
            {"id":"a","title":"Follow up","dependsOn":["docs"],"workflow":workflow,
             "roles":["developer","reviewer"],"stage":1,"role":"developer","round":1,
             "status":"blocked","attempt":0,"implementers":[]}
        ]
    })
}

fn round_trip(value: Value) {
    let plan: Plan = serde_json::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap();
    plan.validate().unwrap();
    assert_eq!(json!(plan), value);
}

#[test]
fn old_assignments_and_pending_reviews_are_preserved_exactly() {
    round_trip(json!({"tasks":[],"members":[]}));
    round_trip(stored());
    let mut review = stored();
    review["tasks"][0]["status"] = json!("review");
    review["tasks"][0]["note"] = json!("Awaiting a decision");
    round_trip(review);
}

#[test]
fn missing_or_unknown_fields_do_not_turn_into_an_empty_plan() {
    let mut missing = stored();
    missing.as_object_mut().unwrap().remove("tasks");
    let mut newer = stored();
    newer["tasks"][0]["future"] = json!(true);
    for value in [missing, newer, json!({})] {
        assert!(serde_json::from_value::<Plan>(value).is_err());
    }
}

#[test]
fn malformed_projections_are_rejected() {
    let valid = stored();
    for (field, invalid) in [
        ("stage", json!(0)),
        ("stage", json!(u32::MAX)),
        ("round", json!(u32::MAX)),
        ("attempt", json!(1)),
        ("roles", json!(["reviewer", "reviewer"])),
        ("role", json!("developer")),
        ("memberId", json!(A)),
        ("memberId", json!(C)),
        ("id", json!("a")),
        ("dependsOn", json!(["a"])),
        ("dependsOn", json!(["missing"])),
        ("implementers", json!([])),
        ("implementers", json!([A, A])),
        ("status", json!("accepted")),
    ] {
        let mut bad = valid.clone();
        bad["tasks"][0][field] = invalid;
        let plan: Plan = serde_json::from_value(bad).unwrap();
        assert_eq!(plan.validate(), Err(Error::Storage), "{field}");
    }
}

#[test]
fn a_full_plan_with_long_text_and_all_author_ids_fits_the_host_bound() {
    let stages: Vec<_> = (0..12)
        .map(|i| {
            let id = format!("s{i:039}");
            json!({"id":id,"onReturn":id})
        })
        .collect();
    let mut roles = vec!["developer"; 12];
    roles[11] = "reviewer";
    let ids: Vec<_> = (0..MAX_MEMBERS)
        .map(|i| format!("20000000-0000-4000-8000-{i:012}"))
        .collect();
    let members: Vec<_> = ids
        .iter()
        .map(|id| json!({"memberId":id,"roles":["developer","reviewer"]}))
        .collect();
    let tasks: Vec<_> = (0..MAX_TASKS)
        .map(|i| {
            let deps: Vec<_> = (0..i.min(8)).map(|d| format!("t{d:063}")).collect();
            json!({
                "id":format!("t{i:063}"),"title":"𐀀".repeat(160),"dependsOn":deps,
                "workflow":{"api":"board.workflow/1","maxRounds":2,"stages":stages},
                "roles":roles,"stage":12,"role":"reviewer","round":1,"status":"accepted",
                "attempt":33,"note":"𐀀".repeat(500),"implementers":ids
            })
        })
        .collect();
    let full = json!({"members":members,"tasks":tasks});
    assert!(serde_json::to_vec(&full).unwrap().len() < 220 * 1024);
    round_trip(full.clone());
    for (key, extra) in [
        ("tasks", json!({"id":"extra"})),
        ("members", json!({"memberId":C})),
    ] {
        let mut too_many = full.clone();
        let mut item = too_many[key][0].clone();
        item.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        too_many[key].as_array_mut().unwrap().push(item);
        let plan: Plan = serde_json::from_value(too_many).unwrap();
        assert_eq!(plan.validate(), Err(Error::Storage));
    }
}
