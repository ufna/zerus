//! Exercise the offline grammar and the hand-off to a disposable desktop.
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn board(home: &Path, args: &[&str], input: &str, success: bool) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hgs"))
        .current_dir(home)
        .env("HOME", home)
        .env("HGS_CONFIG_DIR", home.join("config"))
        .env("HGS_STATE_DIR", home.join("state"))
        .env("XDG_DATA_HOME", home.join("data"))
        .args(["extension", "board"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !input.is_empty() {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.success(), success, "{result:?}");
    let bytes = if success {
        &result.stdout
    } else {
        &result.stderr
    };
    serde_json::from_slice(bytes).unwrap()
}

#[test]
fn discovery_examples_are_checked_without_accessing_the_desktop() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let desc = board(dir, &["--describe"], "", true);
    let legacy = &desc["teamEngine"];
    assert_eq!(legacy["readOnly"], true);
    for verb in ["plan", "journal", "receipt"] {
        assert!(legacy["reads"][verb].is_string());
    }
    for key in [
        "starter",
        "write",
        "operations",
        "schedule",
        "nativeHandoff",
    ] {
        assert!(legacy.get(key).is_none());
    }
    let list = &desc["example"];
    let starter = zerus_extension_contract::Preview::parse(include_str!(
        "../crates/extension-contract/examples/board.json"
    ))
    .unwrap();
    assert_eq!(list["digest"], starter.digest);
    for request in [
        list,
        &desc["examples"]["create"],
        &desc["examples"]["receipt"],
    ] {
        let checked = board(dir, &["--check", "-"], &request.to_string(), true);
        assert_eq!(checked["applied"], false);
        assert_eq!(checked["action"], request["action"]);
    }
    for (field, value, path) in [
        ("id", json!("bad"), "$.id"),
        ("api", json!("board.assigned/1"), "$.binding"),
        ("packageRevision", json!(-1), "$.packageRevision"),
        ("digest", json!("B".repeat(64)), "$.digest"),
        ("action", json!("accept"), "$.task"),
        ("action", json!("run"), "$.action"),
        ("actor", json!("secret-name"), "$"),
        ("binding", json!({}), "$.binding"),
        ("task", Value::Null, "$"),
    ] {
        let mut bad = list.clone();
        bad[field] = value;
        let err = board(dir, &["--check", "-"], &bad.to_string(), false);
        assert_eq!(err["path"], path);
        assert_eq!(err["error"], "invalid");
        assert!(!err.to_string().contains("secret-name"));
    }
    let dup = list.to_string().replacen('{', r#"{"id":"other.task","#, 1);
    assert_eq!(board(dir, &["-"], &dup, false)["error"], "invalid");
    assert_eq!(
        board(dir, &["--check", "-"], &" ".repeat(8193), false)["error"],
        "input"
    );
}

#[test]
fn legacy_planner_mutations_stop_before_offline_approval_or_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let mut request = board(dir.path(), &["--describe"], "", true)["examples"]["create"].clone();
    for field in ["task", "title", "assignee"] {
        request.as_object_mut().unwrap().remove(field);
    }
    request["action"] = json!("engine");
    request["token"] = json!("a".repeat(64));
    for command in [
        json!({"op":"tick"}),
        json!({"op":"schedule","enabled":true}),
        json!({"op":"schedule","enabled":false}),
        json!({"op":"create","task":"review","title":"Review","dependsOn":[]}),
        json!({"op":"archive"}),
    ] {
        request["engine"] = command;
        let text = request.to_string();
        for args in [&["--check", "-"][..], &["-"], &["--remote", "example", "-"]] {
            let refusal = board(dir.path(), args, &text, false);
            assert_eq!(refusal["error"], "permissions", "{refusal}");
            assert_eq!(refusal["path"], "$.action");
            assert!(!refusal.to_string().contains(&"a".repeat(64)));
        }
        let peer = board(dir.path(), &["--peer-v1", "-"], &text, true);
        assert_eq!(peer, json!({"version":1,"refused":"permissions"}));
    }
}

