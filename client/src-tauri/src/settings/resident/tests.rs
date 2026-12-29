use super::*;

mod compare;
#[cfg(target_os = "linux")]
mod export;

fn execute_with_picker(
    request: Request,
    exchange: impl FnMut(Value) -> Result<Reply>,
    pick: impl FnOnce() -> Result<snapshot::Selection>,
    confirm: impl FnOnce(&Entry, Review<'_>) -> Result<bool>,
) -> Result<Reply> {
    execute_with_pickers(
        request,
        exchange,
        pick,
        #[cfg(target_os = "linux")]
        || panic!("unexpected folder picker"),
        confirm,
    )
}

// All legacy actions must remain independent of native file selection.
fn execute(
    request: Request,
    exchange: impl FnMut(Value) -> Result<Reply>,
    confirm: impl FnOnce(&Entry, Review<'_>) -> Result<bool>,
) -> Result<Reply> {
    execute_with_picker(request, exchange, || panic!("unexpected picker"), confirm)
}

const TOKEN: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const OTHER: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaab";
const MESSAGE: &str = "Run 50% of <this> %s %1 %n";

fn pin() -> Value {
    json!({"generation":"12345678-0000-4000-8000-0123456789ab","revision":4})
}

fn entry() -> Value {
    json!({
        "pin":pin(), "id":"ember.review", "sha256":"f".repeat(64), "enabled":true,
        "status":"idle",
        "target":{
            "name":"codex/example/work",
            "sessionId":"12345678-1000-4000-8000-0123456789ab",
            "runId":"12345678-2000-4000-8000-0123456789ab",
            "conversationId":"12345678-3000-4000-8000-0123456789ab",
        },
        "page":{"title":"Progress","rows":[{"label":"Stage","value":"1"}],"actions":[]},
        "tab":{"title":"Steps","rows":[],"actions":[{"id":7,"label":"Run"}]},
        "pending":{"text":MESSAGE,"token":TOKEN}, "admitted":false, "last":null,
    })
}

fn list(item: &Value) -> Result<Reply> {
    reply(&serde_json::to_vec(&json!({"entries":[item]})).unwrap())
}

fn observation(index: usize) -> Value {
    let id = |kind| format!("12345678-{kind}00{index}-4000-8000-0123456789ab");
    json!({"status":"idle","target":{
        "name":format!("codex/example/watch-{index}"),
        "sessionId":id(1), "runId":id(2), "conversationId":id(3)
    }})
}

#[test]
fn watch_is_a_bounded_set_of_distinct_named_local_sessions_with_no_other_effects() {
    let mut item = entry();
    for bad in [
        Value::Null,
        json!([]),
        json!([
            observation(1),
            observation(2),
            observation(3),
            observation(4)
        ]),
        json!([[observation(1)["target"], "idle"]]),
        json!([{"target":["codex/example/other",TOKEN,OTHER,pin()["generation"]],"status":"idle"}]),
        json!([{"target":observation(1)["target"],"status":"waiting"}]),
        json!([{"target":observation(1)["target"],"status":"idle","send":true}]),
    ] {
        item["watch"] = bad;
        assert!(list(&item).is_err());
    }
    item["watch"] = json!([observation(1), observation(2), observation(3)]);
    assert!(list(&item).is_ok());
    for key in ["name", "sessionId", "runId", "conversationId"] {
        for overlap in [&item["target"], &item["watch"][0]["target"]] {
            let mut bad = item.clone();
            bad["watch"][1]["target"][key] = overlap[key].clone();
            assert!(list(&bad).is_err());
        }
    }
    for mut bad in [working(), starter(), worktree_starter(), ready(), active()] {
        bad["watch"] = item["watch"].clone();
        assert!(list(&bad).is_err());
    }
    for status in ["waiting", "fault", "paused"] {
        let mut stale = item.clone();
        stale["status"] = json!(status);
        assert!(list(&stale).is_err());
        for row in stale["watch"].as_array_mut().unwrap() {
            row["status"] = json!(status);
        }
        assert!(list(&stale).is_ok());
    }
}

#[test]
fn watch_review_keeps_the_primary_recipient_and_binds_the_read_only_sessions_in_order() {
    let mut source = entry();
    source["watch"] = json!([observation(2), observation(1)]);
    source["watch"][1]["status"] = json!("busy");
    let mut calls = vec![];
    execute(
        approval(),
        |wire| {
            calls.push(wire);
            list(&source)
        },
        |service, review| {
            assert!(matches!(review, Review::Send(MESSAGE)));
            let body = dialog_body(service, review);
            let recipient = body.find("codex/example/work").unwrap();
            let first = body.find("codex/example/watch-2").unwrap();
            let second = body.find("codex/example/watch-1").unwrap();
            assert!(recipient < first && first < second);
            Ok(true)
        },
    )
    .unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1]["review"]["target"], source["target"]);
    assert_eq!(
        calls[1]["review"]["watch"],
        json!([observation(2)["target"], observation(1)["target"]])
    );
    source["watch"][0]["status"] = json!("offline");
    assert_eq!(
        execute(
            approval(),
            |wire| {
                assert_eq!(wire, json!({"op":"list"}));
                list(&source)
            },
            |_, _| panic!("unavailable observation")
        )
        .err(),
        Some("stale")
    );
}

fn approval() -> Request {
    serde_json::from_value(json!({"op":"approve","pin":pin(),"token":TOKEN})).unwrap()
}

fn interrupt() -> Request {
    serde_json::from_value(json!({"op":"interrupt","pin":pin(),"token":TOKEN})).unwrap()
}

const TURN: &str = "1793000000.1234567";

fn working() -> Value {
    let mut source = entry();
    source["status"] = json!("busy");
    source["pending"]["interrupt"] = json!(TURN);
    source
}

fn start() -> Request {
    serde_json::from_value(json!({"op":"start","pin":pin(),"token":TOKEN})).unwrap()
}

fn follow() -> Request {
    serde_json::from_value(json!({"op":"follow","pin":pin(),"token":TOKEN})).unwrap()
}

fn ready() -> Value {
    let mut source = entry();
    let session = format!("codex/example/service-{TOKEN}");
    source["pending"] = Value::Null;
    source["last"] = json!({"token":TOKEN,"start":true,"outcome":"accepted","session":session});
    source["follow"] = json!({"state":"ready","target":{
        "name":session,
        "sessionId":"12345678-4000-4000-8000-0123456789ab",
        "runId":"12345678-5000-4000-8000-0123456789ab",
        "conversationId":"12345678-6000-4000-8000-0123456789ab"
    }});
    source
}

fn active() -> Value {
    let mut item = ready();
    item["target"] = item["follow"]["target"].take();
    item["follow"] = json!({"state":"active"});
    item
}

fn starter() -> Value {
    let mut source = entry();
    source["pending"] = json!({
        "text": "Check the staging branch",
        "token": TOKEN,
        "start": {
            "folder": "/work/50% complete",
            "account": "native-codex",
            "tag": format!("service-{TOKEN}"),
            "directory": {
                "device": (1_u64 << 53) + 1,
                "inode": u64::MAX,
                "birth": [-1, 999_999_999]
            }
        }
    });
    source
}

fn worktree_starter() -> Value {
    let mut source = starter();
    source["pending"]["start"]["worktree"] = json!({
        "folder": "/work/50% complete-work-aaaaaaaa",
        "branch": "work-aaaaaaaa",
        "base": "b".repeat(40),
        "common": "/private/repository.git",
        "commonDirectory": { "device": u64::MAX, "inode": (1_u64 << 53) + 1, "birth": null },
        "parentDirectory": { "device": 7, "inode": u64::MAX - 2, "birth": [9, 999_999_998] }
    });
    source
}

