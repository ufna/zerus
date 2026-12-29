//! Exercise the installed entry point with the tutorial, without a profile.
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

// Documentation is a test fixture. It is not shipped with a peer's CLI sources.
fn document(name: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("docs")
            .join(name),
    )
    .unwrap()
    .replace("\r\n", "\n")
}

fn run(root: &Path, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_hgs"))
        .current_dir(root)
        .env("HOME", root)
        .env("HGS_CONFIG_DIR", root.join("config"))
        .env("HGS_STATE_DIR", root.join("state"))
        .arg("extension")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{args:?} {output:?}");
    let bytes = if matches!(code, 1 | 2) {
        assert!(output.stdout.is_empty(), "{args:?}");
        &output.stderr
    } else {
        &output.stdout
    };
    serde_json::from_slice(bytes).unwrap()
}

#[test]
fn old_planner_digests_are_readable_but_new_proposals_must_omit_the_planner() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let legacy = include_str!("../crates/extension-contract/examples/studio.json");
    fs::write(dir.join("legacy.json"), legacy).unwrap();
    let digest = "3e3b8dba452bb1ba6aaef5b21003c67e022e2548341796627a24061c23466058";
    assert_eq!(
        run(dir, &["validate", "legacy.json"], 0)["preview"]["digest"],
        digest
    );
    assert_eq!(
        run(dir, &["create", "ember.studio", "studio"], 2)["error"],
        "usage"
    );
    assert_eq!(
        run(dir, &["submit", "legacy.json"], 1)["path"],
        "$.contributes[0].engine"
    );
    let draft = run(dir, &["schema", "--draft"], 0);
    assert!(!draft.to_string().contains("engine"));
    assert_eq!(
        run(dir, &["schema"], 0)["definitions"]["engine"]["deprecated"],
        true
    );
    let mut replacement: Value = serde_json::from_str(legacy).unwrap();
    replacement["contributes"][0]
        .as_object_mut()
        .unwrap()
        .remove("engine");
    replacement["version"] = json!("1.1.0");
    fs::write(dir.join("replacement.json"), replacement.to_string()).unwrap();
    let proposal = run(
        dir,
        &["submit", "replacement.json", "--previous", "legacy.json"],
        0,
    );
    assert_eq!(proposal["previous"]["digest"], digest);
    assert_eq!(proposal["manifest"], replacement);
}

#[test]
fn sdk_discovers_creates_previews_and_prepares_an_offline_catalog_update() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let api = run(dir, &["describe"], 0);
    let sdk = &api["sdk"];
    assert_eq!(sdk["apiVersion"], 1);
    assert_eq!(sdk["offline"], true);
    assert_eq!(sdk["writesFiles"], false);
    assert_eq!(sdk["defaultStarter"], "overview");
    assert_eq!(api["submission"]["repository"], "ufna/zerus-extensions");
    assert_eq!(api["submission"]["prepare"][2], "tools/submit.py");
    let id = "ember.team.watch";
    for starter in sdk["starters"].as_array().unwrap() {
        let starter = starter.as_str().unwrap();
        assert_eq!(
            run(dir, &["create", id, starter], 0),
            run(dir, &["init", id, starter], 0)
        );
    }
    let first = run(dir, &["create", id], 0);
    assert_eq!(first, run(dir, &["init", id, "overview"], 0));
    fs::write(dir.join("first"), first.to_string()).unwrap();
    let preview = run(dir, &["dev", "first"], 0);
    assert_eq!(preview, run(dir, &["preview", "first"], 0));
    assert_eq!(preview["synthetic"], true);
    let review = run(dir, &["validate", "first"], 0);
    assert_eq!(review, run(dir, &["review", "first"], 0));
    let first_proposal = run(dir, &["submit", "first"], 0);
    assert_eq!(
        first_proposal,
        json!({
            "apiVersion":1,"kind":"zerus-extension-proposal","namespace":"ember",
            "manifestPath":"catalog/ember/manifests/team.watch-1.0.0.json",
            "manifest":first,"review":review,"previous":null
        })
    );
    assert_eq!(first_proposal["kind"], sdk["proposal"]["kind"]);
    let mut next = run(dir, &["create", id, "background"], 0);
    next["version"] = json!("1.1.0");
    fs::write(dir.join("next"), next.to_string()).unwrap();
    let proposal = run(dir, &["submit", "next", "--previous", "first"], 0);
    assert_eq!(
        proposal["review"],
        run(dir, &["review", "first", "next"], 0)
    );
    assert_eq!(
        proposal["previous"],
        json!({"version":"1.0.0","digest":preview["digest"]})
    );
    assert_eq!(proposal["manifest"], next);
    assert_eq!(
        proposal["manifestPath"],
        "catalog/ember/manifests/team.watch-1.1.0.json"
    );
    assert_eq!(
        proposal["review"]["update"]["permissionsAdded"],
        json!(["sessions.view.render/1"])
    );
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
}

