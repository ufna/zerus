//! Public authoring and host APIs must agree on identity even when a host
//! cannot activate a package from a verified catalog.
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use zerus_extension_contract::{
    compatibility, slot_contracts, verify_catalog_target, verify_signed_catalog, Catalog,
    CatalogEdition, Error, Preview, SignedCatalog, MAX_BYTES,
};

const INSPECTOR: &str = "session.inspector/1";
const METRIC: &str = "overview.metric/1";
const VIEW: &str = "sessions.view/1";
const PLAN: &str = include_str!("../../../client/src/extensions/examples/inspector.json");
const COUNTS: &str = include_str!("../../../client/src/extensions/examples/activity.json");
const GROUPS: &str = include_str!("../../../client/src/extensions/examples/activity-groups.json");
const BACKGROUND: &str = include_str!("../../../client/src/extensions/examples/background.json");

fn rows(text: &str) -> Vec<(&'static str, u16, u16)> {
    compatibility(text)
        .unwrap()
        .iter()
        .map(|r| (r.slot, r.required, r.supported))
        .collect()
}

#[test]
fn legacy_bytes_and_implicit_floors_are_stable() {
    assert_eq!(rows(PLAN), [(INSPECTOR, 0, 3)]);
    assert_eq!(rows(COUNTS), [(INSPECTOR, 1, 3)]);
    assert_eq!(rows(GROUPS), [(INSPECTOR, 2, 3)]);
    assert_eq!(rows(BACKGROUND), [(METRIC, 0, 0), (VIEW, 0, 0)]);
    for text in [PLAN, COUNTS, GROUPS, BACKGROUND] {
        // These schema-order fixtures have no whitespace inside strings.
        let expected = text.split_whitespace().collect::<String>();
        let local = Preview::parse(text).unwrap();
        assert_eq!(
            local.manifest.canonical_json().unwrap(),
            expected.as_bytes()
        );
        assert_eq!(Preview::for_catalog(text).unwrap().digest, local.digest);
        local.verify().unwrap();
    }
}

#[test]
fn advertised_queries_match_host_admission_and_grants() {
    let mut seen = BTreeSet::new();
    for slot in slot_contracts() {
        for item in slot.queries {
            assert!(seen.insert(item.query));
            let mut manifest: Value = serde_json::from_str(GROUPS).unwrap();
            let contribution = &mut manifest["contributes"][0];
            contribution["slot"] = json!(slot.slot);
            contribution["query"] = json!(item.query);
            if item.query != "activity.groups/1" {
                contribution.as_object_mut().unwrap().remove("rules");
            }
            manifest["requires"]["features"] = json!([slot.slot, item.query]);
            manifest["permissions"] = json!([item.permission]);
            let text = manifest.to_string();
            let since = match item.query {
                "activity.groups/1" => 2,
                "activity.breakdown/1" => 1,
                _ => 0,
            };
            assert_eq!(item.since, since);
            assert_eq!(rows(&text), [(slot.slot, since, slot.minor)]);
            Preview::parse(&text).unwrap();
        }
    }
    assert_eq!(seen.len(), 9);
}

fn minimum(text: &str, value: Value) -> String {
    let mut manifest: Value = serde_json::from_str(text).unwrap();
    manifest["requires"]["minimum"] = value;
    manifest.to_string()
}

