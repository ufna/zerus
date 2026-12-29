//! Public authoring and host APIs must agree on identity even when a host
//! cannot activate a package from a verified catalog.
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use zerus_extension_contract::{
    compatibility, slot_contracts, verify_catalog_target, verify_signed_catalog, Catalog,
    CatalogEdition, Engine, Error, Preview, SignedCatalog, MAX_BYTES,
};

const INSPECTOR: &str = "session.inspector/1";
const METRIC: &str = "overview.metric/1";
const VIEW: &str = "sessions.view/1";
const PLAN: &str = include_str!("../../../client/src/extensions/examples/inspector.json");
const COUNTS: &str = include_str!("../../../client/src/extensions/examples/activity.json");
const GROUPS: &str = include_str!("../../../client/src/extensions/examples/activity-groups.json");
const BACKGROUND: &str = include_str!("../../../client/src/extensions/examples/background.json");
const BOARD: &str = include_str!("../examples/board.json");
const WORKFLOW: &str = include_str!("../examples/workflow.json");
const STUDIO: &str = include_str!("../examples/studio.json");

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
            if item.query == "activity.counts/1" {
                let widget: Value =
                    serde_json::from_str(include_str!("../examples/widget.json")).unwrap();
                contribution["widget"] = widget["contributes"][0]["widget"].clone();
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
    assert_eq!(seen.len(), 13);
}

fn minimum(text: &str, value: Value) -> String {
    let mut manifest: Value = serde_json::from_str(text).unwrap();
    manifest["requires"]["minimum"] = value;
    manifest.to_string()
}

#[test]
fn board_slots_have_independent_versions_and_exact_render_grants() {
    let page = "workspace.page/1";
    let tab = "session.tab/1";
    assert_eq!(rows(BOARD), [(page, 0, 2), (tab, 0, 0)]);
    assert_eq!(rows(WORKFLOW), [(page, 1, 2), (tab, 0, 0)]);
    assert_eq!(rows(STUDIO), [(page, 2, 2), (tab, 0, 0)]);
    assert_eq!(
        rows(&minimum(STUDIO, json!([{"slot":page,"minor":1}]))),
        rows(STUDIO)
    );
    let current = Preview::parse(BOARD).unwrap();
    assert_eq!(current.digest, Preview::for_catalog(BOARD).unwrap().digest);
    for (slot, next, expected) in [
        (page, 3, [(page, 3, 2), (tab, 0, 0)]),
        (tab, 1, [(page, 0, 2), (tab, 1, 0)]),
    ] {
        let newer = minimum(BOARD, json!([{"slot":slot,"minor":next}]));
        assert_eq!(rows(&newer), expected);
        assert_eq!(Preview::parse(&newer).unwrap_err(), Error::Incompatible);
    }

    let board: Value = serde_json::from_str(BOARD).unwrap();
    for grants in [
        json!(["board.tasks.render/1"]),
        json!(["board.assigned.render/1", "board.tasks.render/1"]),
        json!([
            "board.tasks.render/1",
            "board.assigned.render/1",
            "tasks.read/1"
        ]),
        json!([
            "board.tasks.render/1",
            "board.assigned.render/1",
            "board.tasks.write/1"
        ]),
    ] {
        let mut changed = board.clone();
        changed["permissions"] = grants;
        assert_eq!(
            Preview::for_catalog(&changed.to_string()).unwrap_err(),
            Error::Permissions
        );
    }
    for (field, value) in [
        ("slot", json!(page)),
        ("scope", json!("all")),
        ("machine", json!("chosen-by-package")),
        ("conversation", json!("chosen-by-package")),
        ("command", json!("send")),
        (
            "rules",
            json!({"display":"counts","groups":[{"id":"requests","kinds":["UserPromptSubmit"]}]}),
        ),
    ] {
        let mut changed = board.clone();
        changed["contributes"][1][field] = value;
        assert!(
            Preview::for_catalog(&changed.to_string()).is_err(),
            "{field}"
        );
    }
}

