//! Exercise the real on-disk grant and result ledger with a synthetic caller.
use super::*;

fn register(f: &Fixture, lookup: &Value) -> Result<Value> {
    let mut payload = lookup.clone();
    payload["origin"] = json!(f.origin);
    payload["result_text_bytes"] = json!(384);
    let mut db = open(f.state.path(), false)?;
    let tx = db.transaction().unwrap();
    let answer = request(
        &tx,
        &f.owner,
        decode(payload.to_string().as_bytes())?,
        false,
        |_| Some(f.origin.clone()),
    )?;
    tx.commit().unwrap();
    Ok(answer)
}

fn report(f: &Fixture, data: Value) -> Result<Value> {
    let mut db = open(f.state.path(), false)?;
    let tx = db.transaction().unwrap();
    let answer = result(&tx, &f.owner, decode(data.to_string().as_bytes())?, || {
        Some(f.origin.clone())
    })?;
    tx.commit().unwrap();
    Ok(answer)
}

#[test]
fn expect_and_confirm_bind_both_the_capability_and_exact_note() {
    let caps = command(&[OsString::from("--describe")]).unwrap();
    assert_eq!(caps["sessionAuthority"]["resultTextBytes"], 384);
    let mut f = Fixture::new();
    let item = f.lookup();
    let registration = register(&f, &item).unwrap();
    let ticket = registration["ticket"].as_str().unwrap();
    assert_eq!(
        registration,
        json!({"ticket":ticket,"result_text_bytes":384})
    );
    assert_eq!(register(&f, &item).unwrap(), registration);
    assert_eq!(f.expect(&item), Err("conflict"));
    assert_eq!(
        report(&f, json!({"ticket":fresh(),"value":7,"text":"wrong"})),
        Err("result")
    );
    let note = "🦊".repeat(96);
    let message = json!({"ticket":ticket,"value":7,"text":note});
    let prior = f.origin.clone();
    f.origin.run_id = fresh();
    assert_eq!(report(&f, message.clone()), Err("result"));
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"status":"waiting","active":true})
    );
    f.origin = prior;
    for _ in 0..2 {
        assert_eq!(
            report(&f, message.clone()).unwrap(),
            json!({"status":"confirmed"})
        );
        assert_eq!(register(&f, &item).unwrap(), registration);
        assert_eq!(f.expect(&item), Err("conflict"));
    }
    for conflict in [
        json!({"ticket":ticket,"value":7}),
        json!({"ticket":ticket,"value":7,"text":"other"}),
        json!({"ticket":ticket,"value":8,"text":note}),
    ] {
        assert_eq!(report(&f, conflict).unwrap(), json!({"error":"conflict"}));
    }
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"status":"confirmed","value":7,"active":true,"text":note})
    );
    let control = json!({"grant":f.auth["grant"],"key":f.auth["key"]});
    f.call("revoke", &control).unwrap();
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"status":"confirmed","value":7,"active":false})
    );
}

#[test]
fn old_bindings_remain_numeric_and_opted_in_omission_is_final() {
    let f = Fixture::new();
    let item = f.lookup();
    let ticket = f.expect(&item).unwrap();
    let db = open(f.state.path(), false).unwrap();
    let raw = || {
        db.query_row(
            "SELECT binding FROM requests WHERE ticket=?",
            [&ticket],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    assert_eq!(raw(), serde_json::to_string(&f.origin).unwrap());
    assert_eq!(register(&f, &item), Err("conflict"));
    let addition = json!({"ticket":ticket,"value":1,"text":"extra"});
    assert_eq!(report(&f, addition.clone()), Err("result"));
    assert_eq!(f.answer(&ticket, 1), json!({"status":"confirmed"}));
    assert_eq!(raw(), serde_json::to_string(&f.origin).unwrap());
    assert_eq!(report(&f, addition), Err("result"));
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"status":"confirmed","value":1,"active":true})
    );

    let next = f.lookup();
    let registration = register(&f, &next).unwrap();
    let new_ticket = registration["ticket"].as_str().unwrap();
    for _ in 0..2 {
        assert_eq!(f.answer(new_ticket, 2), json!({"status":"confirmed"}));
    }
    assert_eq!(
        report(
            &f,
            json!({"ticket":new_ticket,"value":2,"text":"late addition"})
        )
        .unwrap(),
        json!({"error":"conflict"})
    );
    assert_eq!(
        f.call("receipt", &next).unwrap(),
        json!({"status":"confirmed","value":2,"active":true})
    );
}

