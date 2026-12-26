//! Exercise the installed entry point with the tutorial, without a profile.
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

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
        &output.stderr
    } else {
        &output.stdout
    };
    serde_json::from_slice(bytes).unwrap()
}

#[test]
fn tutorial_round_trip_uses_the_installed_command() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let first = run(dir, &["init", "ember.shift-watch", "overview"], 0);
    let guide = include_str!("../docs/extension-author.md").replace("\r\n", "\n");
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
