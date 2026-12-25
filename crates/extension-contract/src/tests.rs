use super::*;
use serde_json::{json, Value};

const EXAMPLE: &str = include_str!("../../../client/src/extensions/examples/fleet-review.json");
const ID: &str = "studio.fleet-review";

fn sample() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

#[test]
fn shared_example_and_canonical_digest() {
    let package = Preview::parse(EXAMPLE).unwrap();
    assert_eq!(json!(package.manifest), sample());
    assert_eq!(
        package.digest,
        "8a856e94853c3d63e0ef4d4dc8b82ed756ef5d2e035c1a7b9652a14caadc915d"
    );
    assert_eq!(
        Preview::parse(&sample().to_string()).unwrap().digest,
        package.digest
    );
    let at_cap = format!("{EXAMPLE}{}", " ".repeat(MAX_BYTES - EXAMPLE.len()));
    assert_eq!(Preview::parse(&at_cap).unwrap().digest, package.digest);
    assert_eq!(Preview::parse(&(at_cap + " ")).unwrap_err(), Error::Limit);
    let mut one = sample();
    one["contributes"].as_array_mut().unwrap().pop();
    one["permissions"].as_array_mut().unwrap().pop();
    one["requires"]["features"].as_array_mut().unwrap().pop();
    Preview::parse(&one.to_string()).unwrap();
}