#[test]
fn the_webview_cannot_submit_a_review_a_module_or_ambient_confirmation() {
    for bad in [
        json!({"op":"list","path":"/tmp/example"}),
        json!({"op":"install","module":"example.wasm"}),
        json!({"op":"approve","pin":pin(),"review":{}}),
        json!({"op":"approve","pin":pin(),"token":TOKEN,"confirmed":true}),
        json!({"op":"approve","pin":pin(),"token":TOKEN,"text":"Changed"}),
        json!({"op":"approve","pin":pin(),"token":TOKEN,"target":entry()["target"]}),
        json!({"op":"approve","pin":pin(),"token":TOKEN,"recipient":"primary"}),
        json!({"op":"approve","pin":pin(),"token":TOKEN,"secondary":observation(1)["target"]}),
        json!({"op":"interrupt","pin":pin(),"token":TOKEN,"interrupt":TURN}),
        json!({"op":"interrupt","pin":pin(),"token":TOKEN,"target":entry()["target"]}),
        json!({"op":"interrupt","pin":pin(),"token":TOKEN,"text":"Changed"}),
        json!({"op":"interrupt","pin":[TOKEN,4],"token":TOKEN}),
        json!({"op":"start","pin":pin(),"token":TOKEN,"review":starter()["pending"]}),
        json!({"op":"start","pin":pin(),"token":TOKEN,"start":starter()["pending"]["start"]}),
        json!({"op":"start","pin":pin(),"token":TOKEN,"confirmed":true}),
        json!({"op":"start","pin":pin(),"token":TOKEN,"folder":"/another"}),
        json!({"op":"start","pin":pin(),"token":TOKEN,"worktree":worktree_starter()["pending"]["start"]["worktree"]}),
        json!({"op":"follow","pin":pin(),"token":TOKEN,"review":{}}),
        json!({"op":"follow","pin":pin(),"token":TOKEN,"confirmed":true}),
        json!({"op":"follow","pin":pin(),"token":TOKEN,"message":true}),
        json!({"op":"follow","pin":pin(),"token":TOKEN,"created":ready()["follow"]["target"]}),
        json!({"op":"follow","pin":pin(),"token":TOKEN,"target":entry()["target"]}),
        json!({"op":"act","pin":pin(),"id":1.5}),
        json!({"op":"reject","pin":{"generation":TOKEN,"revision":4,"session":OTHER}}),
        json!({"op":"retire","pin":pin()}),
    ] {
        assert!(serde_json::from_value::<Request>(bad).is_err());
    }
}

#[test]
fn noncanonical_or_unbounded_identifiers_never_reach_the_cli() {
    for bad in [
        json!({"op":"approve","pin":pin(),"token":TOKEN.to_uppercase()}),
        json!({"op":"approve","pin":pin(),"token":uuid::Uuid::nil().to_string()}),
        json!({"op":"interrupt","pin":pin(),"token":TOKEN.to_uppercase()}),
        json!({"op":"start","pin":pin(),"token":TOKEN.to_uppercase()}),
        json!({"op":"start","pin":{"generation":TOKEN,"revision":0},"token":TOKEN}),
        json!({"op":"follow","pin":pin(),"token":TOKEN.to_uppercase()}),
        json!({"op":"follow","pin":{"generation":TOKEN,"revision":0},"token":TOKEN}),
        json!({"op":"act","pin":pin(),"id":0}),
        json!({"op":"act","pin":{"generation":TOKEN,"revision":0},"id":7}),
        json!({"op":"reject","pin":{"generation":TOKEN,"revision":1_u64<<53}}),
        json!({"op":"revoke","pin":{"generation":"bad","revision":1}}),
    ] {
        let request = serde_json::from_value(bad).unwrap();
        assert_eq!(
            execute(
                request,
                |_| panic!("unexpected exchange"),
                |_, _| panic!("unexpected dialog")
            )
            .err(),
            Some("invalid")
        );
    }
    assert!(invocation(&json!({"op":"approve","text":"x".repeat(8192)})).is_err());
}

#[test]
fn list_act_and_reject_are_bounded_data_on_stdin_only() {
    for req in [
        json!({"op":"list"}),
        json!({"op":"act","id":7,"pin":pin()}),
        json!({"op":"reject","pin":pin()}),
    ] {
        let mut calls = 0;
        execute(
            serde_json::from_value(req.clone()).unwrap(),
            |wire| {
                calls += 1;
                let call = invocation(&wire)?;
                assert_eq!(call.args, ["extension", "resident"]);
                assert_eq!(
                    serde_json::from_slice::<Value>(&call.stdin.unwrap()).unwrap(),
                    req
                );
                assert!(call.request_id.is_none());
                list(&entry())
            },
            |_, _| panic!("unexpected dialog"),
        )
        .unwrap();
        assert_eq!(calls, 1);
    }
}

#[test]
fn only_the_freshly_displayed_proposal_is_submitted_once_even_if_its_receipt_is_lost() {
    let source = entry();
    let mut calls = vec![];
    let displayed = std::cell::Cell::new(false);
    let result = execute(
        approval(),
        |wire| {
            calls.push(wire);
            if calls.len() == 1 {
                assert!(!displayed.get());
                list(&source)
            } else {
                assert!(displayed.get());
                Err("unknown")
            }
        },
        |service, message| {
            assert!(matches!(message, Review::Send(MESSAGE)));
            let body = dialog_body(service, message);
            for field in ["name", "sessionId", "runId", "conversationId"] {
                assert!(body.contains(source["target"][field].as_str().unwrap()));
            }
            assert!(body.contains("ember.review"));
            assert!(body.contains(&"f".repeat(64)));
            assert!(body.ends_with("\nRun 50%% of <this> %%s %%1 %%n"));
            assert!(!displayed.replace(true));
            Ok(true)
        },
    );
    assert_eq!(result.err(), Some("unknown"));
    assert_eq!(
        calls,
        [
            json!({"op":"list"}),
            json!({"op":"approve","pin":pin(),"review":{
                "id":source["id"], "sha256":source["sha256"], "target":source["target"],
                "token":TOKEN, "text":MESSAGE,
            }}),
        ]
    );
}

#[test]
fn interrupt_reviews_the_exact_busy_turn_once_and_keeps_the_decimal_marker() {
    let source = working();
    for accepted in [false, true] {
        let mut calls = vec![];
        let result = execute(
            interrupt(),
            |wire| {
                calls.push(wire);
                if calls.len() == 1 {
                    list(&source)
                } else {
                    Err("unknown")
                }
            },
            |service, review| {
                assert!(matches!(
                    review,
                    Review::Interrupt {
                        marker: TURN,
                        reason: MESSAGE,
                        ..
                    }
                ));
                let body = dialog_body(service, review);
                let local = turn_time(TURN).unwrap().with_timezone(&chrono::Local);
                assert!(body.contains(&local.format("%Y-%m-%d %H:%M:%S.1234567 %:z").to_string()));
                assert!(!body.contains(TURN));
                for field in ["name", "sessionId", "runId", "conversationId"] {
                    assert!(body.contains(source["target"][field].as_str().unwrap()));
                }
                for field in [
                    "Run 50%%",
                    "only this turn",
                    "will not be sent",
                    "Background work",
                ] {
                    assert!(body.contains(field), "{body}");
                }
                Ok(accepted)
            },
        );
        assert_eq!(
            result.err(),
            Some(if accepted { "unknown" } else { "cancelled" })
        );
        let mut expected = vec![json!({"op":"list"})];
        if accepted {
            expected.push(json!({"op":"interrupt","pin":pin(),"review":{
                "id":source["id"], "sha256":source["sha256"], "target":source["target"],
                "token":TOKEN, "text":MESSAGE, "interrupt":TURN
            }}));
        }
        assert_eq!(calls, expected);
    }
}

#[test]
fn interrupt_requires_the_correct_operation_revision_and_status() {
    let with_field = |path: &str, value| {
        let mut source = working();
        *source.pointer_mut(path).unwrap() = value;
        source
    };
    for (request, source) in [
        (interrupt(), entry()),
        (interrupt(), starter()),
        (interrupt(), with_field("/pin/revision", json!(5))),
        (interrupt(), with_field("/pending/token", json!(OTHER))),
        (interrupt(), with_field("/admitted", json!(true))),
        (interrupt(), with_field("/status", json!("idle"))),
        (interrupt(), with_field("/status", json!("offline"))),
        (approval(), with_field("/status", json!("idle"))),
        (start(), with_field("/status", json!("idle"))),
        (approval(), working()),
    ] {
        let result = execute(
            request,
            |wire| {
                assert_eq!(wire, json!({"op":"list"}));
                list(&source)
            },
            |_, _| panic!("unexpected dialog"),
        );
        assert_eq!(result.err(), Some("stale"));
    }
}