#[test]
fn team_phase_starter_supports_review_and_rejects_a_broader_grant() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut pkg = run(dir, &["create", "ember.phase-progress", "teams"], 0);
    let sample = include_str!("../crates/extension-contract/examples/phase-progress.json");
    assert_eq!(pkg, serde_json::from_str::<Value>(sample).unwrap());
    fs::write(dir.join("phase.json"), sample).unwrap();
    let preview = run(dir, &["dev", "phase.json"], 0);
    assert_eq!(preview["synthetic"], true);
    assert_eq!(
        preview["requirements"],
        json!([{"slot":"teams.phase/1","required":0,"supported":0}])
    );
    assert_eq!(
        preview["contributions"][0]["example"],
        json!({"accepted":3,"remaining":2,"cancelled":1})
    );
    let proposal = run(dir, &["submit", "phase.json"], 0);
    assert_eq!(proposal["manifest"], pkg);
    assert_eq!(proposal["review"]["preview"]["digest"], preview["digest"]);
    pkg["permissions"] = json!(["teams.progress.render/1", "teams.tasks.read/1"]);
    fs::write(dir.join("phase.json"), pkg.to_string()).unwrap();
    assert_eq!(
        run(dir, &["validate", "phase.json"], 1)["error"],
        "permissions"
    );
}

#[test]
fn board_starter_previews_local_and_linked_tasks_and_submits_only_render_grants() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let api = run(dir, &["describe"], 0);
    let sdk = &api["sdk"];
    assert!(sdk["starters"]
        .as_array()
        .unwrap()
        .contains(&json!("board")));
    assert_eq!(
        sdk["board"]["describe"],
        json!(["hgs", "extension", "board", "--describe"])
    );
    assert_eq!(
        sdk["board"]["args"],
        json!(["hgs", "extension", "board", "FILE"])
    );
    assert_eq!(sdk["board"]["stdin"], "-");
    assert_eq!(sdk["board"]["writes"], true);
    assert_eq!(sdk["board"]["offline"], false);
    let sample = include_str!("../crates/extension-contract/examples/board.json");
    let package = run(dir, &["create", "ember.board", "board"], 0);
    assert_eq!(package, serde_json::from_str::<Value>(sample).unwrap());
    fs::write(dir.join("board"), sample).unwrap();
    assert_eq!(run(dir, &["draft", "board"], 0), api["examples"]["board"]);
    let preview = run(dir, &["dev", "board"], 0);
    assert_eq!(preview["synthetic"], true);
    assert_eq!(preview["contributions"][0]["example"], json!({"tasks":4}));
    assert_eq!(
        preview["contributions"][1]["example"],
        json!({"matching":2})
    );
    let review = run(dir, &["validate", "board"], 0);
    assert_eq!(review["preview"], preview);
    assert_eq!(
        review["handoff"]["grants"],
        json!([
            {"id":"tasks","query":"board.tasks/1","permission":"board.tasks.render/1"},
            {"id":"assigned","query":"board.assigned/1","permission":"board.assigned.render/1"}
        ])
    );
    let submission = run(dir, &["submit", "board"], 0);
    assert_eq!(submission["manifest"], package);
    assert_eq!(submission["review"], review);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn sdk_rejects_invalid_submissions_and_emits_only_a_review_for_newer_apis() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut package = run(dir, &["create", "ember.watch"], 0);
    fs::write(dir.join("old"), package.to_string()).unwrap();
    let submit = &["submit", "new", "--previous", "old"];
    fs::write(dir.join("new"), package.to_string()).unwrap();
    let error = run(dir, submit, 1);
    assert_eq!(error["path"], "$.version");
    assert_eq!(error["input"], "new");
    package["version"] = json!("2.0.0");
    package["id"] = json!("other.watch");
    fs::write(dir.join("new"), package.to_string()).unwrap();
    assert_eq!(run(dir, submit, 1)["path"], "$.id");
    package["id"] = json!("ember.watch");
    package["requires"]["minimum"] = json!([{"slot":"overview.metric/1","minor":65535}]);
    fs::write(dir.join("new"), package.to_string()).unwrap();
    assert_eq!(run(dir, &["dev", "new"], 3)["compatible"], false);
    assert_eq!(
        run(dir, &["submit", "new"], 3),
        run(dir, &["validate", "new"], 3)
    );
    let report = run(dir, submit, 3);
    assert_eq!(report, run(dir, &["review", "old", "new"], 3));
    assert!(report.get("kind").is_none() && report.get("manifest").is_none());
    fs::write(dir.join("old"), "private-unreviewed-value").unwrap();
    let error = run(dir, submit, 1);
    assert_eq!(error["input"], "old");
    assert!(!error.to_string().contains("private-unreviewed-value"));
    assert_eq!(run(dir, &["create", "ember../watch"], 1)["path"], "$.id");
    for args in [
        &["create", "ember.watch", "unknown"][..],
        &["submit", "-", "--previous", "-"],
        &["submit", "old", "--previous"],
        &["submit", "old", "--publish", "new"],
        &["submit", "https://example.org/package"],
        &["validate", "old", "new"],
        &["dev"],
    ] {
        let error = run(dir, args, 2);
        assert_eq!(error["error"], "usage");
        assert!(error["hint"].as_str().unwrap().contains("submit FILE"));
    }
}