#[test]
fn strict_json_shapes_and_duplicate_keys_at_every_level() {
    for text in [
        EXAMPLE.replace("\"schema\":", "\"schema\":1, \"schema\":"),
        EXAMPLE.replace("\"extensions\":", r#""\u0065xtensions":1, "extensions":"#),
        EXAMPLE.replace("\"scope\":", "\"scope\":\"selection\", \"scope\":"),
        EXAMPLE.replace("\"schema\":", "\"script\":\"run()\", \"schema\":"),
        EXAMPLE.replace(
            "\"extensions\":",
            "\"url\":\"https://example.test/\", \"extensions\":",
        ),
        EXAMPLE.replace("\"scope\":", "\"label\":\"<html>\", \"scope\":"),
        EXAMPLE.replace("\"query\":", "\"path\":\"../secrets\", \"query\":"),
        format!("{EXAMPLE}{{}}"),
    ] {
        assert_eq!(Preview::parse(&text).unwrap_err(), Error::Invalid);
    }
    let mut positional = sample();
    positional["requires"] = json!([1, sample()["requires"]["features"]]);
    assert_eq!(
        Preview::parse(&positional.to_string()).unwrap_err(),
        Error::Invalid
    );
}

#[test]
fn capability_set_is_derived_exactly_from_the_ordered_metrics() {
    let mut extra = sample()["contributes"].clone();
    extra[1] = extra[0].clone();
    let mut too_many = extra.clone();
    too_many.as_array_mut().unwrap().resize(5, extra[0].clone());
    for (field, replacement, expected) in [
        ("/schema", json!(2), Error::Incompatible),
        ("/requires/extensions", json!(0), Error::Incompatible),
        (
            "/requires/features/1",
            json!("overview.offline/1"),
            Error::Incompatible,
        ),
        ("/requires/features", json!([]), Error::Incompatible),
        ("/contributes/0/id", json!("unavailable"), Error::Invalid),
        ("/contributes/0/id", json!("../folder"), Error::Invalid),
        (
            "/contributes/0/query",
            json!("overview.offline/1"),
            Error::Invalid,
        ),
        (
            "/contributes/0/query",
            json!("file:///keys"),
            Error::Incompatible,
        ),
        (
            "/contributes/0/slot",
            json!("overview.metric/2"),
            Error::Incompatible,
        ),
        ("/contributes/0/scope", json!("fleet"), Error::Incompatible),
        ("/contributes", too_many, Error::Limit),
        ("/contributes", json!([]), Error::Invalid),
        (
            "/permissions/1",
            json!("overview.attention.read/1"),
            Error::Permissions,
        ),
        ("/permissions", json!([]), Error::Permissions),
        (
            "/permissions/2",
            json!("commands.run/1"),
            Error::Permissions,
        ),
    ] {
        let mut candidate = sample();
        if field == "/permissions/2" {
            candidate["permissions"]
                .as_array_mut()
                .unwrap()
                .push(replacement);
        } else {
            *candidate.pointer_mut(field).unwrap() = replacement;
        }
        assert_eq!(
            Preview::parse(&candidate.to_string()).unwrap_err(),
            expected,
            "{field}"
        );
    }
}

#[test]
fn strict_names_and_numeric_versions() {
    for id in [
        "name",
        ".name",
        "a..b",
        "0a.bar",
        "a.b-",
        "a.B",
        "a.b c",
        "a.b/../c",
        "a.b\n",
        "a.b:script",
        "a.è",
        &format!("a.{}", "b".repeat(41)),
    ] {
        assert_eq!(
            Preview::parse(&EXAMPLE.replace(ID, id)).unwrap_err(),
            Error::Invalid
        );
    }
    for version in [
        "1",
        "1.2",
        "1.2.3.4",
        "1.0.0-beta",
        "01.2.3",
        "+1.2.3",
        "1..3",
        "1.0.0 ",
        "4294967296.0.0",
    ] {
        assert_eq!(
            Preview::parse(&EXAMPLE.replace("0.1.0", version)).unwrap_err(),
            Error::Version
        );
    }
}

const BACKGROUND: &str = include_str!("../../../client/src/extensions/examples/background.json");

#[test]
fn background_is_a_selection_view_with_only_the_render_grant() {
    let both = Preview::parse(BACKGROUND).unwrap();
    assert_eq!(
        both.digest,
        "aac578756b6af8d72e9d99bc7a5bdfd8aa2ae826bedb2b6a2eebdb10087a93fe"
    );
    assert_eq!(both.manifest.id(), "studio.background");
    both.verify().unwrap();
    let mut view = json!(both.manifest);
    view["contributes"].as_array_mut().unwrap().remove(0);
    view["requires"]["features"] = json!(["sessions.view/1", "sessions.background/1"]);
    view["permissions"] = json!(["sessions.view.render/1"]);
    let single = Preview::parse(&view.to_string()).unwrap();
    let grants = requirements(single.manifest.contributions()).unwrap();
    assert_eq!(
        grants.features,
        ["sessions.view/1", "sessions.background/1"]
    );
    assert_eq!(grants.permissions, ["sessions.view.render/1"]);
    assert_eq!(
        Preview::parse(std::str::from_utf8(&single.manifest.canonical_json().unwrap()).unwrap())
            .unwrap()
            .digest,
        single.digest
    );

    for (field, replacement, expected) in [
        (
            "/contributes/0/slot",
            json!("overview.metric/1"),
            Error::Incompatible,
        ),
        ("/contributes/0/scope", json!("all"), Error::Incompatible),
        (
            "/contributes/0/query",
            json!("overview.active/1"),
            Error::Incompatible,
        ),
        (
            "/contributes/0/query",
            json!("sessions.background/2"),
            Error::Incompatible,
        ),
        (
            "/permissions",
            json!(["sessions.background.read/1"]),
            Error::Permissions,
        ),
        (
            "/permissions",
            json!(["sessions.view.render/1", "sessions.view.render/1"]),
            Error::Permissions,
        ),
    ] {
        let mut bad = view.clone();
        *bad.pointer_mut(field).unwrap() = replacement;
        assert_eq!(
            Preview::parse(&bad.to_string()).unwrap_err(),
            expected,
            "{field}"
        );
    }
    for field in ["title", "label", "command", "url", "filter", "scripts"] {
        let mut bad = view.clone();
        bad["contributes"][0][field] = json!("forbidden");
        assert_eq!(
            Preview::parse(&bad.to_string()).unwrap_err(),
            Error::Invalid
        );
    }
}

#[test]
fn interleaved_contributions_declare_distinct_slots_first_and_each_query_once() {
    let mut mixed: Value = serde_json::from_str(BACKGROUND).unwrap();
    mixed["contributes"]
        .as_array_mut()
        .unwrap()
        .push(sample()["contributes"][1].clone());
    mixed["requires"]["features"]
        .as_array_mut()
        .unwrap()
        .push(json!("overview.offline/1"));
    mixed["permissions"]
        .as_array_mut()
        .unwrap()
        .push(json!("overview.offline.read/1"));
    Preview::parse(&mixed.to_string()).unwrap();
    mixed["contributes"].as_array_mut().unwrap().swap(0, 1);
    assert_eq!(
        Preview::parse(&mixed.to_string()).unwrap_err(),
        Error::Incompatible
    );
    mixed["requires"]["features"] = json!([
        "sessions.view/1",
        "overview.metric/1",
        "sessions.background/1",
        "overview.attention/1",
        "overview.offline/1"
    ]);
    assert_eq!(
        Preview::parse(&mixed.to_string()).unwrap_err(),
        Error::Permissions
    );
    mixed["permissions"].as_array_mut().unwrap().swap(0, 1);
    Preview::parse(&mixed.to_string()).unwrap();
    let mut duplicated = mixed.clone();
    duplicated["requires"]["features"]
        .as_array_mut()
        .unwrap()
        .insert(2, json!("overview.metric/1"));
    assert_eq!(
        Preview::parse(&duplicated.to_string()).unwrap_err(),
        Error::Incompatible
    );
    let mut duplicate_view = mixed["contributes"][0].clone();
    duplicate_view["id"] = json!("other");
    mixed["contributes"]
        .as_array_mut()
        .unwrap()
        .push(duplicate_view);
    assert_eq!(
        Preview::parse(&mixed.to_string()).unwrap_err(),
        Error::Invalid
    );
}

const INSPECTOR_EXAMPLE: &str =
    include_str!("../../../client/src/extensions/examples/inspector.json");

#[test]
fn inspector_cards_declare_independent_render_permissions() {
    let both = Preview::parse(INSPECTOR_EXAMPLE).unwrap();
    assert_eq!(both.manifest.id(), "studio.inspector");
    assert_eq!(both.manifest.version(), Ok([0, 1, 0]));
    assert_eq!(
        both.digest,
        "d26549ade179d586292e41af2eb9ab2f62ba7d6e5b6c405e5809de2e85ab7a47"
    );
    both.verify().unwrap();
    for (index, query, grant) in [
        (0, "session.progress/1", "session.progress.render/1"),
        (1, "session.subagents/1", "session.subagents.render/1"),
    ] {
        let mut single = json!(both.manifest);
        single["contributes"] = json!([both.manifest.contributions()[index]]);
        single["requires"]["features"] = json!(["session.inspector/1", query]);
        single["permissions"] = json!([grant]);
        let checked = Preview::parse(&single.to_string()).unwrap();
        let required = requirements(checked.manifest.contributions()).unwrap();
        assert_eq!(required.permissions, [grant]);
        assert_eq!(required.features, ["session.inspector/1", query]);
        single["permissions"] = json!(both.manifest.permissions);
        assert_eq!(
            Preview::parse(&single.to_string()).unwrap_err(),
            Error::Permissions
        );
    }
}

#[test]
fn inspector_rejects_other_scopes_slots_queries_and_data_access() {
    let manifest: Value = serde_json::from_str(INSPECTOR_EXAMPLE).unwrap();
    for (field, replacement, expected) in [
        ("/contributes/0/scope", "fleet", Error::Incompatible),
        (
            "/contributes/1/slot",
            "sessions.view/1",
            Error::Incompatible,
        ),
        (
            "/contributes/0/query",
            "session.messages/1",
            Error::Incompatible,
        ),
        (
            "/contributes/0/query",
            "session.subagents/1",
            Error::Invalid,
        ),
        ("/contributes/1/id", "progress", Error::Invalid),
        (
            "/permissions/0",
            "session.progress.read/1",
            Error::Permissions,
        ),
        (
            "/permissions/1",
            "session.subagents.read/1",
            Error::Permissions,
        ),
    ] {
        let mut bad = manifest.clone();
        *bad.pointer_mut(field).unwrap() = json!(replacement);
        assert_eq!(
            Preview::parse(&bad.to_string()).unwrap_err(),
            expected,
            "{field}"
        );
    }
    for extra in ["session", "fields", "filter", "command", "script", "url"] {
        let mut bad = manifest.clone();
        bad["contributes"][0][extra] = json!("forbidden");
        assert_eq!(
            Preview::parse(&bad.to_string()).unwrap_err(),
            Error::Invalid,
            "{extra}"
        );
    }
}

const ACTIVITY: &str = include_str!("../../../client/src/extensions/examples/activity.json");

#[test]
fn activity_breakdown_is_a_selection_card_without_data_or_storage_access() {
    let preview = Preview::parse(ACTIVITY).unwrap();
    assert_eq!(preview.manifest.id(), "studio.activity");
    assert_eq!(preview.manifest.version(), Ok([0, 1, 0]));
    assert_eq!(
        preview.digest,
        "99c037eff0e482b4fd30b7a2530629c0c63417e713fa14ba079b9eefc63afd0c"
    );
    preview.verify().unwrap();
    let required = requirements(preview.manifest.contributions()).unwrap();
    assert_eq!(
        required.features,
        ["session.inspector/1", "activity.breakdown/1"]
    );
    assert_eq!(required.permissions, ["activity.breakdown.render/1"]);

    for (field, replacement, expected) in [
        ("/contributes/0/scope", "all", Error::Incompatible),
        (
            "/contributes/0/slot",
            "sessions.view/1",
            Error::Incompatible,
        ),
        (
            "/contributes/0/slot",
            "overview.metric/1",
            Error::Incompatible,
        ),
        (
            "/contributes/0/query",
            "activity.journal/1",
            Error::Incompatible,
        ),
        (
            "/contributes/0/query",
            "activity.breakdown/2",
            Error::Incompatible,
        ),
        (
            "/permissions/0",
            "activity.breakdown.read/1",
            Error::Permissions,
        ),
        (
            "/permissions/0",
            "activity.snapshot.write/1",
            Error::Permissions,
        ),
    ] {
        let mut bad = json!(preview.manifest);
        *bad.pointer_mut(field).unwrap() = json!(replacement);
        assert_eq!(
            Preview::parse(&bad.to_string()).unwrap_err(),
            expected,
            "{field}"
        );
    }
    for field in [
        "snapshot",
        "session",
        "query_text",
        "limit",
        "include_inherited",
    ] {
        let mut bad = json!(preview.manifest);
        bad["contributes"][0][field] = json!(true);
        assert_eq!(
            Preview::parse(&bad.to_string()).unwrap_err(),
            Error::Invalid,
            "{field}"
        );
    }
}

#[test]
fn all_three_slots_share_one_ordered_four_contribution_budget() {
    let mut mixed: Value = serde_json::from_str(INSPECTOR_EXAMPLE).unwrap();
    let background: Value = serde_json::from_str(BACKGROUND).unwrap();
    mixed["contributes"] = json!([
        mixed["contributes"][1],
        background["contributes"][0],
        background["contributes"][1],
        mixed["contributes"][0]
    ]);
    mixed["requires"]["features"] = json!([
        "session.inspector/1",
        "overview.metric/1",
        "sessions.view/1",
        "session.subagents/1",
        "overview.attention/1",
        "sessions.background/1",
        "session.progress/1"
    ]);
    mixed["permissions"] = json!([
        "session.subagents.render/1",
        "overview.attention.read/1",
        "sessions.view.render/1",
        "session.progress.render/1"
    ]);
    Preview::parse(&mixed.to_string())
        .unwrap()
        .verify()
        .unwrap();
    for (path, error) in [
        ("/requires/features", Error::Incompatible),
        ("/permissions", Error::Permissions),
    ] {
        let mut bad = mixed.clone();
        bad.pointer_mut(path)
            .unwrap()
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        assert_eq!(Preview::parse(&bad.to_string()).unwrap_err(), error);
    }
    // Sharing the inspector slot does not let the original card's grant
    // authorize a breakdown, even if all other contributions are unchanged.
    let activity: Value = serde_json::from_str(ACTIVITY).unwrap();
    mixed["contributes"][3] = activity["contributes"][0].clone();
    mixed["requires"]["features"][6] = json!("activity.breakdown/1");
    assert_eq!(
        Preview::parse(&mixed.to_string()).unwrap_err(),
        Error::Permissions
    );
    mixed["permissions"][3] = json!("activity.breakdown.render/1");
    Preview::parse(&mixed.to_string())
        .unwrap()
        .verify()
        .unwrap();
    mixed["contributes"]
        .as_array_mut()
        .unwrap()
        .push(sample()["contributes"][1].clone());
    assert_eq!(
        Preview::parse(&mixed.to_string()).unwrap_err(),
        Error::Limit
    );
}