#[test]
fn interrupt_markers_are_named_exclusive_and_never_part_of_a_transfer() {
    let mut settled = entry();
    settled["pending"] = Value::Null;
    settled["last"] = json!({"interrupt": TURN,"outcome":"accepted","token":TOKEN});
    for source in [working(), settled.clone()] {
        assert_eq!(json!(list(&source).unwrap()), json!({"entries":[source]}));
        let key = if source["pending"].is_null() {
            "last"
        } else {
            "pending"
        };
        let mut invalid = source.clone();
        for marker in [
            Value::Null,
            json!(true),
            json!(1793000000.5),
            json!(""),
            json!("NaN"),
            json!("0"),
            json!("01"),
            json!("1e3"),
            json!("-1"),
            json!("1.20"),
            json!("0.0000000001"),
            json!("253402300800"),
            json!("1793000000\n"),
        ] {
            invalid[key]["interrupt"] = marker;
            assert!(list(&invalid).is_err());
        }
        invalid[key] = if key == "last" {
            json!([TOKEN, "accepted"])
        } else {
            json!([MESSAGE, TOKEN])
        };
        assert!(list(&invalid).is_err());
        let mut foreign = source;
        foreign["target"]["name"] = json!("claude/example/work");
        assert!(list(&foreign).is_err());
    }
    let mut launch = starter();
    launch["pending"]["interrupt"] = json!(TURN);
    assert!(list(&launch).is_err());
    settled["last"]["start"] = json!(true);
    assert!(list(&settled).is_err());
    let mut switched = active();
    switched["follow"]["message"] = json!(true);
    switched["pending"] = json!({"token":OTHER,"text":MESSAGE,"interrupt":TURN});
    assert!(list(&switched).is_err());
}

#[test]
fn starting_uses_a_separate_native_review_and_the_exact_directory_never_leaves_native_code() {
    let source = starter();
    let mut visible = source.clone();
    visible["pending"]["start"]
        .as_object_mut()
        .unwrap()
        .remove("directory");
    let rendered = serde_json::to_value(list(&source).unwrap()).unwrap();
    assert_eq!(rendered, json!({"entries":[visible]}));
    let mut calls = vec![];
    let approved = std::cell::Cell::new(false);
    let result = execute(
        start(),
        |wire| {
            let call = invocation(&wire)?;
            let sent = serde_json::from_slice::<Value>(&call.stdin.unwrap()).unwrap();
            calls.push(sent);
            if !approved.get() {
                assert_eq!(call.timeout, Duration::from_secs(12));
                return list(&source);
            }
            assert_eq!(call.timeout, Duration::from_secs(100));
            Err("unknown")
        },
        |service, proposal| {
            let dialog = dialog_body(service, proposal);
            for value in [
                "ember.review",
                "codex/example/work",
                "/work/50%% complete",
                "native-codex",
                &format!("service-{TOKEN}"),
                "Check the staging branch",
                "default settings",
                "will not be sent",
                "change the same files",
                "does not grant",
            ] {
                assert!(dialog.contains(value), "{dialog}");
            }
            assert!(!dialog.contains("\nMessage\n"));
            assert!(!approved.replace(true));
            Ok(true)
        },
    );
    assert_eq!(result.err(), Some("unknown"));
    assert_eq!(
        calls,
        [
            json!({"op":"list"}),
            json!({"op":"start","pin":pin(),"review":{
                "id":source["id"], "sha256":source["sha256"], "target":source["target"],
                "token":TOKEN,"text":source["pending"]["text"],"start":source["pending"]["start"]
            }}),
        ]
    );
}

#[test]
fn worktree_review_keeps_private_evidence_native_and_submits_the_exact_plan_once() {
    for len in [40, 64] {
        let mut source = worktree_starter();
        let commit = "b".repeat(len);
        source["pending"]["start"]["worktree"]["base"] = json!(commit);
        let rendered = serde_json::to_value(list(&source).unwrap()).unwrap();
        let public = &rendered["entries"][0]["pending"]["start"];
        assert!(public.get("directory").is_none());
        assert_eq!(
            public["worktree"],
            json!({
                "folder":"/work/50% complete-work-aaaaaaaa","branch":"work-aaaaaaaa","base":commit
            })
        );
        let mut calls = vec![];
        let result = execute(
            start(),
            |wire| {
                let call = invocation(&wire)?;
                let sent = serde_json::from_slice::<Value>(&call.stdin.unwrap()).unwrap();
                calls.push(sent);
                if calls.len() == 1 {
                    return list(&source);
                }
                assert_eq!(call.timeout, Duration::from_secs(420));
                Err("unknown")
            },
            |service, proposal| {
                let dialog = dialog_body(service, proposal);
                for value in [
                    "Source folder: /work/50%% complete\n",
                    "New worktree: /work/50%% complete-work-aaaaaaaa",
                    "Branch: work-aaaaaaaa",
                    &format!("Base commit: {commit}"),
                    "Uncommitted changes stay in the source folder",
                    "checkout hooks and filters",
                    "folder and branch may remain",
                    "Revoking access will not remove them",
                    "does not grant the extension access",
                ] {
                    assert!(dialog.contains(value), "{dialog}");
                }
                assert!(!dialog.contains("change the same files"));
                assert!(!dialog.contains("/private/repository.git"));
                Ok(true)
            },
        );
        assert_eq!(result.err(), Some("unknown"));
        assert_eq!(
            calls,
            [
                json!({"op":"list"}),
                json!({"op":"start","pin":pin(),"review":{
                    "id":source["id"], "sha256":source["sha256"], "target":source["target"],
                    "token":TOKEN, "text":source["pending"]["text"],"start":source["pending"]["start"]
                }}),
            ]
        );
    }
}

#[test]
fn cancelling_checkout_does_not_authorize_creation_or_a_shared_folder_launch() {
    let result = execute(
        start(),
        |wire| {
            assert_eq!(wire, json!({"op":"list"}));
            list(&worktree_starter())
        },
        |_, _| Ok(false),
    );
    assert_eq!(result.err(), Some("cancelled"));
}

#[test]
fn worktree_requires_the_original_sibling_commit_and_named_directory_records() {
    for (field, bad) in [
        ("folder", json!("/other/source-work-aaaaaaaa")),
        ("folder", json!("/work/50% complete-work-aaaabbbb")),
        ("branch", json!("work-bbbbbbbb")),
        ("base", json!("HEAD")),
        ("base", json!("a".repeat(41))),
        ("base", json!("A".repeat(64))),
        ("base", json!("0".repeat(40))),
        ("base", json!("x".repeat(40))),
        ("common", json!("relative.git")),
        ("common", json!("/repo/../secret")),
        ("common", json!("/repo\n/secret")),
        ("commonDirectory", json!([1, 2, null])),
        (
            "commonDirectory",
            json!({"device":1,"inode":-1,"birth":null}),
        ),
        ("parentDirectory", json!({"device":1,"inode":2})),
        (
            "parentDirectory",
            json!({"device":1,"inode":2,"birth":[0,1_000_000_000]}),
        ),
        ("extra", json!(true)),
    ] {
        let mut source = worktree_starter();
        source["pending"]["start"]["worktree"][field] = bad;
        assert!(list(&source).is_err(), "{field}");
    }
    let mut source = worktree_starter();
    let tree = source["pending"]["start"]["worktree"].take();
    assert!(list(&source).is_err());
    source["pending"]["start"]["worktree"] = json!([
        tree["folder"],
        tree["branch"],
        tree["base"],
        tree["common"],
        tree["commonDirectory"],
        tree["parentDirectory"]
    ]);
    assert!(list(&source).is_err());
    source["pending"]["start"]["worktree"] = tree;
    source["pending"]["start"]["folder"] = json!("/");
    source["pending"]["start"]["worktree"]["folder"] = json!("/-work-aaaaaaaa");
    assert!(list(&source).is_err());
}