#[test]
fn tutorial_round_trip_uses_the_installed_command() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let first = run(dir, &["init", "ember.shift-watch", "overview"], 0);
    let guide = document("extension-author.md");
    let next = guide
        .split_once("```json\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0;
    fs::write(dir.join("first.json"), first.to_string()).unwrap();
    fs::write(dir.join("next.json"), next).unwrap();
    let preview = run(dir, &["preview", "first.json"], 0);
    assert_eq!(preview["synthetic"], true);
    assert_eq!(preview["contributions"].as_array().unwrap().len(), 2);
    let diff = run(dir, &["diff", "first.json", "next.json"], 0);
    assert_eq!(diff["old"]["digest"], preview["digest"]);
    assert_eq!(diff["permissionsAdded"], json!(["sessions.view.render/1"]));
    assert_eq!(diff["permissionsRemoved"], json!([]));
    let digest = diff["new"]["digest"].as_str().unwrap();
    run(dir, &["check", "--expect-sha256", digest, "next.json"], 0);
    let catalog = run(dir, &["catalog", "build", "ember", "next.json"], 0);
    fs::write(dir.join("listing.json"), catalog.to_string()).unwrap();
    let verified = run(dir, &["catalog", "check", "listing.json"], 0);
    assert_eq!(verified["packages"][0]["digest"], digest);
    let retired = run(
        dir,
        &[
            "catalog",
            "build",
            "ember",
            "--withdraw",
            "first.json",
            "--withdraw",
            "next.json",
        ],
        0,
    );
    assert_eq!(retired["packages"], json!([]));
    assert_eq!(retired["withdrawn"][0]["digest"], preview["digest"]);
    assert_eq!(retired["withdrawn"][1]["digest"], digest);
    assert!(!dir.join("state").exists() && !dir.join("config").exists());
}

#[test]
fn offline_tools_expose_editor_schema_and_propagate_diagnostics() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let schema = run(dir, &["schema"], 0);
    assert_eq!(schema["additionalProperties"], false);
    let queries = &schema["properties"]["contributes"]["items"]["oneOf"];
    let contracts = run(dir, &["check", "--contracts"], 0);
    for contract in contracts.as_array().unwrap() {
        for entry in contract["queries"].as_array().unwrap() {
            assert!(queries.as_array().unwrap().iter().any(|option| {
                let properties = &option["properties"];
                properties["slot"]["const"] == contract["slot"]
                    && properties["query"]["const"] == entry["query"]
            }));
        }
    }
    run(dir, &["schema", "unexpected"], 2);
    run(dir, &["catalog", "check", "missing.json"], 1);
    let mut pkg = run(dir, &["init", "ember.jobs", "background"], 0);
    pkg["requires"]["minimum"] = json!([{"slot":"sessions.view/1","minor":65535}]);
    fs::write(dir.join("file.json"), pkg.to_string()).unwrap();
    assert_eq!(run(dir, &["preview", "file.json"], 3)["compatible"], false);
    run(dir, &["check", "--compatibility", "file.json"], 3);
    pkg["permissions"] = json!([]);
    fs::write(dir.join("file.json"), pkg.to_string()).unwrap();
    assert_eq!(
        run(dir, &["preview", "file.json"], 1)["path"],
        "$.permissions"
    );
}

