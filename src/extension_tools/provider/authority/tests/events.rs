use super::super::events::read;
use super::*;

fn query(f: &Fixture, auth: &Value) -> Value {
    let origin = Origin {
        name: "codex/example/worker".into(),
        machine_id: f.owner.clone(),
        session_id: fresh(),
        run_id: fresh(),
        conversation_id: fresh(),
        launch_id: fresh(),
        fingerprint: hash("worker"),
    };
    json!({"grant":auth["grant"],"key":auth["key"],"owner":f.owner,
        "target":f.approval["slots"][0]["target"],"slot":0,"origin":origin,"after":null})
}

fn poll(f: &Fixture, q: &Value) -> Result<Value> {
    read(
        f.state.path(),
        &f.owner,
        q.to_string().as_bytes(),
        |_, _, after| Ok(json!({"cursor":after.unwrap_or(321),"gap":false,"events":[]})),
    )
}

fn acquired(attached: bool) -> (Fixture, Connection, Value) {
    let f = Fixture::new();
    let q = query(&f, &f.grant());
    assert_eq!(poll(&f, &q), Err("origin"));
    let db = open(f.state.path(), false).unwrap();
    let origin: Origin = serde_json::from_value(q["origin"].clone()).unwrap();
    let mut spec = f.approval["slots"][0].clone();
    if attached {
        spec["existing"] = json!(origin);
        db.execute(
            "INSERT INTO session_claims SELECT ?,root,?,? FROM delegations",
            params![origin.launch_id, origin.session_id, origin.run_id],
        )
        .unwrap();
    }
    db.execute(
        "UPDATE destinations SET specification=?,launch=?,allocation=?,worker=?",
        params![
            spec.to_string(),
            (!attached).then_some(&origin.launch_id),
            format!("{}/{}", origin.session_id, origin.run_id),
            origin.fingerprint
        ],
    )
    .unwrap();
    (f, db, q)
}

#[test]
fn session_events_require_an_explicit_operator_cursor_and_session_authority() {
    let description = command(&["--describe".into()]).unwrap();
    assert_eq!(description["sessionAuthority"]["events"], 1);
    let f = Fixture::new();
    let mut grant = f.approval.clone();
    for field in ["slots", "owner", "per_hour"] {
        grant.as_object_mut().unwrap().remove(field);
    }
    let auth = f.call("grant", &grant).unwrap();
    let q = query(&f, &auth);
    assert_eq!(f.call("events", &q), Err("authority"));
    for (field, invalid) in [
        ("after", json!(-1)),
        ("after", json!(false)),
        ("after", json!("1")),
        ("after", json!(0.5)),
        ("origin", json!([])),
        ("extra", Value::Null),
    ] {
        let mut bad = q.clone();
        bad[field] = invalid;
        assert_eq!(f.call("events", &bad), Err("input"));
    }
    let mut bad = q.clone();
    bad.as_object_mut().unwrap().remove("after");
    assert_eq!(f.call("events", &bad), Err("input"));
}

#[test]
fn reads_require_the_exact_allocated_worker_and_do_not_spend_approval() {
    for attached in [false, true] {
        let (f, db, mut q) = acquired(attached);
        let version = || {
            db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        let prior = version();
        assert_eq!(poll(&f, &q).unwrap()["cursor"], 321);
        q["after"] = json!(15);
        assert_eq!(poll(&f, &q).unwrap()["cursor"], 15);
        for field in ["owner", "grant", "key", "target", "slot"] {
            let mut bad = q.clone();
            bad[field] = match field {
                "slot" => json!(1),
                "target" => json!("b".repeat(32)),
                _ => json!(fresh()),
            };
            assert!(poll(&f, &bad).is_err(), "{field}");
        }
        for field in [
            "machine_id",
            "launch_id",
            "session_id",
            "run_id",
            "fingerprint",
        ] {
            let mut bad = q.clone();
            bad["origin"][field] = json!(fresh());
            assert!(poll(&f, &bad).is_err(), "{field}");
        }
        // The real native proof must also be present before journal I/O.
        crate::state::with_test_state_root(f.state.path(), || {
            assert_eq!(f.call("events", &q), Err("origin"));
        });
        assert_eq!(version(), prior);
        if attached {
            let mut other = q.clone();
            other["origin"]["conversation_id"] = json!(fresh());
            assert_eq!(poll(&f, &other), Err("origin"));
            db.execute("DELETE FROM session_claims", []).unwrap();
            assert_eq!(poll(&f, &q), Err("origin"));
        } else {
            // After a confirmed launch the fingerprint is set at first send.
            db.execute("UPDATE destinations SET worker=NULL", [])
                .unwrap();
            assert!(poll(&f, &q).is_ok());
        }
    }
}

#[test]
fn expiry_and_a_concurrent_owner_revoke_fence_the_page() {
    for expire in [false, true] {
        let (f, db, q) = acquired(false);
        let reply = read(
            f.state.path(),
            &f.owner,
            q.to_string().as_bytes(),
            |_, _, _| {
                if expire {
                    db.execute("UPDATE scopes SET expires=0", []).unwrap();
                } else {
                    f.call("revoke", &f.control(&q)).unwrap();
                }
                Ok(json!({"cursor":999,"events":[{"kind":"turn_started","seq":999}],"gap":false}))
            },
        );
        assert_eq!(reply, Ok(json!({"status":"closed"})));
        assert_eq!(f.call("events", &q), reply);
    }
}