#[test]
fn only_accepted_and_unknown_launch_receipts_can_retain_a_generated_worktree() {
    let mut item = ready();
    item["last"]["worktree"] = json!({"folder":"/project-work-aaaaaaaa","branch":"work-aaaaaaaa"});
    assert_eq!(
        serde_json::to_value(list(&item).unwrap()).unwrap()["entries"][0],
        item
    );
    item.as_object_mut().unwrap().remove("follow");
    item["last"].as_object_mut().unwrap().remove("session");
    assert!(list(&item).is_err());
    item["last"]["outcome"] = json!("unknown");
    assert_eq!(
        serde_json::to_value(list(&item).unwrap()).unwrap()["entries"][0],
        item
    );
    for (path, bad) in [
        ("/last/outcome", json!("refused")),
        ("/last/token", json!("bbbbbbbb-aaaa-4aaa-8aaa-aaaaaaaaaaaa")),
        ("/last/worktree", Value::Null),
        (
            "/last/worktree",
            json!(["/project-work-aaaaaaaa", "work-aaaaaaaa"]),
        ),
        ("/last/worktree/branch", json!("work-bbbbbbbb")),
        ("/last/worktree/folder", json!("/../project-work-aaaaaaaa")),
        ("/last/worktree/folder", json!("/-work-aaaaaaaa")),
    ] {
        let mut invalid = item.clone();
        *invalid.pointer_mut(path).unwrap() = bad;
        assert!(list(&invalid).is_err(), "{path}");
    }
    item["last"].as_object_mut().unwrap().remove("start");
    assert!(list(&item).is_err());
}

#[test]
fn cancellation_stale_launch_or_crossed_operation_does_not_authorize_an_effect() {
    let mut stale_token = starter();
    stale_token["pending"]["token"] = json!(OTHER);
    stale_token["pending"]["start"]["tag"] = json!(format!("service-{OTHER}"));
    for (request, source) in [
        (approval(), starter()),
        (start(), entry()),
        (start(), stale_token),
        (start(), {
            let mut item = starter();
            item["pin"]["revision"] = json!(5);
            item
        }),
        (start(), {
            let mut item = starter();
            item["last"] = json!({"outcome":"unknown","token":OTHER,"start":true});
            item
        }),
        (start(), {
            let mut item = starter();
            item["admitted"] = json!(true);
            item
        }),
        (start(), {
            let mut item = starter();
            item["status"] = json!("busy");
            item
        }),
    ] {
        let result = execute(
            request,
            |wire| {
                assert_eq!(wire, json!({"op":"list"}));
                list(&source)
            },
            |_, _| panic!("the operation or its admission changed"),
        );
        assert_eq!(result.err(), Some("stale"));
    }
    let result = execute(
        start(),
        |wire| {
            assert_eq!(wire, json!({"op":"list"}));
            list(&starter())
        },
        |_, _| Ok(false),
    );
    assert_eq!(result.err(), Some("cancelled"));
}

#[test]
fn launch_fields_are_bounded_and_only_the_host_can_choose_the_name() {
    for (field, bad) in [
        ("folder", json!("relative")),
        ("folder", json!("/a/../b")),
        ("folder", json!("/work\nAccount: other")),
        ("folder", json!(format!("/{}", "ы".repeat(512)))),
        ("account", json!("-other")),
        ("account", json!("abc\u{202e}def")),
        ("account", json!("ы".repeat(65))),
        ("account", json!(" ")),
        ("tag", json!(format!("service-{OTHER}"))),
        ("tag", json!(format!("service-{}", TOKEN.to_uppercase()))),
        ("directory", json!([1, 2, null])),
        ("directory", json!({"device":1,"inode":2})),
        ("directory", json!({"device":1,"inode":-1,"birth":null})),
        (
            "directory",
            json!({"device":1,"inode":2,"birth":[0,1_000_000_000]}),
        ),
        (
            "directory",
            json!({"device":1,"inode":2,"birth":null,"path":"/other"}),
        ),
        ("message", json!("send instead")),
    ] {
        let mut item = starter();
        item["pending"]["start"][field] = bad;
        assert!(list(&item).is_err(), "{field}");
    }
    let mut item = starter();
    item["pending"]["start"]["directory"]["birth"] = Value::Null;
    assert!(list(&item).is_ok());
    item["pending"]["start"] = json!([
        "/work", "account", format!("service-{TOKEN}"),
        {"device":1,"inode":2,"birth":null}
    ]);
    assert!(list(&item).is_err());
    item["pending"]["start"] = Value::Null;
    assert!(list(&item).is_err());
}

#[test]
fn only_a_successful_start_receipt_can_name_a_session_and_sends_keep_their_shape() {
    let mut source = entry();
    source["pending"] = Value::Null;
    for receipt in [
        json!({"token":TOKEN,"outcome":"accepted"}),
        json!({"token":TOKEN,"outcome":"accepted","start":true}),
        json!({"token":TOKEN,"outcome":"accepted","start":true,"session":"codex/example/new"}),
        json!({"token":TOKEN,"outcome":"refused","start":true}),
        json!({"token":TOKEN,"outcome":"unknown","start":true}),
    ] {
        source["last"] = receipt;
        assert_eq!(
            serde_json::to_value(list(&source).unwrap()).unwrap()["entries"][0],
            source
        );
    }
    for receipt in [
        json!({"token":TOKEN,"outcome":"accepted","session":"codex/example/new"}),
        json!({"token":TOKEN,"outcome":"accepted","start":false}),
        json!({"token":TOKEN,"outcome":"accepted","start":null}),
        json!({"token":TOKEN,"outcome":"accepted","start":true,"session":"codex/../new"}),
        json!({"token":TOKEN,"outcome":"accepted","start":true,"session":"codex/example\nnew"}),
        json!({"token":TOKEN,"outcome":"refused","start":true,"session":"codex/example/new"}),
        json!({"token":TOKEN,"outcome":"unknown","start":true,"session":"codex/example/new"}),
    ] {
        source["last"] = receipt;
        assert!(list(&source).is_err(), "{}", source["last"]);
    }
}

#[test]
fn follow_reviews_both_exact_sessions_and_never_retries_an_unknown_result() {
    for status in ["idle", "busy", "offline"] {
        let mut source = ready();
        source["status"] = json!(status);
        let created = &source["follow"]["target"];
        let mut calls = vec![];
        let confirmed = std::cell::Cell::new(false);
        let result = execute(
            follow(),
            |wire| {
                let call = invocation(&wire)?;
                assert_eq!(call.timeout, Duration::from_secs(12));
                calls.push(wire);
                if calls.len() == 1 {
                    return list(&source);
                }
                assert!(confirmed.get());
                if status == "offline" {
                    Err("unknown")
                } else {
                    list(&active())
                }
            },
            |entry, review| {
                assert!(matches!(review, Review::Follow(_)));
                let dialog = dialog_body(entry, review);
                for target in [&source["target"], created] {
                    for field in ["name", "sessionId", "runId", "conversationId"] {
                        assert!(dialog.contains(target[field].as_str().unwrap()));
                    }
                }
                for text in [
                    "ember.review",
                    &"f".repeat(64),
                    "Only the new session’s status",
                    "cannot send messages, control sessions or start more sessions",
                    "Neither session will be stopped",
                    "cannot be undone",
                ] {
                    assert!(dialog.contains(text), "{dialog}");
                }
                confirmed.set(true);
                Ok(true)
            },
        );
        assert_eq!(result.err(), (status == "offline").then_some("unknown"));
        assert_eq!(
            calls,
            [
                json!({"op":"list"}),
                json!({"op":"follow","pin":pin(),"review":{
                    "id":source["id"],"sha256":source["sha256"],"target":source["target"],
                    "token":TOKEN,"created":created
                }})
            ]
        );
    }
}

