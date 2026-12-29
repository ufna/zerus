use super::*;
use sha2::{Digest, Sha256};

const COPY: &[u8] = b"Total 60\r\n";

fn request() -> Request {
    serde_json::from_value(json!({"op":"compare","pin":pin(),"token":TOKEN})).unwrap()
}

fn proposal() -> Value {
    let mut source = dual("secondary");
    source["snapshot"] = json!(true);
    source["compare"] = json!(true);
    source["pending"]["compare"] = json!(17);
    source
}

fn held() -> Value {
    let mut source = proposal();
    source["pending"] = Value::Null;
    source["last"] = json!({
        "token":TOKEN,"outcome":"accepted","recipient":"secondary",
        "snapshotSha256":format!("{:x}", Sha256::digest(COPY)),
        "compare":17,"comparison":"held"
    });
    source
}

#[test]
fn renderer_cannot_supply_a_selection_or_verdict_and_cannot_downgrade_to_plain_send() {
    for (field, value) in [
        ("pin", json!([TOKEN, 4])),
        ("path", json!("/tmp/unreviewed.txt")),
        ("sample", json!(COPY)),
        ("sha256", held()["last"]["snapshotSha256"].clone()),
        ("matches", json!(true)),
        ("compare", json!(17)),
        ("confirmed", json!(true)),
    ] {
        let mut req = json!({"op":"compare","pin":pin(),"token":TOKEN});
        req[field] = value;
        assert!(serde_json::from_value::<Request>(req).is_err());
    }
    let result = execute(approval(), |_| list(&proposal()), |_, _| panic!());
    assert_eq!(result.err(), Some("stale"));
}

#[test]
fn comparison_requires_a_grant_and_an_accepted_snapshot_with_consistent_reply_state() {
    for mut item in [proposal(), held()] {
        for field in ["compare", "snapshot", "reply"] {
            let mut bad = item.clone();
            bad.as_object_mut().unwrap().remove(field);
            assert!(list(&bad).is_err());
        }
        for value in [Value::Null, json!(false), json!(1)] {
            item["compare"] = value;
            assert!(list(&item).is_err());
        }
    }
    for value in [json!(0), json!(65536), json!("17"), Value::Null] {
        let mut item = proposal();
        item["pending"]["compare"] = value.clone();
        assert!(list(&item).is_err());
        let mut item = held();
        item["last"]["compare"] = value;
        assert!(list(&item).is_err());
    }
    for field in ["compare", "comparison", "snapshotSha256"] {
        let mut item = held();
        item["last"].as_object_mut().unwrap().remove(field);
        assert!(list(&item).is_err());
    }
    for bad in [Value::Null, json!("pending"), json!({"held":null})] {
        let mut item = held();
        item["last"]["comparison"] = bad;
        assert!(list(&item).is_err());
    }
    for (state, expected) in [
        ("waiting", None),
        ("held", None),
        ("matched", Some(17)),
        ("skipped", Some(2)),
        ("changed", None),
    ] {
        let mut item = held();
        item["last"]["comparison"] = json!(state);
        for code in [None, Some(17), Some(2)] {
            if let Some(value) = code {
                item["replyCode"] = json!(value);
            }
            if code == expected {
                assert_eq!(json!(list(&item).unwrap())["entries"][0], item);
            } else {
                assert!(list(&item).is_err());
            }
        }
        if matches!(state, "waiting" | "held") {
            item.as_object_mut().unwrap().remove("replyCode");
            item["pending"] = proposal()["pending"].clone();
            assert!(list(&item).is_err());
        }
    }
}

