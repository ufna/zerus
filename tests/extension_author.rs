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
    let guide = text(&["guide", "extension"]);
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
    assert_eq!(
        text(&["extension", "template"]).trim_end(),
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
    let schema = run(dir, &["schema", "--draft"], 0);
    assert_eq!(schema["required"], json!(["id", "version", "contributes"]));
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
            let option = &variants[count];
            assert_eq!(option["properties"]["query"]["const"], entry["query"]);
            assert!(option["properties"].get("scope").is_none());
            assert!(option["properties"].get("slot").is_none());
            count += 1;
        }
    }
    assert_eq!(count, variants.len());
    assert_eq!(count, api["queries"].as_array().unwrap().len());
    for name in ["first", "update"] {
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
