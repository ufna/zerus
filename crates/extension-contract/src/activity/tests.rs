use super::*;
use crate::{requirements, Manifest, Preview};
use serde_json::{json, Value};

const EXAMPLE: &str =
    include_str!("../../../../client/src/extensions/examples/activity-groups.json");
const BREAKDOWN: &str = include_str!("../../../../client/src/extensions/examples/activity.json");

fn sample() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

#[test]
fn shared_example_pins_rules_including_order_and_display() {
    let package = Preview::parse(EXAMPLE).unwrap();
    assert_eq!(package.manifest.id(), "studio.groups");
    assert_eq!(package.manifest.version(), Ok([0, 1, 0]));
    assert_eq!(
        package.digest,
        "ec4d78f6d39bcdbc9fbbd20be7d3e89bb75ced6e4bb61e90b5c0bb4e5f02fef6"
    );
    package.verify().unwrap();
    let grants = requirements(package.manifest.contributions()).unwrap();
    assert_eq!(
        grants.features,
        ["session.inspector/1", "activity.groups/1"]
    );
    assert_eq!(grants.permissions, ["activity.groups.render/1"]);
    assert_eq!(
        Preview::parse(&sample().to_string()).unwrap().digest,
        package.digest
    );
    for path in [
        "/contributes/0/rules/groups",
        "/contributes/0/rules/groups/0/kinds",
    ] {
        let mut reordered = sample();
        reordered
            .pointer_mut(path)
            .unwrap()
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        assert_ne!(
            Preview::parse(&reordered.to_string()).unwrap().digest,
            package.digest
        );
    }
    let counts = Preview::parse(&EXAMPLE.replace("bars", "counts")).unwrap();
    assert_ne!(counts.digest, package.digest);
}

#[test]
fn desktop_and_checker_accept_the_same_exact_event_names() {
    let desktop: Vec<String> = serde_json::from_str(include_str!(
        "../../../../client/src/extensions/activity-kinds.json"
    ))
    .unwrap();
    assert_eq!(desktop, ACTIVITY_KINDS);
    let mut full = sample();
    full["contributes"][0]["rules"]["groups"] = json!([
        {"id":"a".repeat(40), "kinds":&desktop[..8]},
        {"id":"b-2", "kinds":&desktop[8..]}
    ]);
    Preview::parse(&full.to_string()).unwrap();
    full["contributes"][0]["rules"]["groups"] = json!([
        {"id":"x", "kinds":&desktop[..9]}
    ]);
    assert_eq!(Preview::parse(&full.to_string()).unwrap_err(), Error::Limit);
    let groups: Vec<_> = desktop
        .iter()
        .take(5)
        .enumerate()
        .map(|(i, k)| json!({"id":format!("x{i}"),"kinds":[k]}))
        .collect();
    full["contributes"][0]["rules"]["groups"] = json!(groups);
    assert_eq!(Preview::parse(&full.to_string()).unwrap_err(), Error::Limit);
    full["contributes"][0]["rules"]["groups"]
        .as_array_mut()
        .unwrap()
        .pop();
    Preview::parse(&full.to_string()).unwrap();
}

#[test]
fn rules_are_required_for_groups_and_forbidden_elsewhere_even_as_null() {
    let mut missing = sample();
    let rules = missing["contributes"][0]
        .as_object_mut()
        .unwrap()
        .remove("rules")
        .unwrap();
    assert_eq!(
        Preview::parse(&missing.to_string()).unwrap_err(),
        Error::Invalid
    );
    let mut old: Value = serde_json::from_str(BREAKDOWN).unwrap();
    for value in [Value::Null, rules] {
        old["contributes"][0]["rules"] = value;
        let text = old.to_string();
        assert_eq!(Preview::parse(&text).unwrap_err(), Error::Invalid);
        assert_eq!(
            serde_json::from_str::<Manifest>(&text)
                .map_err(|_| Error::Invalid)
                .and_then(|m| m.digest()),
            Err(Error::Invalid)
        );
    }
    for text in [
        EXAMPLE.replace("\"groups\":", r#""\u0067roups": [], "groups":"#),
        EXAMPLE.replace("\"kinds\":", r#""kinds": [], "kinds":"#),
        EXAMPLE.replace("\"rules\":", r#""rules": null, "rules":"#),
        EXAMPLE.replace("\"display\":", r#""limit": 999, "display":"#),
        EXAMPLE.replace("\"kinds\":", r#""filter": "text", "kinds":"#),
    ] {
        assert_eq!(Preview::parse(&text).unwrap_err(), Error::Invalid);
    }
}

#[test]
fn rules_reject_unknown_or_repeated_kinds_and_invalid_groups() {
    for (field, value) in [
        ("", Value::Null),
        ("/display", json!("script")),
        ("/display", Value::Null),
        ("/groups", json!([])),
        ("/groups/0", json!(["x", ["Stop"]])),
        ("/groups/0/id", json!("a".repeat(41))),
        ("/groups/0/id", json!("no-")),
        ("/groups/0/id", json!("tools")),
        ("/groups/0/kinds", json!([])),
        ("/groups/0/kinds/0", Value::Null),
        ("/groups/0/kinds/0", json!("stop")),
        ("/groups/0/kinds/0", json!("Unknown")),
        ("/groups/0/kinds/0", json!("AgentMessage")),
        ("/groups/0/kinds/0", json!("PreToolUse")),
    ] {
        let mut bad = sample();
        *bad["contributes"][0]["rules"].pointer_mut(field).unwrap() = value;
        assert_eq!(
            Preview::parse(&bad.to_string()).unwrap_err(),
            Error::Invalid,
            "{field}"
        );
    }
}

#[test]
fn grouped_and_fixed_breakdowns_share_one_slot_but_need_both_render_grants() {
    let mut mixed = sample();
    let fixed: Value = serde_json::from_str(BREAKDOWN).unwrap();
    mixed["contributes"]
        .as_array_mut()
        .unwrap()
        .push(fixed["contributes"][0].clone());
    mixed["requires"]["features"] = json!([
        "session.inspector/1",
        "activity.groups/1",
        "activity.breakdown/1"
    ]);
    assert_eq!(
        Preview::parse(&mixed.to_string()).unwrap_err(),
        Error::Permissions
    );
    mixed["permissions"] = json!(["activity.groups.render/1", "activity.breakdown.render/1"]);
    Preview::parse(&mixed.to_string()).unwrap();
}