#[test]
fn workflow_is_bounded_and_can_only_return_to_a_visited_stage() {
    let mut value: Value = serde_json::from_str(WORKFLOW).unwrap();
    let original = Preview::parse(WORKFLOW).unwrap();
    let mut stages = Vec::new();
    for i in 0..12 {
        let id = format!("stage-{i}");
        stages.push(json!({"id":id, "onReturn":id}));
    }
    value["contributes"][0]["workflow"]["stages"] = json!(stages);
    for rounds in [1, 8] {
        value["contributes"][0]["workflow"]["maxRounds"] = json!(rounds);
        let parsed = Preview::parse(&value.to_string()).unwrap();
        let policy = parsed.manifest.contributions()[0]
            .workflow
            .as_ref()
            .unwrap();
        assert_eq!(policy.stages.len(), 12);
        assert_eq!(policy.max_rounds, rounds);
        assert_ne!(parsed.digest, original.digest);
    }
    stages.push(json!({"id":"final","onReturn":"stage-0"}));
    for (key, bad, error) in [
        ("/api", json!("board.workflow/2"), Error::Incompatible),
        ("/maxRounds", json!(0), Error::Invalid),
        ("/maxRounds", json!(9), Error::Limit),
        ("/stages", json!([]), Error::Invalid),
        ("/stages", json!(stages), Error::Limit),
        (
            "/stages/0",
            json!(["implement", "implement"]),
            Error::Invalid,
        ),
        ("/stages/0/onReturn", json!("verify"), Error::Invalid),
        ("/stages/1/onReturn", json!("missing"), Error::Invalid),
        ("/stages/1/id", json!("implement"), Error::Invalid),
        ("/stages/1/id", json!("1-work"), Error::Invalid),
        ("/stages/1/id", json!("review-"), Error::Invalid),
        ("/stages/1/id", json!("x".repeat(41)), Error::Invalid),
    ] {
        let mut invalid: Value = serde_json::from_str(WORKFLOW).unwrap();
        *invalid["contributes"][0]["workflow"]
            .pointer_mut(key)
            .unwrap() = bad;
        // Even an inert package with a future floor must pass semantic checks.
        let text = minimum(
            &invalid.to_string(),
            json!([{"slot":"workspace.page/1","minor":5}]),
        );
        assert_eq!(Preview::for_catalog(&text).unwrap_err(), error, "{key}");
    }
}