#[test]
fn a_message_grant_is_bound_to_the_switch_and_sending_requires_a_separate_exact_review() {
    let mut source = ready();
    source["follow"]["message"] = json!(true);
    let mut switched = active();
    switched["follow"]["message"] = json!(true);
    let mut calls = Vec::new();
    execute(
        follow(),
        |wire| {
            calls.push(wire);
            list(if calls.len() == 1 { &source } else { &switched })
        },
        |entry, review| {
            assert!(matches!(review, Review::Follow(_)));
            let body = dialog_body(entry, review);
            assert!(body.contains("propose one message"));
            assert!(body.contains("requires your separate approval"));
            assert!(body.contains("cannot start more sessions"));
            assert!(!body.contains("cannot send messages"));
            Ok(true)
        },
    )
    .unwrap();
    assert_eq!(
        calls,
        [
            json!({"op":"list"}),
            json!({"op":"follow","pin":pin(),"review":{
                "id":source["id"],"sha256":source["sha256"],"target":source["target"],
                "token":TOKEN,"created":switched["target"],"message":true
            }})
        ]
    );

    switched["pending"] = json!({"token":OTHER,"text":MESSAGE});
    calls.clear();
    let request =
        serde_json::from_value(json!({"op":"approve","pin":pin(),"token":OTHER})).unwrap();
    let result = execute(
        request,
        |wire| {
            calls.push(wire);
            if calls.len() == 1 {
                list(&switched)
            } else {
                Err("unknown")
            }
        },
        |entry, review| {
            assert!(matches!(review, Review::Send(MESSAGE)));
            let body = dialog_body(entry, review);
            for field in ["name", "sessionId", "runId", "conversationId"] {
                assert!(body.contains(switched["target"][field].as_str().unwrap()));
                assert!(!body.contains(source["target"][field].as_str().unwrap()));
            }
            assert!(body.ends_with(&MESSAGE.replace('%', "%%")));
            Ok(true)
        },
    );
    assert_eq!(result.err(), Some("unknown"));
    assert_eq!(
        calls,
        [
            json!({"op":"list"}),
            json!({"op":"approve","pin":pin(),"review":{
                "id":switched["id"],"sha256":switched["sha256"],"target":switched["target"],
                "token":OTHER,"text":MESSAGE
            }})
        ]
    );
}

#[test]
fn only_one_message_can_coexist_with_the_exact_followed_creation() {
    let mut item = active();
    item["follow"]["message"] = json!(true);
    item["last"]["worktree"] = json!({"folder":"/project-work-aaaaaaaa","branch":"work-aaaaaaaa"});
    let proposal = json!({"text":MESSAGE,"token":OTHER});
    let mut waiting = ready();
    waiting["follow"] = json!({"state":"waiting"});
    for mut candidate in [waiting, ready()] {
        candidate["follow"]["message"] = json!(true);
        assert!(list(&candidate).is_ok());
        candidate["pending"] = proposal.clone();
        assert!(list(&candidate).is_err());
    }
    for invalid in [Value::Null, json!(false), json!("true"), json!(1)] {
        let mut malformed = item.clone();
        malformed["follow"]["message"] = invalid;
        assert!(list(&malformed).is_err());
    }
    item["pending"] = starter()["pending"].clone();
    item["pending"]["token"] = json!(OTHER);
    item["pending"]["start"]["tag"] = json!(format!("service-{OTHER}"));
    assert!(list(&item).is_err());
    item["pending"] = entry()["pending"].clone();
    assert!(list(&item).is_err());
    item["pending"] = proposal.clone();
    assert!(list(&item).is_ok());
    item["admitted"] = json!(true);
    assert!(list(&item).is_ok());
    item["admitted"] = json!(false);
    item["pending"] = Value::Null;
    item["follow"]["creation"] = item["last"].take();
    assert!(list(&item).is_err());
    for outcome in ["accepted", "refused", "unknown"] {
        item["last"] = json!({"token":OTHER,"outcome":outcome});
        assert_eq!(
            serde_json::to_value(list(&item).unwrap()).unwrap()["entries"][0],
            item
        );
    }
    for (field, value) in [
        (
            "/pending",
            json!({"token":uuid::Uuid::from_u128(42).to_string(),"text":"again"}),
        ),
        ("/last/token", json!(TOKEN)),
        ("/last", ready()["last"].clone()),
        ("/follow/creation", Value::Null),
        (
            "/follow/creation",
            json!([TOKEN, "accepted", true, item["target"]["name"]]),
        ),
        ("/follow/creation/token", json!(OTHER)),
        ("/follow/creation/outcome", json!("unknown")),
        ("/follow/creation/session", json!("codex/example/other")),
        ("/follow/creation/worktree/branch", json!("work-bbbbbbbb")),
    ] {
        let mut invalid = item.clone();
        *invalid.pointer_mut(field).unwrap() = value;
        assert!(list(&invalid).is_err(), "{field}");
    }
    let mut revoked = item.clone();
    revoked["enabled"] = json!(false);
    revoked["status"] = json!("fault");
    assert_eq!(
        serde_json::to_value(list(&revoked).unwrap()).unwrap()["entries"][0],
        revoked
    );
    revoked["last"] = revoked["follow"]
        .as_object_mut()
        .unwrap()
        .remove("creation")
        .unwrap();
    assert!(list(&revoked).is_err());
    item["follow"].as_object_mut().unwrap().remove("message");
    assert!(list(&item).is_err());
}

#[test]
fn stale_inactive_or_already_switched_follow_never_offers_confirmation() {
    let mut waiting = ready();
    waiting["follow"] = json!({"state":"waiting"});
    let mut replaced = ready();
    replaced["pin"]["revision"] = json!(5);
    let mut no_follow = ready();
    no_follow.as_object_mut().unwrap().remove("follow");
    let old = serde_json::from_value(json!({"op":"follow","pin":pin(),"token":OTHER})).unwrap();
    let mut requests = vec![
        (follow(), waiting),
        (follow(), active()),
        (follow(), replaced),
        (follow(), no_follow),
        (follow(), starter()),
        (start(), ready()),
        (approval(), ready()),
        (old, ready()),
    ];
    for status in ["waiting", "paused", "fault"] {
        let mut item = ready();
        item["status"] = json!(status);
        requests.push((follow(), item));
        let mut switched = active();
        switched["status"] = json!(status);
        requests.push((follow(), switched));
    }
    for (request, source) in requests {
        let result = execute(
            request,
            |wire| {
                assert_eq!(wire, json!({"op":"list"}));
                list(&source)
            },
            |_, _| panic!("stale or crossed operation"),
        );
        assert_eq!(result.err(), Some("stale"), "{source}");
    }
}

#[test]
fn cancelled_follow_and_a_host_loss_during_review_do_not_switch_sessions() {
    for accepted in [false, true] {
        let allowed = std::cell::Cell::new(true);
        let result = execute(
            follow(),
            |wire| {
                assert_eq!(wire, json!({"op":"list"}));
                list(&ready())
            },
            |_, review| {
                guarded_confirmation(
                    review,
                    || allowed.get(),
                    || {
                        allowed.set(false);
                        Ok(accepted)
                    },
                )
            },
        );
        assert_eq!(
            result.err(),
            Some(if accepted { "stale" } else { "cancelled" })
        );
    }
}

#[test]
fn follow_requires_one_exact_launch_receipt_and_distinct_live_identities() {
    for (field, value) in [
        ("/last", Value::Null),
        ("/last/token", json!(OTHER)),
        ("/last/session", json!("codex/example/elsewhere")),
        ("/last/outcome", json!("unknown")),
        ("/last/start", json!(false)),
        ("/pending", entry()["pending"].clone()),
        ("/admitted", json!(true)),
        ("/target/name", json!("other/example/work")),
        ("/follow", Value::Null),
        ("/follow", json!({"state":"ready"})),
        ("/follow", json!({"state":"active"})),
        ("/follow", json!({"state":"other"})),
        ("/follow/state", json!("waiting")),
        ("/follow/target", json!(["name", TOKEN, TOKEN, TOKEN])),
        ("/follow/target/name", json!("codex/example/another")),
        (
            "/follow/target/sessionId",
            entry()["target"]["sessionId"].clone(),
        ),
        ("/follow/target/runId", entry()["target"]["runId"].clone()),
        (
            "/follow/target/conversationId",
            entry()["target"]["conversationId"].clone(),
        ),
        ("/follow/target/sessionId", json!(TOKEN.to_uppercase())),
        ("/follow/target/runId", json!("bad")),
        (
            "/follow/target/conversationId",
            json!(uuid::Uuid::nil().to_string()),
        ),
    ] {
        let mut item = ready();
        *item.pointer_mut(field).unwrap() = value;
        assert!(list(&item).is_err(), "{field}");
    }
    let mut item = active();
    item["follow"]["target"] = ready()["follow"]["target"].clone();
    assert!(list(&item).is_err());
    let mut item = ready();
    item["enabled"] = json!(false);
    item["status"] = json!("fault");
    assert!(list(&item).is_err());
}

