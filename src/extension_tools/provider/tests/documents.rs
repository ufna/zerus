//! Real owner and inbox schemas, with synthetic caller and native send evidence.
use super::super::documents::{assignment, frame, MAX_BYTES, MAX_INPUT};
use super::*;

fn authorized() -> Fixture {
    let mut f = Fixture::new();
    let mut approval = f.scope.clone();
    approval["owner"] = json!(f.owner);
    approval["project"] = json!(fresh());
    approval["key"] = json!(fresh());
    approval["slots"] = json!([{"target":"1".repeat(32),"slot":0,"agent":"codex",
        "folder":f.state.path().canonicalize().unwrap()}]);
    f.auth = f.call("authorize", &approval).unwrap();
    f
}

fn register(f: &Fixture, lookup: &Value, options: &Value) -> Result<Value> {
    let mut payload = lookup.clone();
    payload["origin"] = json!(f.origin);
    payload
        .as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    let bytes = serde_json::to_vec(&payload).unwrap();
    frame(&bytes)?;
    let mut db = open(f.state.path(), false)?;
    let tx = db.transaction().unwrap();
    let reply = request(&tx, &f.owner, decode(&bytes)?, false, |_| {
        Some(f.origin.clone())
    })?;
    tx.commit().unwrap();
    Ok(reply)
}

fn read(f: &Fixture, ticket: &Value) -> Result<Value> {
    let bytes = serde_json::to_vec(&json!({"ticket":ticket})).unwrap();
    assignment(f.state.path(), &f.owner, &bytes, || Some(f.origin.clone()))
}

fn admit(db: &Connection) {
    db.execute(
        "INSERT INTO admissions(request,grant_id,root,input,operation,fingerprint,admitted)
         SELECT request,grant_id,root,digest,'send','signature',? FROM requests JOIN delegations USING(grant_id)",
        [now().unwrap()],
    ).unwrap();
}

#[test]
fn exact_assignment_and_answer_survive_reopen_and_identical_retries() {
    let caps = command(&["--describe".into()]).unwrap();
    assert_eq!(caps["sessionAuthority"]["documentBytes"], MAX_BYTES);
    let mut f = authorized();
    let item = f.lookup();
    let instructions = "\r\n\t\"".repeat(16_384);
    let options = json!({"document":instructions,"result_document_bytes":MAX_BYTES});
    let registered = register(&f, &item, &options).unwrap();
    let ticket = &registered["ticket"];
    assert_eq!(
        registered,
        json!({"ticket":ticket, "document_sha256":hash(&instructions),
                                "result_document_bytes":MAX_BYTES})
    );
    assert_eq!(f.expect(&item), Err("conflict"));
    for changed in [
        json!({"document":instructions}),
        json!({"result_document_bytes":MAX_BYTES}),
        json!({"document":"changed","result_document_bytes":MAX_BYTES}),
    ] {
        assert_eq!(register(&f, &item, &changed), Err("conflict"));
    }
    assert_eq!(read(&f, ticket), Err("assignment"));
    let db = open(f.state.path(), false).unwrap();
    admit(&db);
    let version = || {
        db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    let query = serde_json::to_vec(&json!({"ticket":ticket})).unwrap();
    assert_eq!(
        assignment(f.state.path(), &f.owner, &query, || None),
        Err("assignment")
    );
    for field in [
        "machine_id",
        "launch_id",
        "session_id",
        "run_id",
        "conversation_id",
        "fingerprint",
    ] {
        let mut wrong = json!(f.origin);
        wrong[field] = json!(fresh());
        assert_eq!(
            assignment(f.state.path(), &f.owner, &query, || serde_json::from_value(
                wrong
            )
            .ok()),
            Err("assignment")
        );
    }
    for name in ["codex/a/b", "codex/a/renamed"] {
        f.origin.name = name.into();
        assert_eq!(
            read(&f, ticket).unwrap(),
            json!({"document":instructions,"document_sha256":hash(&instructions)})
        );
    }
    assert_eq!(version(), before);
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"active":true,"status":"waiting"})
    );
    let answer = " 🦊\r\n\t".repeat(8192);
    assert_eq!(answer.len(), MAX_BYTES);
    let data = json!({"ticket":ticket,"value":0,"document":answer});
    for _ in 0..2 {
        assert_eq!(
            report(&f, data.clone()).unwrap(),
            json!({"status":"confirmed"})
        );
        assert_eq!(register(&f, &item, &options).unwrap(), registered);
        assert_eq!(read(&f, ticket), Err("assignment"));
        assert_eq!(
            f.call("receipt", &item).unwrap(),
            json!({"status":"confirmed","active":true,"value":0,
                   "document":answer,"document_sha256":hash(&answer)})
        );
    }
    for changed in [
        json!({"ticket":ticket,"value":1,"document":answer}),
        json!({"ticket":ticket,"value":0,"document":answer.trim_end()}),
        json!({"ticket":ticket,"value":0}),
    ] {
        assert_eq!(report(&f, changed).unwrap(), json!({"error":"conflict"}));
    }
    f.call(
        "revoke",
        &json!({"grant":f.auth["grant"],"key":f.auth["key"]}),
    )
    .unwrap();
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"status":"confirmed","active":false,"value":0})
    );
}