#[test]
fn workflow_cannot_change_grants_or_ride_another_query() {
    let mut manifest: Value = serde_json::from_str(WORKFLOW).unwrap();
    let workflow = manifest["contributes"][0]["workflow"].clone();
    manifest["permissions"][0] = json!("board.workflow/1");
    assert_eq!(
        Preview::parse(&manifest.to_string()).unwrap_err(),
        Error::Permissions
    );
    for (text, index) in [(BOARD, 1), (GROUPS, 0), (BACKGROUND, 0)] {
        let mut other: Value = serde_json::from_str(text).unwrap();
        other["contributes"][index]["workflow"] = workflow.clone();
        assert_eq!(
            Preview::parse(&other.to_string()).unwrap_err(),
            Error::Invalid
        );
    }
    for (key, extra) in [
        ("workflow", r#""workflow":null"#),
        ("api", r#""api":"board.workflow/1""#),
        ("api", r#""command":"accept""#),
        ("onReturn", r#""onReturn":"verify""#),
        ("onReturn", r#""other":1"#),
    ] {
        let text = WORKFLOW.replacen(&format!(r#""{key}":"#), &format!(r#"{extra},"{key}":"#), 1);
        assert_eq!(Preview::parse(&text).unwrap_err(), Error::Invalid);
    }
    let mut no_policy: Value = serde_json::from_str(BOARD).unwrap();
    no_policy["contributes"][0]["workflow"] = Value::Null;
    assert_eq!(
        Preview::parse(&no_policy.to_string()).unwrap_err(),
        Error::Invalid
    );
}

#[test]
fn engines_require_a_workspace_workflow_and_strict_views() {
    let starter: Value = serde_json::from_str(STUDIO).unwrap();
    let engine = &starter["contributes"][0]["engine"];
    for (text, index) in [(BOARD, 0), (WORKFLOW, 1), (GROUPS, 0)] {
        let mut other: Value = serde_json::from_str(text).unwrap();
        other["contributes"][index]["engine"] = engine.clone();
        assert_eq!(
            Preview::parse(&other.to_string()).unwrap_err(),
            Error::Invalid
        );
    }
    for (key, bad, error) in [
        ("", Value::Null, Error::Invalid),
        ("/api", json!("team.engine/2"), Error::Incompatible),
        ("/roles", json!([]), Error::Invalid),
        (
            "/roles",
            json!(["developer", "reviewer", "reviewer"]),
            Error::Invalid,
        ),
        ("/roles", json!(["reviewer", "developer"]), Error::Invalid),
        ("/roles/1", json!("developer"), Error::Invalid),
        ("/roles/0", json!("owner"), Error::Invalid),
        ("/strategy", json!("execute"), Error::Invalid),
        ("/views", json!([]), Error::Invalid),
        (
            "/views/0",
            json!(["plan", "Plan", "designer"]),
            Error::Invalid,
        ),
        ("/views/0/id", json!("work"), Error::Invalid),
        ("/views/0/id", json!("plan-"), Error::Invalid),
        ("/views/0/kind", json!("inbox"), Error::Invalid),
        ("/views/0/kind", json!("web"), Error::Invalid),
        ("/views/0/title", json!("A\u{202e}B"), Error::Invalid),
        ("/views/0/title", json!("A\u{3164}B"), Error::Invalid),
        ("/views/0/title", json!("A\nB"), Error::Invalid),
        ("/views/0/title", json!(" A"), Error::Invalid),
        ("/views/0/title", json!("A-"), Error::Invalid),
        (
            "/views/0/title",
            json!("https://example.invalid"),
            Error::Invalid,
        ),
        ("/views/0/title", json!("Я".repeat(21)), Error::Invalid),
    ] {
        let mut invalid = starter.clone();
        *invalid["contributes"][0]["engine"]
            .pointer_mut(key)
            .unwrap() = bad;
        // A future floor cannot excuse malformed engine declarations.
        invalid["requires"]["minimum"] = json!([{"slot":"workspace.page/1","minor":3}]);
        assert_eq!(
            Preview::for_catalog(&invalid.to_string()).unwrap_err(),
            error,
            "{key}"
        );
    }
    for (key, extra) in [
        ("engine", r#""engine":null"#),
        ("roles", r#""roles":["developer","reviewer"]"#),
        ("kind", r#""kind":"designer""#),
        ("title", r#""command":"accept""#),
    ] {
        let text = STUDIO.replacen(&format!(r#""{key}":"#), &format!(r#"{extra},"{key}":"#), 1);
        assert_eq!(Preview::parse(&text).unwrap_err(), Error::Invalid);
    }
}

#[test]
fn composable_priorities_are_distinct_bounded_and_digest_bound() {
    let mut studio: Value = serde_json::from_str(STUDIO).unwrap();
    let mut digests = BTreeSet::new();
    for strategy in Engine::strategies() {
        assert!(Engine::valid_strategy(&strategy));
        studio["contributes"][0]["engine"]["strategy"] = json!(strategy);
        let preview = Preview::parse(&studio.to_string()).unwrap();
        assert!(digests.insert(preview.digest));
    }
    // Two fixed policies plus every ordered choice of 1, 2 or 3 distinct keys.
    assert_eq!(digests.len(), 2 + 4 + 4 * 3 + 4 * 3 * 2);
    for invalid in [
        "priority:",
        "priority:review,",
        "priority:review,chain,review",
        "priority:review,chain,rework,unblocks",
        "priority:review, rework",
        "priority:FIFO",
        "priority:chain\n",
        "priority:rework,fifo",
        "priority:rework,remote",
        "chain,review",
    ] {
        assert!(!Engine::valid_strategy(invalid));
        studio["contributes"][0]["engine"]["strategy"] = json!(invalid);
        assert_eq!(
            Preview::for_catalog(&studio.to_string()).unwrap_err(),
            Error::Invalid,
            "{invalid}"
        );
    }
}

#[test]
fn longest_engine_and_workflow_fit_a_single_policy_reservation() {
    let mut studio: Value = serde_json::from_str(STUDIO).unwrap();
    let task = &mut studio["contributes"][0];
    let stages: Vec<_> = (0..12)
        .map(|i| {
            let id = format!("s{i:039}");
            json!({"id":id,"onReturn":id})
        })
        .collect();
    task["workflow"]["stages"] = json!(stages);
    let mut roles = vec!["developer"; 11];
    roles.push("reviewer");
    task["engine"]["roles"] = json!(roles);
    task["engine"]["strategy"] = json!("priority:unblocks,review,rework");
    for (i, view) in task["engine"]["views"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        view["id"] = json!(format!("v{i:039}"));
        view["title"] = json!("Я".repeat(20));
    }
    let parsed = Preview::parse(&studio.to_string()).unwrap();
    let board = Preview::parse(BOARD).unwrap();
    assert!(
        parsed.manifest.canonical_json().unwrap().len()
            <= board.manifest.canonical_json().unwrap().len() + 2048
    );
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