#[test]
fn a_replaced_disabled_unsettled_or_unavailable_proposal_never_offers_confirmation() {
    for (field, value) in [
        ("pin", json!({"generation":TOKEN,"revision":4})),
        (
            "pin",
            json!({"generation":pin()["generation"],"revision":5}),
        ),
        ("pending", json!({"token":OTHER,"text":MESSAGE})),
        ("pending", Value::Null),
        ("admitted", json!(true)),
        ("last", json!({"token":OTHER,"outcome":"unknown"})),
        ("last", json!({"token":TOKEN,"outcome":"accepted"})),
        ("status", json!("busy")),
        ("status", json!("waiting")),
        ("status", json!("offline")),
        ("status", json!("paused")),
        ("status", json!("fault")),
        ("enabled", json!(false)),
    ] {
        let mut item = entry();
        item[field] = value;
        if item["enabled"] == false {
            item["status"] = json!("fault");
            item["pending"] = Value::Null;
        }
        let result = execute(
            approval(),
            |req| {
                assert_eq!(req, json!({"op":"list"}));
                list(&item)
            },
            |_, _| panic!("unexpected dialog"),
        );
        assert_eq!(result.err(), Some("stale"));
    }
}

#[test]
fn native_recovery_or_a_mode_change_can_veto_approval_but_never_prevent_revoke() {
    for ready in [false, true] {
        let allowed = std::cell::Cell::new(ready);
        let shown = std::cell::Cell::new(false);
        let result = execute(
            approval(),
            |request| {
                assert_eq!(request, json!({"op":"list"}));
                list(&entry())
            },
            |_, message| {
                guarded_confirmation(
                    message,
                    || allowed.get(),
                    || {
                        shown.set(true);
                        allowed.set(false);
                        Ok(true)
                    },
                )
            },
        );
        assert_eq!(result.err(), Some("stale"));
        assert_eq!(shown.get(), ready);
    }
    assert_eq!(
        guarded_confirmation(Review::Send(MESSAGE), || true, || Ok(true)),
        Ok(true)
    );
    assert_eq!(
        guarded_confirmation(Review::Revoke, || false, || Ok(true)),
        Ok(true)
    );
    assert_eq!(
        guarded_confirmation(Review::Revoke, || false, || Ok(false)),
        Ok(false)
    );
}

#[test]
fn terminal_commands_and_messages_that_would_be_trimmed_are_never_confirmed() {
    for text in ["/help", "!example", " leading", "trailing "] {
        let mut item = entry();
        item["pending"]["text"] = json!(text);
        let result = execute(
            approval(),
            |req| {
                assert_eq!(req, json!({"op":"list"}));
                list(&item)
            },
            |_, _| panic!("unexpected dialog"),
        );
        assert_eq!(result.err(), Some("invalid"));
    }
}

#[test]
fn cancelling_either_dialog_never_sends_or_revokes() {
    let revoke = json!({"op":"revoke","pin":pin()});
    for request in [approval(), serde_json::from_value(revoke.clone()).unwrap()] {
        let result = execute(
            request,
            |req| {
                assert_eq!(req, json!({"op":"list"}));
                list(&entry())
            },
            |_, _| Ok(false),
        );
        assert_eq!(result.err(), Some("cancelled"));
    }
}

#[test]
fn timers_cannot_starve_revoke_and_reinstalls_never_inherit_it() {
    for (field, value) in [
        ("/pin/revision", json!(5)),
        ("/pin/revision", json!(3)),
        ("/pin/generation", json!(OTHER)),
        ("/id", json!("ember.another")),
        ("/sha256", json!("b".repeat(64))),
        ("/target/runId", json!(OTHER)),
    ] {
        let advancing = field == "/pin/revision" && value == 5;
        let mut current = entry();
        *current.pointer_mut(field).unwrap() = value;
        let mut calls = vec![];
        let result = execute(
            serde_json::from_value(json!({"op":"revoke","pin":pin()})).unwrap(),
            |req| {
                calls.push(req);
                if calls.len() == 1 {
                    list(&entry())
                } else {
                    list(&current)
                }
            },
            |_, message| {
                assert!(matches!(message, Review::Revoke));
                Ok(true)
            },
        );
        let read = json!({"op":"list"});
        if advancing {
            assert!(result.is_ok());
            assert_eq!(
                calls,
                [
                    read.clone(),
                    read,
                    json!({"op":"revoke","pin":current["pin"]})
                ]
            );
        } else {
            assert_eq!(result.err(), Some("stale"));
            assert_eq!(calls, [read.clone(), read]);
        }
    }
}

#[test]
fn malformed_or_ambiguous_cli_data_cannot_supply_native_consent() {
    for (field, value) in [
        ("/pending/text", json!("A\nnew line")),
        ("/pending/text", json!("ы".repeat(257))),
        ("/target/name", json!("name\u{202e}reversed")),
        ("/target/sessionId", json!(TOKEN.to_uppercase())),
        ("/target/runId", json!("not a run")),
        (
            "/target/conversationId",
            json!(uuid::Uuid::nil().to_string()),
        ),
        ("/id", json!("zerus.role")),
        ("/sha256", json!("F".repeat(64))),
        ("/tab/actions/0/id", json!(0)),
    ] {
        let mut item = entry();
        *item.pointer_mut(field).unwrap() = value;
        assert!(list(&item).is_err(), "{field}");
    }
    let mut item = entry();
    item["page"]["html"] = json!("<b>test</b>");
    assert!(list(&item).is_err());
    let mut entries = vec![entry(), entry()];
    let read = |items: &[Value]| reply(&serde_json::to_vec(&json!({"entries":items})).unwrap());
    assert!(read(&entries).is_err());
    entries.resize(5, entry());
    for (i, item) in entries.iter_mut().enumerate() {
        item["pin"]["generation"] = json!(uuid::Uuid::from_u128((i + 1) as u128).to_string());
    }
    assert_eq!(read(&entries[..4]).unwrap().entries.len(), 4);
    assert!(read(&entries).is_err());
}

#[cfg(unix)]
#[test]
fn only_native_profile_paths_and_a_fixed_search_path_reach_the_child() {
    let profile = |key: &str| match key {
        "HOME" => Some(OsString::from("/home/example")),
        "HGS_STATE_DIR" => Some("/srv/state".into()),
        "HGS_CONFIG_DIR" => Some("/srv/config".into()),
        "XDG_STATE_HOME" => Some("/srv/xdg".into()),
        "TMUX_TMPDIR" => Some("/srv/socket".into()),
        "PATH" | "TMUX" | "LD_PRELOAD" => Some("/not/forwarded".into()),
        _ => None,
    };
    let env = environment(profile).unwrap();
    assert_eq!(env.len(), 6);
    assert!(env.contains(&("PATH", SEARCH_PATH.to_owned())));
    for key in [
        "HOME",
        "HGS_STATE_DIR",
        "HGS_CONFIG_DIR",
        "XDG_STATE_HOME",
        "TMUX_TMPDIR",
    ] {
        assert!(env.contains(&(key, profile(key).unwrap().into_string().unwrap())));
        assert!(environment(|k| if k == key {
            Some("relative".into())
        } else {
            profile(k)
        })
        .is_err());
    }
    for key in [
        "HGS_SESSION",
        "HGS_SESSION_ID",
        "HGS_RUN_ID",
        "HGS_AGENT",
        "ZERUS_CLIENT_REPLAY",
        "ZERUS_CLIENT_HGS",
    ] {
        assert!(environment(|k| if k == key {
            Some("/tmp/example".into())
        } else {
            profile(k)
        })
        .is_err());
    }
    assert!(environment(|_| None).is_err());
}

