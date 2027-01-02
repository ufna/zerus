use super::*;
use std::os::unix::fs::symlink;

#[test]
fn staged_operator_contains_only_the_installed_runtime() {
    let home = tempfile::tempdir().unwrap();
    stage_operator(home.path()).unwrap();
    let mut files: Vec<_> = fs::read_dir(home.path().join("provider_lab"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            "__init__.py",
            "channel.py",
            "checkpoint.py",
            "desktop.py",
            #[cfg(target_os = "macos")]
            "mac_worker.py",
            "protocol.py",
            "session_desktop.py",
            "session_events.py",
            "session_host.py",
            "session_renewal.py",
            "session_update.py",
            "session_views.py",
            "views.py",
        ]
    );
}

#[test]
fn loss_of_a_management_reply_requires_reloading_the_registry() {
    let response = |bytes: &[u8]| {
        Some(Exit::Code {
            code: 0,
            stdout: bytes.to_vec(),
            stderr: String::new(),
        })
    };
    for op in ["add", "enable", "renew", "disable", "remove"] {
        let req = json!({"op":op});
        assert_eq!(result(&req, None), Err("unknown"));
        assert_eq!(result(&req, response(b"{")), Err("unknown"));
        assert_eq!(
            result(&req, response(br#"{"error":"stale"}"#)),
            Err("stale")
        );
    }
    assert_eq!(result(&json!({"op":"list"}), None), Err(UNAVAILABLE));
}

#[test]
fn only_the_embedded_membership_read_negotiates_notices() {
    let groups = json!({"op":"groups","provider":"example.forecast"});
    assert_eq!(
        display_request(groups),
        json!({"op":"display","request":{"op":"groups","provider":"example.forecast","notices":"1"}})
    );
    for request in [
        json!({"op":"list"}),
        json!({"op":"view","surface":"page","selection":null,"provider":"example.forecast"}),
        json!({"op":"command","id":"groups","token":"a".repeat(32),"provider":"example.forecast"}),
    ] {
        assert_eq!(
            display_request(request.clone()),
            json!({"op":"display","request":request})
        );
    }
}

#[test]
fn no_paths_programs_or_approval_bits_from_the_renderer() {
    let generation = "c".repeat(32);
    let valid = json!({"op":"enable","id":"example.focus-queue","generation":generation});
    assert_eq!(validate(&valid), Ok("enable"));
    let renew = json!({"op":"renew","id":"example.focus-queue","generation":generation});
    assert_eq!(validate(&renew), Ok("renew"));
    for mut request in [valid.clone(), renew.clone()] {
        for value in [json!("512"), json!(512)] {
            request["operationLimit"] = value;
            assert_eq!(validate(&request), Err("invalid"));
        }
    }
    for (field, value) in [
        ("targets", json!([{"agent":"codex","computer":""}])),
        ("scope", json!({})),
        ("approved", json!(true)),
        ("digest", json!("b".repeat(64))),
        ("resultTextBytes", json!("384")),
        ("limit", json!(128)),
        ("previous", json!(1800000001)),
        ("expires", json!(1800000002)),
        ("renewUntil", json!(1800000003)),
    ] {
        let mut extra = renew.clone();
        extra[field] = value;
        assert_eq!(validate(&extra), Err("invalid"));
    }
    assert_eq!(validate(&json!({"op":"add"})), Ok("add"));
    for forged in [
        json!({"op":"enable","id":"example.focus-queue","generation":generation,"resultTextBytes":"384"}),
        json!({"op":"enable","id":"example.focus-queue","generation":generation,"resultTextBytes":384}),
        json!({"op":"list","path":"/tmp/input"}),
        json!({"op":"add","source":"# choose this"}),
        json!({"op":"probe"}),
        json!({"op":"display","request":{"op":"list"}}),
        json!({"op":"remove","id":"example.focus-queue"}),
        json!({"op":"enable","id":"example.focus-queue","generation":"c"}),
        json!({"op":"enable","id":"bad\nid","generation":generation}),
        json!({"op":"enable","id":"example.focus-queue","generation":generation,"digest":"a".repeat(64)}),
    ] {
        assert_eq!(validate(&forged), Err("invalid"));
    }
    let list = json!({"providers":[{"id":"example.focus-queue","generation":generation,"digest":"b".repeat(64)}]});
    assert_eq!(pin(&list, &valid).unwrap(), "b".repeat(64));
    let twice = json!({"providers":[list["providers"][0],list["providers"][0]]});
    assert_eq!(pin(&twice, &renew), Err("stale"));
    let stale = json!({"op":"enable","id":"example.focus-queue","generation":"f".repeat(32)});
    assert_eq!(pin(&list, &stale), Err("stale"));
}

#[test]
fn picker_accepts_only_a_bounded_utf8_file() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("package.py");
    let link = root.path().join("link.py");
    let bytes = "a".repeat(MAX_SOURCE as usize);
    fs::write(&source, &bytes).unwrap();
    symlink(&source, &link).unwrap();
    assert_eq!(read(&source).unwrap(), bytes);
    assert_eq!(read(&link), Err("invalid"));
    fs::write(&source, [0xff]).unwrap();
    assert_eq!(read(&source), Err("invalid"));
    fs::write(&source, format!("{bytes}\n")).unwrap();
    assert_eq!(read(&source), Err("invalid"));
    assert_eq!(read(Path::new("other.py")), Err("invalid"));
}

#[test]
fn installer_accepts_a_full_session_file_with_json_escaping_but_keeps_display_limits() {
    if !program_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("providers");
    let owner = dir.path().join("unused");
    let add = |source: &str| exchange_with(&root, &json!({"op":"add","source":source}), &owner);
    let head = "# zerus-provider: {\"id\":\"example.full\",\"name\":\"Full\",\"api\":\"provider.session/1\",\"targets\":\"16\"}\n#";
    let source = format!("{head}{}", "\\".repeat(MAX_SOURCE as usize - head.len()));
    assert_eq!(add(&format!("{source}x")), Err("invalid"));
    let display = "# zerus-provider: {\"id\":\"example.small\",\"name\":\"Small\",\"api\":\"provider.view/1\"}\n#";
    assert_eq!(
        add(&format!("{display}{}", "x".repeat(65_536))),
        Err("invalid")
    );
    let result = add(&source).unwrap();
    assert_eq!(result["providers"][0]["session"]["targets"], 16);
    assert_eq!(result["providers"][0]["session"]["phase"], "ready");
}

#[test]
fn embedded_operator_loads_only_approved_bytes_and_fences_old_commands() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("fresh");
    let run = |req: Value| exchange(&root, &req);
    let show = |req: Value| run(json!({"op":"display","request":req}));
    let list = || show(json!({"op":"list"})).unwrap();
    if !program_available() {
        return;
    }
    assert_eq!(list(), json!({"providers":[]}));
    assert!(!root.exists());
    let source = include_str!("../../../../../examples/extensions/focus-queue.py");
    let id = "example.focus-queue";
    let add = json!({"op":"add","source":source});
    let installed = run(add.clone()).unwrap();
    let item = &installed["providers"][0];
    assert_eq!(item["enabled"], false);
    assert_eq!(list(), json!({"providers":[]}));
    assert_eq!(run(add), Err("duplicate"));
    let mut enable =
        json!({"op":"enable","id":id,"generation":item["generation"],"digest":"a".repeat(64)});
    assert!(run(enable.clone()).is_err());
    enable["digest"] = item["digest"].clone();
    if std::env::var("ZERUS_TEST_DESKTOP_PROVIDER").as_deref() != Ok("1") {
        return;
    }
    assert_eq!(run(json!({"op":"probe"})), Ok(Value::Bool(true)));
    let enabled = run(enable.clone()).unwrap();
    assert_eq!(run(enable.clone()), Err("stale"));
    assert_eq!(list(), json!({"providers":[id]}));
    let view = || show(json!({"op":"view","surface":"page","selection":null,"provider":id}));
    let first = view().unwrap();
    let action = |token: &Value| {
        show(json!({"op":"command","provider":id,"surface":"page",
        "selection":null,"id":"add","value":"Check a boundary","token":token}))
    };
    assert_eq!(action(&first["token"]).unwrap()["status"], "applied");
    assert_eq!(action(&first["token"]).unwrap()["status"], "stale");
    let second = view().unwrap();
    assert_eq!(second["view"]["rows"][1]["value"], "Check a boundary");
    let disabled =
        run(json!({"op":"disable","id":id,"generation":enabled["providers"][0]["generation"]}))
            .unwrap();
    assert!(view().is_err());
    enable["generation"] = disabled["providers"][0]["generation"].clone();
    let resumed = run(enable).unwrap();
    assert_eq!(action(&second["token"]).unwrap()["status"], "stale");
    assert_eq!(view().unwrap()["view"], second["view"]);
    let removed =
        run(json!({"op":"remove","id":id,"generation":resumed["providers"][0]["generation"]}))
            .unwrap();
    assert_eq!(removed, json!({"providers":[]}));
    assert!(view().is_err());
}