#[test]
fn an_agent_can_build_from_the_embedded_guide_without_an_account() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let text = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_hgs"))
            .current_dir(dir)
            .env("HOME", dir)
            .env("HGS_CONFIG_DIR", dir.join("config"))
            .env("HGS_STATE_DIR", dir.join("state"))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
    };
    assert!(text(&["extension", "--help"]).contains("hgs guide extension"));
    let build = text(&["extension", "catalog", "build", "--help"]);
    assert_eq!(build, text(&["extension", "catalog", "build", "-h"]));
    assert!(build.contains("catalog build NAMESPACE"));
    assert!(build.contains("--withdraw old.json --withdraw new.json"));
    assert_eq!(
        run(dir, &["catalog", "build", "ember", "--withdraw"], 2)["error"],
        "usage"
    );
    let guide = text(&["guide", "extension"]);
    assert!(guide.contains("all computers"));
    assert!(guide.contains("sdk.starters"));
    assert!(guide.contains("review.update.permissionsAdded"));
    assert!(guide.contains("review.handoff.grants"));
    assert!(!guide.contains("sdk.board.engine"));
    for topic in ["board", "run", "service", "resident"] {
        assert!(guide.contains(&format!("hgs extension {topic} --describe")));
        let spec = run(dir, &[topic, "--describe"], 0);
        assert_eq!(spec["apiVersion"], 1);
        if topic != "board" {
            assert!(spec["supported"].is_boolean());
        }
    }
    assert!(text(&["guide", "extension-submit"]).contains("tools/withdraw.py"));
    let draft = guide
        .lines()
        .map(str::trim)
        .find(|s| s.starts_with('{'))
        .unwrap();
    fs::write(dir.join("draft.json"), draft).unwrap();
    let first = run(dir, &["compose", "draft.json"], 0);
    fs::write(dir.join("first.json"), first.to_string()).unwrap();
    let mut next = run(dir, &["draft", "first.json"], 0);
    assert_eq!(next, serde_json::from_str::<Value>(draft).unwrap());
    next["version"] = json!("1.1.0");
    next["contributes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"jobs","query":"sessions.background/1"}));
    fs::write(dir.join("next.draft.json"), next.to_string()).unwrap();
    let manifest = run(dir, &["compose", "next.draft.json"], 0);
    fs::write(dir.join("next.json"), manifest.to_string()).unwrap();
    let review = run(dir, &["review", "first.json", "next.json"], 0);
    assert_eq!(review["apiVersion"], 1);
    assert_eq!(
        review["update"],
        run(dir, &["diff", "first.json", "next.json"], 0)
    );
    assert_eq!(
        review["update"]["permissionsAdded"],
        json!(["sessions.view.render/1"])
    );
    assert_eq!(
        review["handoff"]["grants"][1],
        json!({"query":"sessions.background/1","id":"jobs","permission":"sessions.view.render/1"})
    );
    assert_eq!(review["handoff"]["requiresHumanReview"], false);
    assert_eq!(review["handoff"]["requiresAuthorization"], true);
    let namespace = review["handoff"]["namespace"].as_str().unwrap();
    let catalog = run(dir, &["catalog", "build", namespace, "next.json"], 0);
    fs::write(dir.join("catalog.json"), catalog.to_string()).unwrap();
    assert_eq!(
        run(dir, &["catalog", "check", "catalog.json"], 0)["packages"][0]["digest"],
        review["preview"]["digest"]
    );
    let template = text(&["extension", "template"]);
    for guide in [
        "PUBLISHERS.md",
        "LISTINGS.md",
        "README.md#review-a-submission",
    ] {
        assert!(template.contains(&format!(
            "https://github.com/ufna/zerus-extensions/blob/main/catalog/{guide}"
        )));
    }
    assert!(text(&["guide", "extension-index"]).contains("ufna/zerus main"));
    assert_eq!(
        template.trim_end(),
        document("PULL_REQUEST_TEMPLATE/extension.md").trim_end()
    );
    assert!(!dir.join("state").exists() && !dir.join("config").exists());
}