#[test]
fn the_reply_grant_and_exact_request_command_are_reviewed_together() {
    let mut source = entry();
    source["reply"] = json!(true);
    let text = format!("{MESSAGE} Reply using hgs extension resident reply {TOKEN} CODE");
    source["pending"]["text"] = json!(text);
    let mut sent = vec![];
    execute(approval(), |wire| {
        sent.push(wire);
        list(&source)
    }, |service, review| {
        let body = dialog_body(service, review);
        assert!(body.ends_with(&text.replace('%', "%%")));
        assert!(body.contains(&crate::native_text::render(&text!("The recipient can return one numeric code to this extension. No conversation text is shared."))));
        Ok(true)
    }).unwrap();
    assert_eq!(sent[1]["review"]["reply"], true);
    assert_eq!(sent[1]["review"]["text"], text);
    assert!(sent[1]["review"].get("secondary").is_none());
    assert!(sent[1]["review"].get("recipient").is_none());
    for invalid in [Value::Null, json!(false), json!(1)] {
        let mut bad = source.clone();
        bad["reply"] = invalid;
        assert!(list(&bad).is_err());
    }
    source["pending"]["text"] = json!(text.replace(TOKEN, "other"));
    assert!(list(&source).is_err());
    source["pending"] = Value::Null;
    source["replyCode"] = json!(2);
    assert!(list(&source).is_err());
    source["last"] = json!({"token":TOKEN,"outcome":"accepted"});
    for code in [1, 65535] {
        source["replyCode"] = json!(code);
        assert_eq!(
            serde_json::to_value(list(&source).unwrap()).unwrap()["entries"][0]["replyCode"],
            code
        );
    }
    for bad in [Value::Null, json!(0), json!(65536), json!("1")] {
        source["replyCode"] = bad;
        assert!(list(&source).is_err());
    }
    source["replyCode"] = json!(1);
    source["last"]["outcome"] = json!("unknown");
    assert!(list(&source).is_err());
    source["last"]["outcome"] = json!("accepted");
    source.as_object_mut().unwrap().remove("reply");
    assert!(list(&source).is_err());
}

fn dual(recipient: &str) -> Value {
    let mut source = entry();
    source["reply"] = json!(true);
    source["secondary"] = observation(1);
    source["pending"]["recipient"] = json!(recipient);
    source["pending"]["text"] = json!(format!(
        "{MESSAGE} Reply using hgs extension resident reply {TOKEN} CODE"
    ));
    source
}

fn snapshot_request() -> Request {
    serde_json::from_value(json!({"op":"snapshot","pin":pin(),"token":TOKEN})).unwrap()
}

#[test]
fn snapshots_cannot_take_a_path_body_destination_or_authority_from_the_webview() {
    for (field, value) in [
        ("pin", json!([TOKEN, 4])),
        ("path", json!("/tmp/unreviewed.txt")),
        ("text", json!("unreviewed")),
        (
            "document",
            json!({"text":"unreviewed","sha256":"a".repeat(64)}),
        ),
        ("recipient", json!("secondary")),
        ("review", json!({})),
        ("confirmed", json!(true)),
    ] {
        let mut req = json!({"op":"snapshot","pin":pin(),"token":TOKEN});
        req[field] = value;
        assert!(serde_json::from_value::<Request>(req).is_err());
    }

    let mut source = dual("secondary");
    for bad in [Value::Null, json!(false), json!("yes")] {
        source["snapshot"] = bad;
        assert!(list(&source).is_err());
    }
    let mut ungranted = entry();
    ungranted["snapshot"] = json!(true);
    assert!(list(&ungranted).is_err());
    source["snapshot"] = json!(true);
    let digest = "a".repeat(64);
    source["last"] =
        json!({"outcome":"accepted","token":OTHER,"recipient":"primary","snapshotSha256":digest});
    assert_eq!(json!(list(&source).unwrap())["entries"][0], source);
    for bad in [
        json!("A".repeat(64)),
        json!("b".repeat(63)),
        json!(1),
        Value::Null,
    ] {
        let mut invalid = source.clone();
        invalid["last"]["snapshotSha256"] = bad;
        assert!(list(&invalid).is_err());
    }
    for outcome in ["refused", "unknown"] {
        let mut invalid = source.clone();
        invalid["last"]["outcome"] = json!(outcome);
        assert!(list(&invalid).is_err());
    }
    source.as_object_mut().unwrap().remove("snapshot");
    assert!(list(&source).is_err());
}

#[test]
fn snapshots_require_fresh_grants_and_idle_recipients_before_picking() {
    for (field, value) in [
        ("/admitted", json!(true)),
        ("/pin/revision", json!(5)),
        ("/pending/token", json!(OTHER)),
        ("/status", json!("busy")),
        ("/secondary/status", json!("offline")),
    ] {
        let mut source = dual("secondary");
        source["snapshot"] = json!(true);
        *source.pointer_mut(field).unwrap() = value;
        if field == "/pending/token" {
            source["pending"]["text"] = json!(format!(
                "{MESSAGE} Reply using hgs extension resident reply {OTHER} CODE"
            ));
        }
        let result = execute(snapshot_request(), |_| list(&source), |_, _| panic!());
        assert_eq!(result.err(), Some("stale"));
    }
    for source in [entry(), dual("primary"), starter(), working()] {
        let result = execute(snapshot_request(), |_| list(&source), |_, _| panic!());
        assert_eq!(result.err(), Some("stale"));
    }
    let mut source = dual("primary");
    source["snapshot"] = json!(true);
    let result = execute_with_picker(
        snapshot_request(),
        |req| {
            assert_eq!(req, json!({"op":"list"}));
            list(&source)
        },
        || Err("cancelled"),
        |_, _| panic!(),
    );
    assert_eq!(result.err(), Some("cancelled"));
}