#[test]
fn only_the_admitted_send_for_this_live_pending_ticket_can_reveal_its_document() {
    for change in [
        "UPDATE admissions SET admitted=NULL",
        "UPDATE admissions SET operation='start'",
        "UPDATE admissions SET input='other'",
        "UPDATE admissions SET outcome='{\"status\":\"not_offered\"}'",
        "UPDATE scopes SET revoked=1",
        "UPDATE scopes SET expires=0",
        "UPDATE delegations SET retired=1",
        "UPDATE requests SET abandoned=1",
        "UPDATE requests SET late=1",
        "UPDATE requests SET launch='other'",
        "UPDATE requests SET binding=replace(binding,'data','changed')",
    ] {
        let f = authorized();
        let item = f.lookup();
        let registration = register(&f, &item, &json!({"document":"data"})).unwrap();
        let ticket = &registration["ticket"];
        let db = open(f.state.path(), false).unwrap();
        admit(&db);
        db.execute(
            "UPDATE admissions SET outcome=?",
            [r#"{"status":"submitted"}"#],
        )
        .unwrap();
        assert_eq!(read(&f, ticket).unwrap()["document"], "data");
        let reply = json!({"ticket":ticket,"value":1,"document":"extra"});
        assert_eq!(report(&f, reply), Err("result"));
        db.execute(change, []).unwrap();
        assert!(read(&f, ticket).is_err(), "{change}");
    }
}

#[test]
fn assignment_and_short_note_are_independent() {
    let f = authorized();
    let item = f.lookup();
    let options = json!({"document":"line 1\r\nline 2","result_text_bytes":384});
    let registration = register(&f, &item, &options).unwrap();
    let ticket = &registration["ticket"];
    assert_eq!(
        registration,
        json!({"ticket":ticket,"document_sha256":hash("line 1\r\nline 2"),"result_text_bytes":384})
    );
    let db = open(f.state.path(), false).unwrap();
    admit(&db);
    assert_eq!(read(&f, ticket).unwrap()["document"], options["document"]);
    assert_eq!(
        report(&f, json!({"ticket":ticket,"value":7,"text":"reviewed"})).unwrap(),
        json!({"status":"confirmed"})
    );
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"status":"confirmed","active":true,"value":7,"text":"reviewed"})
    );
    assert_eq!(register(&f, &item, &options).unwrap(), registration);
}

#[test]
fn abandonment_withholds_the_assignment_and_drops_late_document_content() {
    let f = authorized();
    let item = f.lookup();
    let registration = register(
        &f,
        &item,
        &json!({"document":"brief","result_document_bytes":MAX_BYTES}),
    )
    .unwrap();
    let ticket = &registration["ticket"];
    let db = open(f.state.path(), false).unwrap();
    admit(&db);
    f.call("abandon", &item).unwrap();
    assert_eq!(read(&f, ticket), Err("assignment"));
    let reply = json!({"ticket":ticket,"value":3,"document":"private late report"});
    assert_eq!(report(&f, reply).unwrap(), json!({"status":"closed"}));
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"status":"abandoned","active":false,"late":3})
    );
    let raw: String = db
        .query_row("SELECT binding FROM requests", [], |r| r.get(0))
        .unwrap();
    assert!(!raw.contains("private late report"));
}