#[test]
fn discovery_agrees_with_the_host_and_examples_round_trip() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let api = run(dir, &["describe"], 0);
    assert_eq!(api["apiVersion"], 1);
    assert_eq!(api["submission"]["apiVersion"], 1);
    assert_eq!(
        api["submission"]["guide"],
        json!(["hgs", "guide", "extension-submit"])
    );
    assert_eq!(api["submission"]["independentReview"], true);
    assert_eq!(api["submission"]["repository"], "ufna/zerus-extensions");
    assert_eq!(
        api["submission"]["withdraw"],
        json!([
            "python3",
            "-B",
            "tools/withdraw.py",
            "PACKAGE_ID",
            "--digest",
            "CURRENT_DIGEST"
        ])
    );
    assert_eq!(api["index"]["repository"], "ufna/zerus");
    let schema = run(dir, &["schema", "--draft"], 0);
    assert_eq!(
        schema["definitions"]["workflow"]["properties"]["api"]["const"],
        "board.workflow/1"
    );
    assert_eq!(schema["required"], json!(["id", "version", "contributes"]));
    assert_eq!(
        schema["properties"]["minimum"]["maxItems"],
        api["limits"]["contributions"]
    );
    let variants = schema["properties"]["contributes"]["items"]["oneOf"]
        .as_array()
        .unwrap();
    let contracts = run(dir, &["check", "--contracts"], 0);
    let mut count = 0;
    for slot in contracts.as_array().unwrap() {
        for entry in slot["queries"].as_array().unwrap() {
            let rule = &api["queries"][count];
            assert_eq!(rule["query"], entry["query"]);
            assert_eq!(rule["permission"], entry["permission"]);
            assert_eq!(rule["since"], entry["since"]);
            assert_eq!(rule["slot"], slot["slot"]);
            assert_eq!(rule["supported"], slot["minor"]);
            let data_use = rule["dataUse"].as_str().unwrap();
            assert!(!data_use.is_empty());
            match slot["slot"].as_str().unwrap() {
                "overview.metric/1" => {
                    assert_eq!(rule["coverage"], "allComputers");
                    assert!(data_use.contains("all computers"));
                    if rule["query"] == "overview.offline/1" {
                        assert!(data_use.contains("status feed"));
                    }
                }
                "sessions.view/1" => assert_eq!(rule["coverage"], "filteredSessions"),
                "session.inspector/1" | "session.widget/1" => {
                    assert_eq!(rule["coverage"], "selectedSession")
                }
                "teams.phase/1" => assert_eq!(rule["coverage"], "selectedTeamPhase"),
                "workspace.page/1" => assert_eq!(rule["coverage"], "localProviderBoard"),
                "session.tab/1" => {
                    assert_eq!(rule["coverage"], "linkedConversation");
                    assert!(data_use.contains("machine and conversation"));
                }
                other => panic!("missing scope check for {other}"),
            }
            let option = &variants[count];
            let widget = entry["query"] == "activity.counts/1";
            assert_eq!(
                rule["widget"],
                if widget { "required" } else { "forbidden" }
            );
            assert_eq!(option["properties"].get("widget").is_some(), widget);
            assert_eq!(
                option["required"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("widget")),
                widget
            );
            assert_eq!(
                option["properties"].get("workflow").is_some(),
                entry["query"] == "board.tasks/1"
            );
            assert_eq!(option["properties"]["query"]["const"], entry["query"]);
            assert!(option["properties"].get("scope").is_none());
            assert!(option["properties"].get("slot").is_none());
            count += 1;
        }
    }
    assert_eq!(count, variants.len());
    assert_eq!(count, api["queries"].as_array().unwrap().len());
    for name in ["first", "update", "board", "workflow", "widget"] {
        let example = &api["examples"][name];
        fs::write(dir.join("draft.json"), example.to_string()).unwrap();
        let package = run(dir, &["compose", "draft.json"], 0);
        fs::write(dir.join(name), package.to_string()).unwrap();
        assert_eq!(run(dir, &["draft", name], 0), *example);
        let review = run(dir, &["review", name], 0);
        assert!(review["update"].is_null());
        assert_eq!(review["preview"], run(dir, &["preview", name], 0));
        assert_eq!(
            review["handoff"]["verification"],
            json!([
                "hgs",
                "extension",
                "check",
                "--expect-sha256",
                review["preview"]["digest"],
                "-"
            ])
        );
    }
    let report = run(dir, &["review", "first", "update"], 0);
    assert_eq!(
        report["preview"]["requirements"][1]["required"],
        api["activity"]["percentage"]["since"]
    );
    assert_eq!(
        report["preview"]["contributions"][1]["example"]["failurePercent"],
        33.3
    );
    assert_eq!(
        report["update"]["new"]["digest"],
        report["preview"]["digest"]
    );
}

