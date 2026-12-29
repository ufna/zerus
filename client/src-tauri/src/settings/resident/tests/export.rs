use super::*;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::PathBuf;

fn request() -> Request {
    serde_json::from_value(json!({"op":"export","pin":pin(),"token":TOKEN})).unwrap()
}

fn matched() -> Value {
    let mut item = dual("secondary");
    item["snapshot"] = json!(true);
    item["compare"] = json!(true);
    item["pending"] = Value::Null;
    item["last"] = json!({
        "token":TOKEN,"outcome":"accepted","recipient":"secondary",
        "snapshotSha256":"a".repeat(64),"compare":17,"comparison":"matched"
    });
    item["replyCode"] = json!(17);
    item
}

fn save(
    exchange: impl FnMut(Value) -> Result<Reply>,
    pick: impl FnOnce() -> Result<PathBuf>,
    confirm: impl FnOnce(&Entry, Review<'_>) -> Result<bool>,
) -> Result<Reply> {
    execute_with_pickers(
        request(),
        exchange,
        || panic!("unexpected source picker"),
        pick,
        confirm,
    )
}

#[test]
fn the_webview_can_only_identify_the_receipt() {
    for (field, value) in [
        ("pin", json!([TOKEN, 4])),
        (
            "pin",
            json!({"generation":TOKEN,"revision":4,"path":"/tmp"}),
        ),
        ("path", json!("/tmp/unreviewed.txt")),
        ("folder", json!({"path":"/tmp","device":1,"inode":2})),
        ("filename", json!("result.txt")),
        ("sha256", matched()["last"]["snapshotSha256"].clone()),
        ("recipient", json!("primary")),
        ("text", json!("substitute")),
        ("confirmed", json!(true)),
    ] {
        let mut req = json!({"op":"export","pin":pin(),"token":TOKEN});
        req[field] = value;
        assert!(serde_json::from_value::<Request>(req).is_err());
    }
    for bad in [
        json!({"op":"export","pin":pin(),"token":TOKEN.to_uppercase()}),
        json!({"op":"export","pin":{"generation":TOKEN,"revision":0},"token":TOKEN}),
    ] {
        let req = serde_json::from_value(bad).unwrap();
        assert_eq!(
            execute(req, |_| panic!(), |_, _| panic!()).err(),
            Some("invalid")
        );
    }
}

#[test]
fn only_the_latest_healthy_match_can_open_the_folder_picker() {
    for state in ["waiting", "held", "skipped", "changed", "plain"] {
        let mut item = matched();
        item.as_object_mut().unwrap().remove("replyCode");
        item["last"]["comparison"] = json!(state);
        if state == "skipped" {
            item["replyCode"] = json!(18);
        } else if state == "plain" {
            let last = item["last"].as_object_mut().unwrap();
            last.remove("comparison");
            last.remove("compare");
        }
        let result = execute(request(), |_| list(&item), |_, _| panic!());
        assert_eq!(result.err(), Some("stale"));
    }
    for state in [
        "paused", "fault", "disabled", "pending", "admitted", "pin", "token", "missing",
    ] {
        let mut item = matched();
        match state {
            "paused" | "fault" | "disabled" => {
                item["enabled"] = json!(state != "disabled");
                item["status"] = json!(if state == "paused" { "paused" } else { "fault" });
                item["secondary"]["status"] = item["status"].clone();
            }
            "pending" | "admitted" => {
                item["pending"] = dual("primary")["pending"].clone();
                item["admitted"] = json!(state == "admitted");
            }
            "pin" => item["pin"]["revision"] = json!(5),
            "token" => item["last"]["token"] = json!(OTHER),
            _ => {
                item["last"] = Value::Null;
                item.as_object_mut().unwrap().remove("replyCode");
            }
        }
        let result = execute(request(), |_| list(&item), |_, _| panic!());
        assert_eq!(result.err(), Some("stale"), "{state}");
    }
}

#[test]
fn review_shows_the_literal_destination_and_actual_recipient_then_submits_only_once() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("50% %s <review>");
    fs::create_dir(&path).unwrap();
    let meta = fs::metadata(&path).unwrap();
    for role in ["single", "primary", "secondary"] {
        let mut item = matched();
        if role == "single" {
            item.as_object_mut().unwrap().remove("secondary");
            item["last"].as_object_mut().unwrap().remove("recipient");
        } else {
            item["last"]["recipient"] = json!(role);
            item["secondary"]["status"] = json!("offline");
        }
        item["status"] = json!("busy");
        let digest = "a".repeat(64);
        let file = path.join(format!("zerus-{digest}.txt"));
        let mut calls = vec![];
        let result = save(
            |wire| {
                calls.push(wire);
                match calls.len() {
                    n @ 1..=3 => {
                        item["pin"]["revision"] = json!(3 + n);
                        list(&item)
                    }
                    4 if role == "single" => list(&item),
                    4 => Err("unknown"),
                    _ => panic!("must not retry"),
                }
            },
            || Ok(path.clone()),
            |entry, review| {
                assert!(matches!(review, Review::Export(_)));
                assert_eq!(entry.pin.revision, 5);
                let body = dialog_body(entry, review);
                assert_eq!(body.lines().nth(1), file.to_str());
                let (recipient, other) = if role == "secondary" {
                    (entry.secondary_target().unwrap(), Some(&entry.target))
                } else {
                    (&entry.target, entry.secondary_target())
                };
                for field in [
                    &entry.id,
                    &entry.sha256,
                    &recipient.name,
                    &recipient.session_id,
                    &recipient.run_id,
                    &recipient.conversation_id,
                ] {
                    assert!(body.contains(field));
                }
                assert!(body.contains(&format!("(SHA-256): {digest}")));
                assert!(other.is_none_or(|target| !body.contains(&target.name)));
                Ok(true)
            },
        );
        if role == "single" {
            assert_eq!(json!(result.unwrap()), json!({"entries":[item]}));
        } else {
            assert_eq!(result.err(), Some("unknown"));
        }
        let expected = json!({"op":"export","pin":item["pin"],"token":TOKEN,"sha256":digest,
            "folder":{"path":path,"device":meta.dev(),"inode":meta.ino()}});
        assert_eq!(
            invocation(&expected).unwrap().stdin.unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
        assert_eq!(
            calls,
            [
                json!({"op":"list"}),
                json!({"op":"list"}),
                json!({"op":"list"}),
                expected
            ]
        );
        assert!(!file.exists());
    }
}

#[test]
fn revalidate_both_the_grant_and_the_receipt_after_each_native_dialog() {
    let tmp = tempfile::tempdir().unwrap();
    for (field, value) in [
        ("/pin/generation", json!(OTHER)),
        ("/pin/revision", json!(3)),
        ("/sha256", json!("e".repeat(64))),
        ("/target/sessionId", json!(OTHER)),
        ("/secondary/target/runId", json!(OTHER)),
        ("/last/token", json!(OTHER)),
        ("/last/recipient", json!("primary")),
        ("/last/snapshotSha256", json!("b".repeat(64))),
        ("/last/compare", json!(18)),
        ("/last/comparison", json!("changed")),
        ("/pending", dual("primary")["pending"].clone()),
        ("/status", json!("paused")),
    ] {
        for stage in [2, 3] {
            let mut item = matched();
            let mut calls = 0;
            let result = save(
                |req| {
                    assert_eq!(req, json!({"op":"list"}));
                    calls += 1;
                    if calls == stage {
                        *item.pointer_mut(field).unwrap() = value.clone();
                        match field {
                            "/last/compare" => item["replyCode"] = value.clone(),
                            "/last/comparison" => {
                                item.as_object_mut().unwrap().remove("replyCode");
                            }
                            "/status" => item["secondary"]["status"] = value.clone(),
                            _ => {}
                        }
                    }
                    list(&item)
                },
                || Ok(tmp.path().to_owned()),
                |_, _| {
                    assert_eq!(stage, 3);
                    Ok(true)
                },
            );
            assert_eq!(result.err(), Some("stale"), "{field}");
            assert_eq!(calls, stage);
        }
    }
}

#[test]
fn cancellation_changed_folder_or_lost_host_never_dispatches() {
    for action in [
        "cancel picker",
        "cancel review",
        "replace",
        "link",
        "disconnect",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("chosen");
        let moved = tmp.path().join("moved");
        fs::create_dir(&path).unwrap();
        let result = save(
            |wire| {
                assert_eq!(wire, json!({"op":"list"}));
                list(&matched())
            },
            || match action {
                "cancel picker" => Err("cancelled"),
                _ => Ok(path.clone()),
            },
            |_, review| {
                let ready = std::cell::Cell::new(true);
                guarded_confirmation(
                    review,
                    || ready.get(),
                    || {
                        match action {
                            "cancel picker" => panic!(),
                            "cancel review" => return Ok(false),
                            "disconnect" => ready.set(false),
                            _ => {
                                fs::rename(&path, &moved).unwrap();
                                if action == "replace" {
                                    fs::create_dir(&path).unwrap();
                                } else {
                                    symlink(&moved, &path).unwrap();
                                }
                            }
                        }
                        Ok(true)
                    },
                )
            },
        );
        let expected = match action {
            "cancel picker" | "cancel review" => "cancelled",
            "disconnect" => "stale",
            _ => "destination",
        };
        assert_eq!(result.err(), Some(expected));
    }
}

#[test]
fn ambiguous_helper_failures_do_not_claim_that_a_file_was_refused() {
    use super::super::export::failure;
    let exit = |stderr: &str| Exit::Code {
        code: 1,
        stdout: vec![],
        stderr: stderr.into(),
    };
    for error in ["destination", "exists", "receipt", "busy", "stale"] {
        assert_eq!(
            failure(exit(&json!({"apiVersion":1,"error":error}).to_string())),
            error
        );
    }
    let exists = r#"{"apiVersion":1,"error":"exists"}"#;
    for ambiguous in [
        Exit::TimedOut,
        Exit::WriteFailed,
        Exit::Code {
            code: 1,
            stdout: b"{}".to_vec(),
            stderr: exists.into(),
        },
        Exit::Code {
            code: 0,
            stdout: vec![],
            stderr: exists.into(),
        },
        exit(""),
        exit(r#"{"apiVersion":1,"error":"size"}"#),
        exit(r#"{"apiVersion":1,"error":"unknown","error":"exists"}"#),
        exit(r#"{"apiVersion":2,"error":"exists"}"#),
        exit(r#"[1,"exists"]"#),
    ] {
        assert_eq!(failure(ambiguous), "unknown");
    }
}