#[test]
fn result_documents_are_optional_but_bound_to_the_exact_format_and_first_answer() {
    let f = Fixture::new();
    let item = f.lookup();
    let ticket = f.expect(&item).unwrap();
    let addition = json!({"ticket":ticket,"value":2,"document":"unexpected"});
    assert_eq!(report(&f, addition), Err("result"));
    f.answer(&ticket, 2);
    let next = f.lookup();
    let registered = register(&f, &next, &json!({"result_document_bytes":MAX_BYTES})).unwrap();
    let ticket = registered["ticket"].as_str().unwrap();
    assert_eq!(
        registered,
        json!({"ticket":ticket,"result_document_bytes":MAX_BYTES})
    );
    assert_eq!(read(&f, &json!(ticket)), Err("assignment"));
    for doc in [
        "",
        "a\0b",
        "\u{feff}title",
        "\u{061c}",
        "\u{200d}",
        "\u{202e}",
        "\u{2069}",
        "\u{85}",
        "\u{7f}",
        &ticket.to_uppercase(),
        &"🦊".repeat(MAX_BYTES / 4 + 1),
    ] {
        assert_eq!(
            report(&f, json!({"ticket":ticket,"value":2,"document":doc})),
            Err("result")
        );
    }
    for extra in [json!({"text":"x"}), json!({"text":"x","document":"x"})] {
        let mut reply = extra;
        reply["ticket"] = json!(ticket);
        reply["value"] = json!(2);
        assert_eq!(report(&f, reply), Err("result"));
    }
    assert_eq!(f.answer(ticket, 2), json!({"status":"confirmed"}));
    let late = json!({"ticket":ticket,"value":2,"document":"late"});
    assert_eq!(report(&f, late).unwrap(), json!({"error":"conflict"}));
    assert_eq!(
        f.call("receipt", &next).unwrap(),
        json!({"status":"confirmed","active":true,"value":2})
    );
}

#[test]
fn document_fields_are_explicit_and_never_expand_other_envelopes() {
    let f = Fixture::new();
    let item = f.lookup();
    for options in [
        json!({"document":null}),
        json!({"document":""}),
        json!({"document":"x\r\n\u{200b}"}),
        json!({"document":"x".repeat(MAX_BYTES + 1)}),
        json!({"document":["x"]}),
        json!({"result_document_bytes":null}),
        json!({"result_document_bytes":"65536"}),
        json!({"result_document_bytes":65535}),
        json!({"result_document_bytes":65537}),
        json!({"result_document_bytes":65536.0}),
        json!({"result_document_bytes":true}),
        json!({"result_text_bytes":384,"result_document_bytes":MAX_BYTES}),
        json!({"result_text_bytes":384,"document":"x","result_document_bytes":MAX_BYTES}),
    ] {
        assert_eq!(register(&f, &item, &options), Err("input"));
    }
    for (field, value) in [
        ("document", json!("text")),
        ("result_document_bytes", json!(MAX_BYTES)),
    ] {
        let mut bad = item.clone();
        bad[field] = value;
        for op in ["receipt", "abandon", "action", "expect"] {
            assert_eq!(f.call(op, &bad), Err("input"));
        }
    }
    assert!(decode::<Reply>(br#"{"ticket":"a","value":2,"document":null}"#).is_err());
    assert!(decode::<Reply>(br#"{"ticket":"a","value":2,"document":"x","document":"y"}"#).is_err());
    assert_eq!(f.call("assignment", &json!([fresh()])), Err("input"));
    assert_eq!(
        f.call("assignment", &json!({"ticket":fresh(),"name":"a"})),
        Err("input")
    );
    assert_eq!(f.call("receipt", &item).unwrap()["status"], "absent");
    let mut escaped = format!(r#"{{"document":"{}"}}"#, r#"\u0061"#.repeat(MAX_BYTES));
    escaped.push_str(&" ".repeat(MAX_INPUT - escaped.len()));
    assert_eq!(frame(escaped.as_bytes()), Ok(()));
    escaped.push(' ');
    assert_eq!(frame(escaped.as_bytes()), Err("input"));
    assert_eq!(
        frame(json!({"text":"x".repeat(4096)}).to_string().as_bytes()),
        Err("input")
    );
    assert_eq!(
        frame(
            json!({"document":"x","key":"y".repeat(4096)})
                .to_string()
                .as_bytes()
        ),
        Err("input")
    );
}