#[test]
fn widget_draft_drives_offline_preview_review_and_submission() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let api = run(dir, &["describe"], 0);
    let mut draft = api["examples"]["widget"].clone();
    let save = |name: &str, data: &Value| fs::write(dir.join(name), data.to_string()).unwrap();
    save("draft", &draft);
    let first = run(dir, &["compose", "draft"], 0);
    assert_eq!(
        first,
        serde_json::from_str::<Value>(include_str!(
            "../crates/extension-contract/examples/widget.json"
        ))
        .unwrap()
    );
    save("first", &first);
    let dev = run(dir, &["dev", "first"], 0);
    assert_eq!(dev["synthetic"], true);
    assert_eq!(dev["permissions"], json!(["activity.counts.render/1"]));
    let widget = &dev["contributions"][0];
    assert_eq!(widget["widget"], draft["contributes"][0]["widget"]);
    let views = &widget["example"]["views"];
    assert_eq!(
        views[0]["rows"][0],
        json!({"label":"Failure rate","count":1,"of":3,"percent":33.3})
    );
    assert_eq!(views[1]["rows"][0], json!({"label":"Messages","count":2}));
    draft["version"] = json!("1.1.0");
    draft["contributes"][0]["widget"]["views"][0]["rows"][0] =
        json!({"label":"Failed stops","count":["StopFailure"],"of":["Stop","StopFailure"]});
    save("draft", &draft);
    let next = run(dir, &["compose", "draft"], 0);
    save("next", &next);
    let proposal = run(dir, &["submit", "next", "--previous", "first"], 0);
    assert_eq!(proposal["manifest"], next);
    let review = run(dir, &["review", "first", "next"], 0);
    assert_eq!(proposal["review"], review);
    assert_eq!(
        review["handoff"]["grants"][0]["permission"],
        "activity.counts.render/1"
    );
    assert_eq!(review["update"]["permissionsAdded"], json!([]));
    assert_eq!(
        review["update"]["widgetChanged"]["new"],
        draft["contributes"][0]["widget"]
    );
    assert_eq!(
        review["preview"]["contributions"][0]["example"]["views"][0]["rows"][0],
        json!({"label":"Failed stops","count":0,"of":0,"percent":null})
    );
    for bad in [Value::Null, json!(["Stop"]), json!(["private-input"])] {
        draft["contributes"][0]["widget"]["views"][0]["rows"][0]["of"] = bad;
        save("draft", &draft);
        let error = run(dir, &["compose", "draft"], 1);
        assert_eq!(error["path"], "$.contributes[0].widget");
        assert!(!error.to_string().contains("private-input"));
    }
}