#[cfg(unix)]
fn mock_desktop(dir: &Path) {
    use std::{fs, os::unix::fs::PermissionsExt};
    let helper = dir.join(if cfg!(target_os = "macos") {
        "Applications/hgs-tray.app/Contents/MacOS/hgs-tray"
    } else {
        ".local/bin/hgs-tray"
    });
    fs::create_dir_all(helper.parent().unwrap()).unwrap();
    fs::write(
        &helper,
        r#"#!/bin/sh
set -eu
test "$1" = --extension-operation-v1
cat >> "$HOME/request"
cat "$HOME/reply"
"#,
    )
    .unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(unix)]
#[test]
fn legacy_plan_journal_and_schedule_receipt_are_still_readable() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    mock_desktop(dir);
    let legacy = zerus_extension_contract::Preview::parse(include_str!(
        "../crates/extension-contract/examples/studio.json"
    ))
    .unwrap();
    let manifest = serde_json::to_value(&legacy.manifest).unwrap();
    let binding = &manifest["contributes"][0];
    let request_id = "2b030000-1111-4444-aaaa-000000000001";
    let receipt = json!({
        "revision":4,"requestId":request_id,"actor":"owner","background":false,
        "digest":"b".repeat(64),"action":"engine","op":"schedule",
        "command":{"op":"schedule","enabled":true}
    });
    for action in ["plan", "journal", "receipt"] {
        let mut req = json!({
            "api":"board.tasks/1","action":action,"id":manifest["id"],
            "digest":legacy.digest,"packageRevision":2
        });
        let mut reply = req.clone();
        req["token"] = json!("a".repeat(64));
        reply["kind"] = json!("zerus-board");
        reply["apiVersion"] = json!(1);
        reply["protected"] = json!(true);
        reply["actor"] = json!("64a16552-2381-47af-b4aa-7fc274150045");
        reply["role"] = json!("lead");
        reply["epoch"] = json!("e".repeat(64));
        reply["revision"] = json!(4);
        match action {
            "plan" => {
                reply["workflow"] = binding["workflow"].clone();
                reply["engine"] = binding["engine"].clone();
                reply["scheduled"] = json!(false);
                reply["plan"] = json!({"tasks":[],"members":[]});
            }
            "journal" => {
                req["after"] = json!(0);
                reply["events"] = json!([receipt]);
                reply["next"] = json!(4);
            }
            _ => {
                req["requestId"] = json!(request_id);
                reply["requestId"] = json!(request_id);
                reply["receipt"] = receipt.clone();
            }
        }
        std::fs::write(dir.join("reply"), reply.to_string()).unwrap();
        assert_eq!(board(dir, &["-"], &req.to_string(), true), reply);
        if action == "plan" {
            reply["readOnly"] = json!(true);
            std::fs::write(dir.join("reply"), reply.to_string()).unwrap();
            assert_eq!(board(dir, &["-"], &req.to_string(), true), reply);
        }
    }
}

#[cfg(unix)]
#[test]
fn handoff_preserves_raw_request_and_never_retries_a_mismatched_receipt() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    mock_desktop(dir);
    let desc = board(dir, &["--describe"], "", true);
    let req = &desc["examples"]["create"];
    let body = serde_json::to_string_pretty(req).unwrap();
    let mut reply = req.clone();
    reply["kind"] = json!("zerus-board");
    reply["apiVersion"] = json!(1);
    reply["revision"] = json!(1);
    reply["receipt"] = desc["examples"]["receiptEvent"].clone();
    fs::write(dir.join("reply"), reply.to_string()).unwrap();
    fs::write(dir.join("test.json"), &body).unwrap();
    board(dir, &["--check", "test.json"], "", true);
    assert!(!dir.join("request").exists());
    assert_eq!(board(dir, &["-"], &body, true), reply);
    let envelope: Value = serde_json::from_slice(&fs::read(dir.join("request")).unwrap()).unwrap();
    assert_eq!(envelope, json!({"action":"board","text":body}));
    reply["receipt"]["task"] = json!("replacement");
    fs::write(dir.join("request"), "").unwrap();
    fs::write(dir.join("reply"), reply.to_string()).unwrap();
    let err = board(dir, &["test.json"], "", false);
    assert_eq!(err["error"], "unknown");
    assert!(err["hint"].as_str().unwrap().contains("requestId"));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(dir.join("request")).unwrap()).unwrap(),
        envelope
    );
}