#[test]
fn desktop_delivers_a_full_document_to_one_offered_page_action() {
    if std::env::var("ZERUS_TEST_DESKTOP_PROVIDER").as_deref() != Ok("1") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("fresh");
    let run = |req: Value| exchange(&root, &req).unwrap();
    let source = r#"# zerus-provider: {"id":"example.notes","name":"Notes","api":"provider.view/1"}
API = {"view": 1, "command": 1, "outcome": 1, "input.document": 1}
def view(path, event):
    assert "input.document/1" in event["features"]
    action = dict(id="read", label="Read", input="Notes", document=dict(maxBytes=65536))
    return dict(title="Notes", revision=1, rows=[], actions=[action])
def command(path, event):
    assert "value" not in event and "documentMax" not in event
    assert event["document"] == '\r\n\t"' * 16384
    path.write_text(event["request"])
    return dict(status="applied")
def outcome(path, event):
    return dict(status="applied" if path.read_text()==event["request"] else "unknown")
"#;
    let add = run(json!({"op":"add","source":source}));
    let item = &add["providers"][0];
    let id = &item["id"];
    run(json!({"op":"enable","id":id,"generation":item["generation"],"digest":item["digest"]}));
    let view = run(display_request(json!({
        "op":"view","surface":"page","selection":null,"provider":id
    })));
    let command = display_request(json!({
        "op":"command","provider":id,"surface":"page","selection":null,
        "id":"read","token":view["token"],"document":"\r\n\t\"".repeat(16384)
    }));
    assert_eq!(run(command.clone())["status"], "applied");
    assert_eq!(run(command)["status"], "stale");
}