#[test]
fn invalid_options_and_nonprinting_notes_never_consume_a_result() {
    let f = Fixture::new();
    let item = f.lookup();
    let mut attempt = item.clone();
    attempt["result_text_bytes"] = json!(384);
    for op in ["receipt", "abandon", "action", "expect"] {
        assert_eq!(f.call(op, &attempt), Err("input"));
    }
    attempt["origin"] = json!(f.origin);
    let array = json!([
        item["grant"],
        item["key"],
        item["request"],
        item["input_sha256"],
        f.origin,
        384
    ]);
    assert_eq!(f.call("expect", &array), Err("input"));
    for bad in [
        Value::Null,
        json!(0),
        json!(383),
        json!(385),
        json!("384"),
        json!(384.0),
        json!(true),
    ] {
        attempt["result_text_bytes"] = bad;
        assert_eq!(f.call("expect", &attempt), Err("input"));
    }
    assert!(decode::<Reply>(br#"{"ticket":"a","text":"missing number"}"#).is_err());
    assert!(decode::<Reply>(br#"{"ticket":"a","value":1,"text":"a","text":"b"}"#).is_err());
    let registration = register(&f, &item).unwrap();
    let ticket = &registration["ticket"];
    assert_eq!(f.call("result", &json!([ticket, 1, "note"])), Err("input"));
    let id = ticket.as_str().unwrap();
    for text in [
        id.to_owned(),
        format!("Copied {} here", id.to_ascii_uppercase()),
    ] {
        assert_eq!(
            report(&f, json!({"ticket":ticket,"value":1,"text":text})),
            Err("result")
        );
    }
    for invalid in [Value::Null, json!(false), json!(1), json!([]), json!({})] {
        assert_eq!(
            report(&f, json!({"ticket":ticket,"value":1,"text":invalid})),
            Err("input")
        );
    }
    for invalid in [
        "",
        " ",
        " padded",
        "padded ",
        "a\0b",
        "a\nb",
        "a\rb",
        "a\tb",
        "a\u{85}b",
        "a\u{9f}b",
        "a\u{2028}b",
        "a\u{2029}b",
        "a\u{202e}b",
        "a\u{2066}b",
        "a\u{061c}b",
        "a\u{200d}b",
        "a\u{feff}b",
        "a\u{00ad}b",
        "a\u{e0001}b",
        "a\u{a0}b",
        "\u{1fae0}", // Added in Unicode 14, unassigned on Python 3.9.
        &format!("{}a", "🦊".repeat(96)),
    ] {
        assert_eq!(
            report(&f, json!({"ticket":ticket,"value":1,"text":invalid})),
            Err("result")
        );
    }
    let valid = json!({"ticket":ticket,"value":1,"text":"Путь #3 / test: add --flag"});
    assert_eq!(report(&f, valid).unwrap(), json!({"status":"confirmed"}));
}

#[test]
fn closed_and_abandoned_tickets_record_at_most_the_first_late_number() {
    for close in ["abandon", "expire", "revoke"] {
        let f = Fixture::new();
        let db = open(f.state.path(), false).unwrap();
        let item = f.lookup();
        let registration = register(&f, &item).unwrap();
        match close {
            "abandon" => {
                f.call("abandon", &item).unwrap();
            }
            "expire" => {
                db.execute("UPDATE scopes SET expires=0", []).unwrap();
            }
            _ => {
                f.call(
                    "revoke",
                    &json!({"grant":f.auth["grant"],"key":f.auth["key"]}),
                )
                .unwrap();
            }
        }
        for n in [1, 2] {
            let data = json!({"ticket":registration["ticket"],"value":n,"text":"discard me"});
            assert_eq!(report(&f, data).unwrap(), json!({"status":"closed"}));
            db.execute("UPDATE scopes SET expires=?", [now().unwrap() + 3600])
                .unwrap();
        }
        let status = if close == "abandon" {
            "abandoned"
        } else {
            "closed"
        };
        assert_eq!(
            f.call("receipt", &item).unwrap(),
            json!({"status":status,"late":1,"active":false})
        );
        let raw: String = db
            .query_row("SELECT binding FROM requests", [], |r| r.get(0))
            .unwrap();
        assert!(!raw.contains("discard me"));
    }
}

#[test]
fn legacy_decoders_refuse_new_bindings_and_missing_evidence_cannot_downgrade() {
    let f = Fixture::new();
    let item = f.lookup();
    let registration = register(&f, &item).unwrap();
    let db = open(f.state.path(), false).unwrap();
    let raw = || {
        db.query_row("SELECT binding FROM requests", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap()
    };
    let pending = raw();
    assert!(serde_json::from_str::<Origin>(&pending).is_err());
    let answer = json!({"ticket":registration["ticket"],"value":1,"text":"evidence"});
    report(&f, answer.clone()).unwrap();
    let settled = raw();
    assert!(serde_json::from_str::<Origin>(&settled).is_err());
    let mut missing: Value = serde_json::from_str(&settled).unwrap();
    missing.as_object_mut().unwrap().remove("answer");
    for damaged in [
        pending,
        missing.to_string(),
        settled.replace("384", "383"),
        settled.replace("evidence", " "),
    ] {
        db.execute("UPDATE requests SET binding=?", [damaged])
            .unwrap();
        assert_eq!(f.call("receipt", &item), Err("store"));
        assert_eq!(register(&f, &item), Err("store"));
        assert_eq!(report(&f, answer.clone()), Err("store"));
    }
}