#[test]
fn explicit_floors_can_raise_but_never_lower_query_requirements() {
    let one = json!([{"slot":INSPECTOR, "minor":1}]);
    let text = minimum(PLAN, one.clone());
    assert_eq!(rows(&text), [(INSPECTOR, 1, 3)]);
    let package = Preview::parse(&text).unwrap();
    let bytes = String::from_utf8(package.manifest.canonical_json().unwrap()).unwrap();
    assert!(bytes.contains(r#""minimum":[{"slot":"session.inspector/1","minor":1}]"#));
    assert_eq!(Preview::for_catalog(&bytes).unwrap().digest, package.digest);
    let weaker = minimum(GROUPS, one);
    assert_eq!(rows(&weaker), [(INSPECTOR, 2, 3)]);
    assert_ne!(
        Preview::parse(&weaker).unwrap().digest,
        Preview::parse(GROUPS).unwrap().digest
    );
}

fn mixed() -> String {
    // The slot order differs from the registry, and a later contribution
    // raises the inspector floor across intervening slots.
    let plan: Value = serde_json::from_str(PLAN).unwrap();
    let bg: Value = serde_json::from_str(BACKGROUND).unwrap();
    let groups: Value = serde_json::from_str(GROUPS).unwrap();
    json!({
        "schema":1,"id":"orbit.mixed","version":"9.8.7",
        "requires":{"extensions":1,"features":[
            INSPECTOR, VIEW, METRIC, "session.progress/1", "sessions.background/1",
            "overview.attention/1", "activity.groups/1"
        ]},
        "contributes":[plan["contributes"][0],bg["contributes"][1],
            bg["contributes"][0],groups["contributes"][0]],
        "permissions":["session.progress.render/1","sessions.view.render/1",
            "overview.attention.read/1","activity.groups.render/1"]
    })
    .to_string()
}

#[test]
fn minimum_is_an_ordered_subset_of_first_slot_occurrences() {
    let text = mixed();
    assert_eq!(
        rows(&text),
        [(INSPECTOR, 2, 3), (VIEW, 0, 0), (METRIC, 0, 0)]
    );
    let inspector = json!({"slot":INSPECTOR,"minor":2});
    let metric = json!({"slot":METRIC,"minor":65535});
    Preview::parse(&minimum(&text, json!([inspector]))).unwrap();
    let future = minimum(&text, json!([inspector, metric]));
    assert_eq!(
        rows(&future),
        [(INSPECTOR, 2, 3), (VIEW, 0, 0), (METRIC, u16::MAX, 0)]
    );
    assert_eq!(Preview::parse(&future).unwrap_err(), Error::Incompatible);
    assert_eq!(
        Preview::for_catalog(&future).unwrap().verify(),
        Err(Error::Incompatible)
    );
    for invalid in [json!([metric, inspector]), json!([inspector, inspector])] {
        reject(&minimum(&text, invalid));
    }
    reject(&minimum(PLAN, json!([metric])));
}

fn reject(text: &str) {
    assert!(compatibility(text).is_err());
    assert!(Preview::for_catalog(text).is_err());
    assert!(Preview::parse(text).is_err());
}

#[test]
fn original_json_must_have_one_unambiguous_minimum() {
    for value in [
        json!(null),
        json!([]),
        json!({}),
        json!([null]),
        json!([[INSPECTOR, 2]]),
        json!([{"slot":INSPECTOR}]),
        json!([{"minor":2}]),
        json!([{"slot":INSPECTOR,"minor":2,"major":1}]),
        json!([{"slot":"session.inspector/2","minor":2}]),
        json!([{"slot":"activity.groups/1","minor":2}]),
    ] {
        reject(&minimum(PLAN, value));
    }
    for minor in [
        json!(null),
        json!(false),
        json!("2"),
        json!(-1),
        json!(0),
        json!(2.0),
        json!(65536),
    ] {
        reject(&minimum(PLAN, json!([{"slot":INSPECTOR,"minor":minor}])));
    }
    let valid = minimum(PLAN, json!([{"slot":INSPECTOR,"minor":2}]));
    reject(&valid.replace(r#""minor":2"#, r#""minor":2,"\u006dinor":2"#));
    reject(&valid.replace(r#""minimum":"#, r#""minimum":[],"minimum":"#));
    reject(&format!(
        "{valid}{}",
        " ".repeat(MAX_BYTES + 1 - valid.len())
    ));
}

fn future() -> String {
    minimum(
        &PLAN.replace("studio.inspector", "orbit.plan"),
        json!([{"slot":INSPECTOR,"minor":4}]),
    )
}

#[test]
fn unsupported_minor_does_not_hide_bad_majors_or_grants() {
    let text = future();
    for (from, to) in [
        (INSPECTOR, "session.inspector/2"),
        ("session.progress/1", "session.progress/2"),
        ("session.progress/1", "session.unknown/1"),
        ("session.progress.render/1", "session.progress.render/2"),
        ("selection", "global"),
        (r#""schema":1"#, r#""schema":2"#),
        (r#""extensions":1"#, r#""extensions":2"#),
    ] {
        reject(&text.replace(from, to));
    }
    let wrong = text.replace("session.progress.render/1", "activity.groups.render/1");
    assert_eq!(
        Preview::for_catalog(&wrong).unwrap_err(),
        Error::Permissions
    );
    assert_eq!(compatibility(&wrong).unwrap_err(), Error::Permissions);
}

#[test]
fn mixed_catalog_preserves_future_packages_and_validates_withdrawals() {
    let offered = Preview::for_catalog(&future()).unwrap();
    let older = Preview::parse(&COUNTS.replace("studio.activity", "orbit.counts")).unwrap();
    let catalog = Catalog::build("orbit".into(), vec![older, offered.clone()], vec![]).unwrap();
    let bytes = catalog.canonical_json().unwrap();
    let checked = Catalog::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
    assert_eq!(checked.canonical_json().unwrap(), bytes);
    checked.packages[0].verify().unwrap();
    assert_eq!(checked.packages[1].verify(), Err(Error::Incompatible));
    assert_eq!(checked.packages[1].digest, offered.digest);
    let invalid = String::from_utf8(bytes)
        .unwrap()
        .replace("session.progress.render/1", "activity.groups.render/1");
    assert_eq!(Catalog::parse(&invalid).unwrap_err(), Error::Permissions);
    let mut forged = offered.clone();
    forged.digest = checked.packages[0].digest.clone();
    assert!(Catalog::build("orbit".into(), vec![], vec![forged]).is_err());
    let withdrawn = Catalog::build("orbit".into(), vec![], vec![offered.clone()]).unwrap();
    assert_eq!(withdrawn.withdrawn[0].digest, offered.digest);
}

#[test]
fn signed_editions_bind_the_floor_even_if_the_manifest_digest_is_replaced() {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).unwrap();
    let key = SigningKey::from_bytes(&seed);
    let public = hex::encode(key.verifying_key().to_bytes());
    let sign = |bytes: &[u8]| hex::encode(key.sign(bytes).to_bytes());
    let offered = Preview::for_catalog(&future()).unwrap();
    let retired = Preview::for_catalog(&future().replace("0.1.0", "0.0.9")).unwrap();
    let catalog = Catalog::build("orbit".into(), vec![offered], vec![retired]).unwrap();
    let v1 = SignedCatalog::seal(
        catalog.clone(),
        &public,
        &sign(&catalog.signing_bytes().unwrap()),
    )
    .unwrap();
    let edition = CatalogEdition {
        sequence: 1,
        issued_at: 100,
        expires_at: 200,
        next_key: None,
    };
    let signature = sign(&edition.signing_bytes(&catalog, &public).unwrap());
    let v2 = edition.seal(&catalog, &public, &signature, None).unwrap();
    verify_catalog_target(
        std::str::from_utf8(&v2).unwrap(),
        "orbit",
        &public,
        150,
        None,
    )
    .unwrap();
    for bytes in [v1.canonical_json().unwrap(), v2] {
        let text = String::from_utf8(bytes).unwrap();
        let (parsed, _) = verify_signed_catalog(&text, &public).unwrap();
        assert_eq!(
            parsed.canonical_json().unwrap(),
            catalog.canonical_json().unwrap()
        );
        assert_eq!(parsed.packages[0].verify(), Err(Error::Incompatible));

        // A lossy JSON decoder would silently recover the valid signature.
        let duplicate = text.replace(r#""minor":4"#, r#""minor":2,"minor":4"#);
        assert!(verify_signed_catalog(&duplicate, &public).is_err());
        let mut tampered: Value = serde_json::from_str(&text).unwrap();
        let listing = &mut tampered["catalog"]["packages"][0];
        listing["manifest"]["requires"]["minimum"][0]["minor"] = json!(2);
        assert!(Catalog::parse(&tampered["catalog"].to_string()).is_err());
        let current =
            Preview::parse(&tampered["catalog"]["packages"][0]["manifest"].to_string()).unwrap();
        tampered["catalog"]["packages"][0] = json!(current);
        Catalog::parse(&tampered["catalog"].to_string()).unwrap();
        assert!(verify_signed_catalog(&tampered.to_string(), &public).is_err());
    }
}

#[test]
fn percentage_raises_the_inspector_floor_without_granting_new_permissions() {
    let source = include_str!("../examples/tool-outcomes.json");
    let sample = Preview::parse(source).unwrap();
    assert_eq!(
        sample.digest,
        "19ff42fe68f0b2aeae621bc9654d298748e2b53ea0d185ab99577b2ac573732d"
    );
    assert_eq!(rows(source), [(INSPECTOR, 3, 3)]);
    let counts = source.replace("percentage", "counts");
    assert_eq!(rows(&counts), [(INSPECTOR, 2, 3)]);
    assert_ne!(Preview::parse(&counts).unwrap().digest, sample.digest);
    let explicit = minimum(source, json!([{"slot":INSPECTOR,"minor":2}]));
    assert_eq!(rows(&explicit), [(INSPECTOR, 3, 3)]);
    let future = minimum(source, json!([{"slot":INSPECTOR,"minor":4}]));
    assert_eq!(rows(&future), [(INSPECTOR, 4, 3)]);
    assert_eq!(Preview::parse(&future).unwrap_err(), Error::Incompatible);
    let mut mixed: Value = serde_json::from_str(&mixed()).unwrap();
    mixed["contributes"][3] = json!(sample.manifest.contributions()[0]);
    assert_eq!(rows(&mixed.to_string())[0], (INSPECTOR, 3, 3));
    mixed["contributes"].as_array_mut().unwrap().swap(0, 3);
    mixed["requires"]["features"]
        .as_array_mut()
        .unwrap()
        .swap(3, 6);
    mixed["permissions"].as_array_mut().unwrap().swap(0, 3);
    assert_eq!(rows(&mixed.to_string())[0], (INSPECTOR, 3, 3));
}

#[test]
fn percentage_requires_the_exact_outcome_pair() {
    let source = include_str!("../examples/tool-outcomes.json");
    let mut sample: Value = serde_json::from_str(source).unwrap();
    let ok = json!({"id":"a","kinds":["PostToolUse"]});
    let failure = json!({"id":"b","kinds":["PostToolUseFailure"]});
    let other = json!({"id":"other","kinds":["PreToolUse"]});
    for groups in [
        json!([ok]),
        json!([failure]),
        json!([ok, other]),
        json!([failure, other]),
        json!([ok, failure, other]),
        json!([ok,{"id":"b","kinds":["PostToolUseFailure","PreToolUse"]}]),
        json!([{"id":"both","kinds":["PostToolUse","PostToolUseFailure"]}]),
        json!([ok,{"id":"b","kinds":["PostToolUse"]}]),
        json!([ok,{"id":"a","kinds":["PostToolUseFailure"]}]),
    ] {
        sample["contributes"][0]["rules"]["groups"] = groups;
        reject(&sample.to_string());
    }
    sample["contributes"][0]["rules"]["groups"] = json!([failure, ok]);
    Preview::parse(&sample.to_string()).unwrap();
}