#[test]
fn author_diagnostics_do_not_approve_downgrades_or_invalid_input() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut draft = run(dir, &["describe"], 0)["examples"]["first"].clone();
    let save = |name: &str, data: &Value| fs::write(dir.join(name), data.to_string()).unwrap();
    save("first", &draft);
    let first = run(dir, &["compose", "first"], 0);
    save("one", &first);
    draft["version"] = json!("1.1.0");
    draft["minimum"] = json!([{"slot":"overview.metric/1","minor":65535}]);
    save("second", &draft);
    let future = run(dir, &["compose", "second"], 3);
    save("two", &future);
    assert_eq!(run(dir, &["draft", "two"], 3), draft);
    let review = run(dir, &["review", "one", "two"], 3);
    assert_eq!(review["preview"]["compatible"], false);
    assert_eq!(review["update"]["new"]["compatible"], false);
    assert_eq!(run(dir, &["review", "two", "one"], 1)["path"], "$.version");
    draft["contributes"][0]["query"] = json!("private-unknown-query");
    save("second", &draft);
    let error = run(dir, &["compose", "second"], 1);
    assert_eq!(error["path"], "$.contributes[0].query");
    assert!(error["allowedQueries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|q| q == "sessions.background/1"));
    assert!(!error.to_string().contains("private-unknown-query"));
    assert_eq!(run(dir, &["review", "one", "second"], 1)["input"], "new");
    fs::write(dir.join("huge"), vec![b' '; 65537]).unwrap();
    assert_eq!(run(dir, &["compose", "huge"], 1)["error"], "limit");
    for args in [
        &["compose", "one", "extra"][..],
        &["describe", "extra"],
        &["template", "extra"],
        &["review", "-", "-"],
        &["schema", "--draft", "extra"],
    ] {
        assert_eq!(run(dir, args, 2)["error"], "usage");
    }
}

#[test]
fn guide_and_pipes_ignore_a_broken_profile() {
    use std::io::Write;
    use std::process::Stdio;

    let temp = tempfile::tempdir().unwrap();
    // Reading the profile as a file would fail on a directory on all supported hosts.
    fs::create_dir(temp.path().join("config")).unwrap();
    let pipe = |args: &[&str], input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_hgs"))
            .current_dir(temp.path())
            .env("HOME", temp.path())
            .env("HGS_CONFIG_DIR", temp.path())
            .env("HGS_STATE_DIR", temp.path().join("state"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        assert!(out.stderr.is_empty());
        out.stdout
    };
    let guide = pipe(&["guide", "extension"], b"");
    assert_eq!(pipe(&["extension", "compose", "--help"], b""), guide);
    let sample=br#"{"id":"ember.jobs","version":"1.0.0","contributes":[{"id":"jobs","query":"sessions.background/1"}]}"#;
    let manifest = pipe(&["extension", "compose", "-"], sample);
    let report: Value =
        serde_json::from_slice(&pipe(&["extension", "review", "-"], &manifest)).unwrap();
    let digest = report["preview"]["digest"].as_str().unwrap();
    pipe(
        &["extension", "check", "--expect-sha256", digest, "-"],
        &manifest,
    );
    let draft = pipe(&["extension", "draft", "-"], &manifest);
    assert_eq!(pipe(&["extension", "compose", "-"], &draft), manifest);
    let submit = |input: &[u8]| pipe(&["extension", "submit", "-"], input);
    let output = submit(&manifest);
    let compact = serde_json::from_slice::<Value>(&manifest)
        .unwrap()
        .to_string();
    assert_eq!(output, submit(compact.as_bytes()));
    let manifest = zerus_extension_contract::Preview::parse(&compact).unwrap();
    let canonical = String::from_utf8(manifest.manifest.canonical_json().unwrap()).unwrap();
    assert!(String::from_utf8(output)
        .unwrap()
        .contains(&format!("\"manifest\":{canonical},")));
    assert!(!temp.path().join("state").exists());
}

#[test]
fn discovery_exposes_delegated_actions_without_granting_authority() {
    let dir = tempfile::tempdir().unwrap();
    let api = run(dir.path(), &["describe"], 0);
    assert_eq!(
        api["delivery"]["guide"],
        json!(["hgs", "guide", "extension-delivery"])
    );
    assert_eq!(api["delivery"]["startsDisabled"], true);
    assert_eq!(api["delivery"]["fixedArgumentOrder"], true);
    assert_eq!(
        api["delivery"]["signedUpdate"],
        "update SIGNED ID --digest HEX --revision R --current OLD_HEX --key PUB --expect-sha256 SHA"
    );
    for command in [
        "sign", "publish", "digest", "enable", "install", "update", "disable",
    ] {
        assert_eq!(run(dir.path(), &[command], 2)["error"], "usage");
    }
    let id = "cider.an-example";
    let pin = "0".repeat(64);
    let common = [
        "install",
        "missing",
        id,
        "--digest",
        &pin,
        "--revision",
        "0",
    ];
    for invalid in [
        vec!["--key", &pin],
        vec!["--current", &pin],
        vec!["--expect-sha256", &pin],
        vec!["--key", &pin, "--key", &pin],
    ] {
        assert_eq!(
            run(dir.path(), &[common.to_vec(), invalid].concat(), 2)["error"],
            "usage"
        );
    }
    assert_eq!(
        run(
            dir.path(),
            &["update", "missing", id, "--digest", &pin, "--revision", "1"],
            2
        )["error"],
        "usage"
    );
}

#[cfg(unix)]
#[test]
fn signing_and_publishing_pin_the_reviewed_files_and_use_only_explicit_helpers() {
    use ed25519_dalek::{Signer, SigningKey};
    use std::{
        os::unix::fs::PermissionsExt,
        time::{SystemTime, UNIX_EPOCH},
    };
    use zerus_extension_contract::{Catalog, CatalogEdition};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let first = run(dir, &["init", "cider.sample", "background"], 0);
    fs::write(dir.join("pkg"), first.to_string()).unwrap();
    let catalog = run(dir, &["catalog", "build", "cider", "pkg"], 0);
    let raw = catalog.to_string();
    fs::write(dir.join("unsigned"), &raw).unwrap();
    let pin = run(dir, &["digest", "unsigned"], 0)["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    let key = SigningKey::from_bytes(&[3u8; 32]);
    let public = hex::encode(key.verifying_key().as_bytes());
    let issued = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 1;
    let edition = CatalogEdition {
        sequence: 12,
        issued_at: issued,
        expires_at: issued + 600,
        next_key: None,
    };
    let bytes = edition
        .signing_bytes(&Catalog::parse(&raw).unwrap(), &public)
        .unwrap();
    fs::write(dir.join("payload"), &bytes).unwrap();
    let signature = hex::encode(key.sign(&bytes).to_bytes());
    let helper = dir.join("helper");
    let script = |code: &str| {
        fs::write(&helper, format!("#!/bin/sh\nset -eu\n{code}\n")).unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    };
    let path = helper.to_str().unwrap();
    let start = issued.to_string();
    let end = (issued + 600).to_string();
    let sign = [
        "sign",
        "unsigned",
        "--namespace",
        "cider",
        "--key",
        &public,
        "--sequence",
        "12",
        "--issued-at",
        &start,
        "--expires-at",
        &end,
        "--expect-sha256",
        &pin,
        "--signer",
        path,
    ];
    script(&format!(
        r#"test "$#" = 0
test -z "${{HGS_CONFIG_DIR+x}}"
cat > received
cmp payload received
echo {signature}"#
    ));
    fs::write(dir.join("unsigned"), format!("{raw}\n")).unwrap();
    assert_eq!(run(dir, &sign, 1)["error"], "digest_mismatch");
    assert!(!dir.join("received").exists());
    fs::write(dir.join("unsigned"), raw).unwrap();
    let signed = run(dir, &sign, 0);
    fs::write(dir.join("signed"), format!("{signed}\n")).unwrap();
    assert_eq!(
        run(dir, &["catalog", "verify", "signed", &public], 0)["sequence"],
        12
    );
    let hash = run(dir, &["digest", "signed"], 0)["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    let publish = [
        "publish",
        "signed",
        "--publisher",
        path,
        "--namespace",
        "cider",
        "--key",
        &public,
        "--expect-sha256",
        &hash,
    ];
    script(
        r#"test "$#" = 3
cat > uploaded
printf '{"apiVersion":1,"namespace":"%s","sequence":%s,"sha256":"%s"}' "$1" "$2" "$3""#,
    );
    let receipt = run(dir, &publish, 0);
    assert_eq!(receipt["acknowledged"], true);
    assert_eq!(
        fs::read(dir.join("signed")).unwrap(),
        fs::read(dir.join("uploaded")).unwrap()
    );
    script("cat >/dev/null; echo private-signer-detail >&2; echo '{}'");
    let failure = run(dir, &publish, 1);
    assert_eq!(failure["error"], "unknown");
    assert!(!failure.to_string().contains("private-signer-detail"));
    script(&format!("cat >/dev/null;echo {}", "0".repeat(128)));
    assert_eq!(run(dir, &sign, 1)["error"], "signature");
}