#[test]
fn only_the_current_hold_can_open_the_picker() {
    for (field, value) in [
        ("/pin/revision", json!(5)),
        ("/last/token", json!(OTHER)),
        ("/last/comparison", json!("waiting")),
        ("/last/comparison", json!("changed")),
        ("/status", json!("fault")),
        ("/status", json!("paused")),
    ] {
        let mut source = held();
        *source.pointer_mut(field).unwrap() = value;
        if field == "/status" {
            source["secondary"]["status"] = source["status"].clone();
        }
        let result = execute(request(), |_| list(&source), |_, _| panic!());
        assert_eq!(result.err(), Some("stale"));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sending_a_required_copy_binds_the_code_into_the_review_and_displays_it() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("note");
    std::fs::write(&path, COPY).unwrap();
    let mut wire = Value::Null;
    execute_with_picker(
        snapshot_request(),
        |req| {
            wire = req;
            list(&proposal())
        },
        || snapshot::Selection::read(path),
        |entry, review| {
            let note = entry.comparison_note().unwrap();
            assert!(note.contains("17"));
            assert!(dialog_body(entry, review).contains(&note));
            Ok(true)
        },
    )
    .unwrap();
    assert_eq!(wire["op"], "snapshot");
    assert_eq!(wire["review"]["compare"], 17);
    assert_eq!(wire["document"]["sha256"], held()["last"]["snapshotSha256"]);
}

#[cfg(target_os = "linux")]
#[test]
fn comparison_of_raw_bytes_uses_the_receipt_recipient_and_a_fresh_pin_even_while_busy() {
    use zerus_client_core::send::snapshot::MAX_BYTES;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("private-path");
    for sample in [
        COPY.to_vec(),
        b"Total 61\r\n".to_vec(),
        b"Total 60\n".to_vec(),
        vec![],
        vec![0xff],
        vec![0xff; MAX_BYTES + 1],
        vec![0xff; 65536],
    ] {
        std::fs::write(&path, &sample).unwrap();
        let mut source = held();
        let mut calls = vec![];
        let result = execute_with_picker(
            request(),
            |wire| {
                calls.push(wire);
                if calls.len() <= 3 {
                    source["pin"]["revision"] = json!(3 + calls.len());
                    source["secondary"]["status"] = json!("busy");
                    list(&source)
                } else {
                    Err("unknown")
                }
            },
            || snapshot::Selection::read(path.clone()),
            |entry, review| {
                assert!(
                    matches!(review, Review::Compare(check) if check.matches == (sample == COPY))
                );
                let body = dialog_body(entry, review);
                assert!(body.contains(&entry.secondary_target().unwrap().name));
                assert!(!body.contains(&entry.target.name));
                assert!(body.contains(held()["last"]["snapshotSha256"].as_str().unwrap()));
                assert!(!body.contains("private-path"));
                assert!(!body.contains("Total"));
                Ok(true)
            },
        );
        assert_eq!(result.err(), Some("unknown"));
        let expected = json!({
            "op":"compare", "pin":source["pin"], "token":TOKEN,
            "sample":&sample[..sample.len().min(MAX_BYTES+1)]
        });
        assert_eq!(
            invocation(&expected).unwrap().stdin.unwrap().len(),
            serde_json::to_vec(&expected).unwrap().len()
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
    }
}

#[cfg(target_os = "linux")]
#[test]
fn recheck_the_same_hold_after_both_native_dialogs() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("note");
    std::fs::write(&path, COPY).unwrap();
    for (field, value) in [
        ("/pin/generation", json!(OTHER)),
        ("/pin/revision", json!(3)),
        ("/sha256", json!("e".repeat(64))),
        ("/secondary/target/runId", json!(OTHER)),
        ("/last/token", json!(OTHER)),
        ("/last/recipient", json!("primary")),
        ("/last/compare", json!(18)),
        ("/last/snapshotSha256", json!("f".repeat(64))),
        ("/last/comparison", json!("changed")),
    ] {
        for stage in [2, 3] {
            let mut calls = 0;
            let mut source = held();
            let result = execute_with_picker(
                request(),
                |wire| {
                    assert_eq!(wire, json!({"op":"list"}));
                    calls += 1;
                    if calls == stage {
                        *source.pointer_mut(field).unwrap() = value.clone();
                    }
                    list(&source)
                },
                || snapshot::Selection::read(path.clone()),
                |_, _| {
                    assert_eq!(stage, 3);
                    Ok(true)
                },
            );
            assert_eq!(result.err(), Some("stale"));
            assert_eq!(calls, stage);
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn cancellation_or_a_changed_selection_leaves_the_hold_intact() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("note");
    for change in ["cancel", "edited", "replaced", "symlink"] {
        std::fs::write(&path, COPY).unwrap();
        let result = execute_with_picker(
            request(),
            |wire| {
                assert_eq!(wire, json!({"op":"list"}));
                list(&held())
            },
            || snapshot::Selection::read(path.clone()),
            |_, _| {
                match change {
                    "cancel" => return Ok(false),
                    "edited" => std::fs::write(&path, "Total 61").unwrap(),
                    "replaced" => {
                        std::fs::rename(&path, temp.path().join("old")).unwrap();
                        std::fs::write(&path, COPY).unwrap();
                    }
                    _ => {
                        std::fs::remove_file(&path).unwrap();
                        std::os::unix::fs::symlink(temp.path().join("old"), &path).unwrap();
                    }
                }
                Ok(true)
            },
        );
        assert_eq!(
            result.err(),
            Some(if change == "cancel" {
                "cancelled"
            } else {
                "document"
            })
        );
    }
}