#[cfg(unix)]
#[test]
fn sync_commits_only_valid_pages_and_keeps_stable_offline_pagination() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let temp = tempfile::tempdir().unwrap();
    let dir = &temp.path().canonicalize().unwrap();
    let helper = dir.join(if cfg!(target_os = "macos") {
        "Applications/hgs-tray.app/Contents/MacOS/hgs-tray"
    } else {
        ".local/bin/hgs-tray"
    });
    fs::create_dir_all(helper.parent().unwrap()).unwrap();
    fs::write(
        &helper,
        "#!/bin/sh\ncat > \"$HOME/request\"\ncat \"$HOME/reply\"\n",
    )
    .unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    let desc = board(dir, &["--describe"], "", true);
    let mut request = desc["example"].clone();
    request["action"] = json!("sync");
    request["after"] = json!(0);
    let body = request.to_string();
    let page = |lo: u64, hi: u64| {
        let mut reply = request.clone();
        let mut events = vec![];
        let mut tasks = vec![];
        for n in lo..=hi {
            let mut receipt = desc["examples"]["receiptEvent"].clone();
            let id = format!("row-{}", if n == 22 { 1 } else { n });
            receipt["revision"] = json!(n);
            receipt["task"] = json!(id);
            events.push(receipt);
            tasks.push(json!({"task":id,"stage":1,"title":format!("Revision {n}"),"attempt":0,"status":"todo","assignee":"Editor"}));
        }
        let epoch = "c".repeat(64);
        reply.as_object_mut().unwrap().extend(json!({"actor":"local","role":"local","epoch":epoch,"apiVersion":1,"kind":"zerus-board",
            "tasks":tasks,"events":events,"revision":hi,"resume":{"after":hi,"epoch":epoch}}).as_object().unwrap().clone());
        reply
    };
    let sync = |page: Value, ok| {
        fs::write(dir.join("reply"), page.to_string()).unwrap();
        board(dir, &["--replica", "north", "-"], &body, ok)
    };
    assert_eq!(sync(page(1, 20), true)["replica"]["after"], 20);
    let mut malformed = page(21, 21);
    malformed["tasks"][0]["link"] = json!({"token":"must-not-persist"});
    assert_eq!(sync(malformed, false)["error"], "unknown");
    let mut wrong = page(21, 21);
    wrong["tasks"][0]["task"] = json!("other");
    assert_eq!(sync(wrong, false)["error"], "unknown");
    assert_eq!(board(dir, &["--offline", "north"], "", true)["after"], 20);
    sync(page(21, 21), true);
    let envelope: Value = serde_json::from_slice(&fs::read(dir.join("request")).unwrap()).unwrap();
    let actual: Value = serde_json::from_str(envelope["text"].as_str().unwrap()).unwrap();
    assert_eq!(actual["after"], 20);
    assert_eq!(actual["epoch"], "c".repeat(64));
    let older = board(dir, &["--offline", "north"], "", true)["next"].to_string();
    // A valid standalone projection cannot give an existing task new
    // routing rules. A failed upsert rolls back the event and the cursor.
    let mut changed = page(22, 22);
    let package: Value = serde_json::from_str(include_str!(
        "../crates/extension-contract/examples/workflow.json"
    ))
    .unwrap();
    changed["tasks"][0]["workflow"] = package["contributes"][0]["workflow"].clone();
    changed["tasks"][0]["stages"] = json!(["implement", "verify"]);
    changed["tasks"][0]["round"] = json!(1);
    changed["tasks"][0]["escalated"] = json!(false);
    changed["events"][0].as_object_mut().unwrap().extend(json!({
        "stage":1,"stageName":"implement","round":1,"nextStage":1,"nextRound":1,"escalated":false
    }).as_object().unwrap().clone());
    assert_eq!(sync(changed, false)["error"], "stale");
    assert_eq!(board(dir, &["--offline", "north"], "", true)["after"], 21);
    sync(page(22, 22), true);
    fs::remove_file(helper).unwrap();
    let last = board(dir, &["--offline", "north", &older], "", true);
    assert_eq!(last["tasks"][0]["title"], "Revision 22");
    assert_eq!(last["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(
        board(dir, &["--replica", "../south", "-"], &body, false)["error"],
        "invalid"
    );
    assert_eq!(
        board(dir, &["--remote", "unknown", "-"], &body, false)["error"],
        "permissions"
    );
}