#[cfg(target_os = "linux")]
#[test]
fn native_snapshot_previews_the_literal_wire_body_and_only_the_chosen_recipient_once() {
    use crate::native_text::render;
    use zerus_client_core::send::snapshot::Document;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("never-disclose-me.txt");
    let contents = "North 18\r\nSouth 42\nTotal 60\t100% <ok>";
    std::fs::write(&path, contents).unwrap();
    let document = Document::new(contents.to_string()).unwrap();

    for role in ["primary", "secondary", "single"] {
        let mut source = dual(role);
        source["snapshot"] = json!(true);
        if role == "single" {
            source.as_object_mut().unwrap().remove("secondary");
            source["pending"]
                .as_object_mut()
                .unwrap()
                .remove("recipient");
        }
        let mut regular = Value::Null;
        execute(
            approval(),
            |wire| {
                regular = wire;
                list(&source)
            },
            |_, review| Ok(matches!(review, Review::Send(_))),
        )
        .unwrap();
        assert_eq!(regular["op"], "approve");
        assert!(regular.get("document").is_none());
        let mut calls = vec![];
        let result = execute_with_picker(
            snapshot_request(),
            |wire| {
                calls.push(wire);
                if calls.len() == 1 {
                    list(&source)
                } else {
                    Err("unknown")
                }
            },
            || snapshot::Selection::read(path.clone()),
            |service, review| {
                let expected = document
                    .message(source["pending"]["text"].as_str().unwrap())
                    .unwrap();
                assert!(
                    matches!(review, Review::Snapshot(message, doc) if message == expected && doc.text == contents)
                );
                let body = dialog_body(service, review);
                assert!(body.contains(&expected));
                assert!(!body.contains("never-disclose-me"));
                let target = if role == "secondary" {
                    &source["secondary"]["target"]
                } else {
                    &source["target"]
                };
                let first = body
                    .split(&render(&text!("Other session (no message)")))
                    .next()
                    .unwrap();
                assert!(first.contains(&render(&text!("Recipient"))));
                for field in ["name", "runId", "conversationId", "sessionId"] {
                    assert!(first.contains(target[field].as_str().unwrap()));
                }
                Ok(true)
            },
        );
        assert_eq!(result.err(), Some("unknown"));
        assert_eq!(
            calls,
            [
                json!({"op":"list"}),
                json!({"op":"snapshot","pin":pin(),"review":regular["review"],"document":document})
            ]
        );
        assert!(!json!(list(&source).unwrap())
            .to_string()
            .contains("Total 60"));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn decline_or_a_replaced_or_changed_file_never_submits_a_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("note");
    let mut source = dual("secondary");
    source["snapshot"] = json!(true);
    for change in ["decline", "replace", "edit", "remove"] {
        std::fs::write(&path, "original").unwrap();
        let result = execute_with_picker(
            snapshot_request(),
            |req| {
                assert_eq!(req, json!({"op":"list"}));
                list(&source)
            },
            || snapshot::Selection::read(path.clone()),
            |_, _| {
                match change {
                    "decline" => return Ok(false),
                    "replace" => {
                        std::fs::rename(&path, temp.path().join("old")).unwrap();
                        std::fs::write(&path, "original").unwrap();
                    }
                    "edit" => std::fs::write(&path, "modified").unwrap(),
                    _ => std::fs::remove_file(&path).unwrap(),
                }
                Ok(true)
            },
        );
        assert_eq!(
            result.err(),
            Some(if change == "decline" {
                "cancelled"
            } else {
                "document"
            })
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn snapshot_reader_accepts_only_small_regular_utf8_files_without_links() {
    use std::os::unix::fs::symlink;
    use zerus_client_core::send::snapshot::MAX_BYTES;
    let dir = tempfile::tempdir().unwrap();
    let read = |name| snapshot::Selection::read(dir.path().join(name))?.document();
    let path = dir.path().join("note");
    for bytes in [vec![], vec![0xff], vec![b'a', 0], vec![b'a'; MAX_BYTES + 1]] {
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(read("note").err(), Some("document"));
    }
    std::fs::write(&path, vec![b'a'; MAX_BYTES]).unwrap();
    assert_eq!(read("note").unwrap().text.len(), MAX_BYTES);
    symlink(&path, dir.path().join("link")).unwrap();
    symlink(dir.path(), dir.path().join("parent")).unwrap();
    assert!(std::process::Command::new("mkfifo")
        .arg(dir.path().join("fifo"))
        .status()
        .unwrap()
        .success());
    for name in ["link", "parent/note", ".", "fifo", "/dev/null"] {
        assert_eq!(read(name).err(), Some("document"));
    }
}

#[test]
fn dual_review_displays_the_chosen_recipient_first_and_preserves_wire_order() {
    use crate::native_text::render;
    for role in ["primary", "secondary"] {
        let mut source = dual(role);
        let mut expected = json!({
            "id":source["id"], "sha256":source["sha256"], "reply":true,
            "target":source["target"], "secondary":source["secondary"]["target"],
            "text":source["pending"]["text"], "token":TOKEN, "recipient":role
        });
        if role == "secondary" {
            source["watch"] = json!([observation(3), observation(2)]);
            source["watch"][1]["status"] = json!("busy");
            expected["watch"] = json!([observation(3)["target"], observation(2)["target"]]);
            source["last"] = json!({"token":OTHER,"outcome":"accepted","recipient":"primary"});
            source["replyCode"] = json!(1);
        }
        assert_eq!(json!(list(&source).unwrap())["entries"][0], source);
        let mut calls = vec![];
        execute(
            approval(),
            |wire| {
                calls.push(wire);
                list(&source)
            },
            |service, review| {
                assert!(matches!(review, Review::Send(_)));
                let body = dialog_body(service, review);
                let (to, context) = if role == "primary" {
                    (&expected["target"], &expected["secondary"])
                } else {
                    (&expected["secondary"], &expected["target"])
                };
                let (first, rest) = body
                    .split_once(&render(&text!("Other session (no message)")))
                    .unwrap();
                assert!(first.contains(&render(&text!("Recipient"))));
                for key in ["name", "sessionId", "runId", "conversationId"] {
                    assert!(first.contains(to[key].as_str().unwrap()));
                    assert!(!first.contains(context[key].as_str().unwrap()));
                    assert!(rest.contains(context[key].as_str().unwrap()));
                }
                if role == "secondary" {
                    let (_, observers) = rest.split_once(&render(&text!("Status only"))).unwrap();
                    assert!(observers.contains("watch-3"));
                    assert!(observers.contains("watch-2"));
                    assert!(!observers.contains(context["name"].as_str().unwrap()));
                }
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(
            calls,
            [
                json!({"op":"list"}),
                json!({"op":"approve","pin":pin(),"review":expected})
            ]
        );
    }
}

#[test]
fn dual_requires_two_idle_sessions_and_all_observers_online_before_confirmation() {
    for role in ["primary", "secondary"] {
        for (path, status) in [
            ("/status", "busy"),
            ("/status", "offline"),
            ("/secondary/status", "busy"),
            ("/secondary/status", "offline"),
            ("/watch/0/status", "offline"),
        ] {
            let mut item = dual(role);
            item["watch"] = json!([observation(2)]);
            *item.pointer_mut(path).unwrap() = json!(status);
            let result = execute(
                approval(),
                |wire| {
                    assert_eq!(wire, json!({"op":"list"}));
                    list(&item)
                },
                |_, _| panic!("unavailable recipient or observer"),
            );
            assert_eq!(result.err(), Some("stale"));
        }
    }
}

#[test]
fn recipient_is_mandatory_only_for_dual_proposals_and_receipts() {
    let mut source = dual("secondary");
    source["last"] = json!({"token":OTHER,"outcome":"accepted","recipient":"primary"});
    for key in ["last", "pending"] {
        let mut bad = source.clone();
        bad[key].as_object_mut().unwrap().remove("recipient");
        assert!(list(&bad).is_err());
        for wrong in [
            Value::Null,
            json!(1),
            json!("Primary"),
            json!("watch"),
            json!({"primary":null}),
        ] {
            bad[key]["recipient"] = wrong;
            assert!(list(&bad).is_err());
        }
        let mut single = source.clone();
        single.as_object_mut().unwrap().remove("secondary");
        single[key].as_object_mut().unwrap().remove("recipient");
        assert!(list(&single).is_err());
    }
    for key in ["reply", "secondary"] {
        let mut bad = source.clone();
        bad.as_object_mut().unwrap().remove(key);
        assert!(list(&bad).is_err());
    }
    let mut single = active();
    single["follow"]["message"] = json!(true);
    single["follow"]["creation"] = single["last"].take();
    single["last"] = json!({"token":OTHER,"outcome":"accepted"});
    assert!(list(&single).is_ok());
    single["follow"]["creation"]["recipient"] = json!("primary");
    assert!(list(&single).is_err());
}

#[test]
fn secondary_is_distinct_from_the_primary_and_every_read_only_observation() {
    let mut item = dual("primary");
    item["watch"] = json!([observation(2), observation(3)]);
    for other in [&item["target"], &item["watch"][1]["target"]] {
        for key in ["name", "sessionId", "runId", "conversationId"] {
            let mut bad = item.clone();
            bad["secondary"]["target"][key] = other[key].clone();
            assert!(list(&bad).is_err());
        }
    }
    for wrong in [
        Value::Null,
        json!([observation(1)["target"], "idle"]),
        json!({"target":observation(1)["target"],"status":"waiting"}),
        json!({"target":observation(1)["target"],"status":"idle","send":true}),
    ] {
        let mut bad = item.clone();
        bad["secondary"] = wrong;
        assert!(list(&bad).is_err());
    }
    for path in [
        "/target/name",
        "/secondary/target/name",
        "/watch/0/target/name",
    ] {
        let mut bad = item.clone();
        *bad.pointer_mut(path).unwrap() = json!("claude/example/work");
        assert!(list(&bad).is_err());
    }
    item["watch"] = json!([observation(2), observation(3), observation(4)]);
    assert!(list(&item).is_err());
}

#[test]
fn changing_the_second_destination_during_revocation_invalidates_consent() {
    let source = dual("secondary");
    let mut current = source.clone();
    current["pin"]["revision"] = json!(5);
    current["secondary"]["target"]["runId"] = json!(OTHER);
    let mut reads = 0;
    let result = execute(
        serde_json::from_value(json!({"op":"revoke","pin":pin()})).unwrap(),
        |wire| {
            assert_eq!(wire, json!({"op":"list"}));
            reads += 1;
            list(if reads == 1 { &source } else { &current })
        },
        |service, review| {
            let body = dialog_body(service, review);
            assert!(body.contains(&crate::native_text::render(&text!("Second session"))));
            assert!(body.contains("codex/example/watch-1"));
            assert!(body.contains("codex/example/work"));
            Ok(true)
        },
    );
    assert_eq!(result.err(), Some("stale"));
    assert_eq!(reads, 2);
}
