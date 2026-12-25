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
