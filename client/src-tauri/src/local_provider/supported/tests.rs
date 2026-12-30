use super::*;
use std::os::unix::fs::symlink;

#[test]
fn loss_of_a_management_reply_requires_reloading_the_registry() {
    let response = |bytes: &[u8]| {
        Some(Exit::Code {
            code: 0,
            stdout: bytes.to_vec(),
            stderr: String::new(),
        })
    };
    for op in ["add", "enable", "disable", "remove"] {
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
fn no_paths_programs_or_approval_bits_from_the_renderer() {
    let generation = "c".repeat(32);
    let valid = json!({"op":"enable","id":"example.focus-queue","generation":generation});
    assert_eq!(validate(&valid), Ok("enable"));
    assert_eq!(validate(&json!({"op":"add"})), Ok("add"));
    for forged in [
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