#[test]
fn session_installation_uses_native_scope_and_the_same_private_registry() {
    session_installation(false, 128, false);
    session_installation(true, 128, false);
    session_installation(true, 512, false);
    session_installation(true, 512, true);
}

fn session_installation(notes: bool, limit: u64, interrupt: bool) {
    if !program_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("providers");
    let owner = dir.path().join("fixture");
    let invoke = |req: Value| exchange_with(&root, &req, &owner);
    let source = include_str!("../../../../../examples/workroom/workroom.py");
    let mut header = String::from(r#""targets":"3""#);
    if notes {
        header.push_str(r#","resultTextBytes":"384""#);
    }
    if limit != 128 {
        header.push_str(&format!(r#","operationLimit":"{limit}""#));
    }
    if interrupt {
        header.push_str(r#","interrupt":"1""#);
    }
    let program = source.replacen(r#""targets":"3""#, &header, 1);
    let installed = invoke(json!({"op":"add","source":program})).unwrap();
    let row = &installed["providers"][0];
    assert_eq!(row["session"]["phase"], "ready");
    assert_eq!(row["session"]["targets"], 3);
    let id = &row["id"];
    let pin = json!({"op":"enable","id":id,"generation":row["generation"]});
    assert_eq!(validate(&pin), Ok("enable"));
    let mut approve = pin.clone();
    let selected = dir.path().canonicalize().unwrap();
    let info = selected.metadata().unwrap();
    approve["scope"] =
        json!({"folder":selected,"device":info.dev().to_string(),"inode":info.ino().to_string()});
    approve["digest"] = row["digest"].clone();
    if notes {
        assert_eq!(row["session"]["resultTextBytes"], 384);
        assert!(invoke(approve.clone()).is_err());
        approve["resultTextBytes"] = json!("384");
    } else {
        assert!(row["session"].get("resultTextBytes").is_none());
    }
    if limit != 128 {
        assert_eq!(row["session"]["operationLimit"], limit);
        assert_eq!(invoke(approve.clone()), Err("invalid"));
        approve["operationLimit"] = json!("128");
        assert_eq!(invoke(approve.clone()), Err("invalid"));
        approve["operationLimit"] = json!(limit.to_string());
    } else {
        assert!(row["session"].get("operationLimit").is_none());
    }
    if interrupt {
        assert_eq!(row["session"]["interrupt"], 1);
        assert_eq!(invoke(approve.clone()), Err("invalid"));
        approve["interrupt"] = json!("0");
        assert_eq!(invoke(approve.clone()), Err("invalid"));
        approve["interrupt"] = json!("1");
    } else {
        assert!(row["session"].get("interrupt").is_none());
        let mut extra = approve.clone();
        extra["interrupt"] = json!("1");
        assert_eq!(invoke(extra), Err("invalid"));
    }
    assert_eq!(validate(&approve), Err("invalid"));
    assert_eq!(
        validate(&json!({"op":"tick","id":id,"generation":row["generation"]})),
        Err("invalid")
    );
    assert_eq!(
        invoke(json!({"op":"display","request":{"op":"list"}})).unwrap(),
        json!({"providers":[]})
    );
    if std::env::var("ZERUS_TEST_DESKTOP_PROVIDER").as_deref() != Ok("1") {
        return;
    }
    fs::write(&owner, r#"#!/usr/bin/python3 -ISB
import json, sys
machine = '11111111-2222-4333-8444-555555555555'
if sys.argv[1:] == ['--expect-machine',machine,'version']:
    sys.exit(0)
assert sys.argv[1:3] == ['extension','provider']
op = sys.argv[3]
if op == 'access':
    print(json.dumps(dict(owner=machine)))
elif op == '--describe':
    print(json.dumps(dict(sessionAuthority=dict(api='session.owner/1',resultTextBytes=384,turn=1,interrupt=1))))
elif op == 'authorize':
    grant = json.load(sys.stdin)
    assert len(grant['slots']) == 3 and grant['limit'] == EXPECTED_LIMIT
    assert all(len(s['expected_directory']) == 2 for s in grant['slots'])
    assert all(s.get('interrupt') is True if INTERRUPT else 'interrupt' not in s for s in grant['slots'])
    print(json.dumps(dict(owner=machine, grant='11111111-1111-4111-8111-111111111111', key=grant['key'])))
elif op == 'revoke':
    print(json.dumps(dict(status='revoked')))
else:
    sys.exit(1)
"#.replace("EXPECTED_LIMIT", &limit.to_string()).replace("INTERRUPT", if interrupt { "True" } else { "False" })).unwrap();
    fs::set_permissions(&owner, fs::Permissions::from_mode(0o700)).unwrap();
    let enabled = invoke(approve).unwrap();
    assert_eq!(
        enabled["providers"][0]["session"].get("resultTextBytes"),
        row["session"].get("resultTextBytes")
    );
    assert_eq!(
        enabled["providers"][0]["session"].get("operationLimit"),
        row["session"].get("operationLimit")
    );
    assert_eq!(
        enabled["providers"][0]["session"].get("interrupt"),
        row["session"].get("interrupt")
    );
    let generation = &enabled["providers"][0]["generation"];
    let tick = json!({"op":"tick","id":id,"generation":generation});
    assert_eq!(invoke(tick.clone()), Ok(json!({"idle":true})));
    let view = invoke(json!({"op":"display","request":{"op":"view","surface":"page","selection":null,"provider":id}})).unwrap();
    assert!(view["view"]["actions"].is_array());
    let closed = invoke(json!({"op":"disable","id":id,"generation":generation})).unwrap();
    assert_eq!(closed["providers"][0]["session"]["phase"], "ended");
    assert_eq!(invoke(tick), Err("stale"));
}
