use super::*;

fn renewal(auth: &Value, approval: &Value) -> Value {
    json!({"grant":auth["grant"],"request":fresh(),"approval":approval,
           "expires":approval["expires"].as_i64().unwrap() + 3600})
}

fn renewed(r: &Value) -> Value {
    json!({"status":"renewed","grant":r["grant"],"request":r["request"],"expires":r["expires"]})
}

fn check(r: &Value) -> Value {
    let mut body = r.clone();
    body["check"] = json!(true);
    body
}

fn data_version(db: &Connection) -> i64 {
    db.query_row("PRAGMA data_version", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn checking_eligibility_is_read_only_and_cannot_preempt_a_revoke() {
    let f = Fixture::new();
    let absent = renewal(&json!({"grant":fresh()}), &f.approval);
    assert!(f.call("renew", &check(&absent)).is_err());
    assert!(!f.state.path().join("provider-inbox-v1").exists());
    let auth = f.grant();
    let r = renewal(&auth, &f.approval);
    let query = check(&r);
    let db = open(f.state.path(), false).unwrap();
    let before = data_version(&db);
    for _ in 0..2 {
        assert_eq!(
            f.call("renew", &query).unwrap(),
            json!({"status":"eligible","grant":r["grant"],"request":r["request"],"expires":r["expires"]})
        );
    }
    for flag in [Value::Null, json!(1), json!("true"), json!([])] {
        let mut bad = query.clone();
        bad["check"] = flag;
        assert_eq!(f.call("renew", &bad), Err("input"));
    }
    let positional = json!([r["grant"], r["request"], r["approval"], r["expires"], true]);
    assert_eq!(f.call("renew", &positional), Err("input"));
    assert_eq!(data_version(&db), before);
    assert!(!db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='renewals')",
            [],
            |row| row.get::<_, bool>(0)
        )
        .unwrap());
    let page = f.call("access", &json!({})).unwrap();
    assert_eq!(page["entries"][0]["expires"], f.approval["expires"]);
    assert_eq!(page["entries"][0]["active"], true);
    f.call("revoke", &f.control(&auth)).unwrap();
    assert_eq!(f.call("renew", &query).unwrap(), json!({"status":"closed"}));
    assert_eq!(f.call("renew", &r).unwrap(), json!({"status":"closed"}));
}

#[test]
fn a_missing_original_worker_blocks_renewal_without_ending_the_old_grant() {
    let mut f = Fixture::new();
    let auth = f.grant();
    // Model an enrolled attachment whose original label no longer resolves
    // in the native state. Its approval, claim and directory still match.
    let origin = Origin {
        name: "codex/example/original".into(),
        machine_id: f.owner.clone(),
        session_id: fresh(),
        launch_id: fresh(),
        run_id: fresh(),
        conversation_id: fresh(),
        fingerprint: "a".repeat(64),
    };
    f.approval["slots"][0]["existing"] = json!(origin);
    let a: Approval = serde_json::from_value(f.approval.clone()).unwrap();
    let db = open(f.state.path(), false).unwrap();
    db.execute(
        "UPDATE delegations SET spec=?",
        [slot_spec(&a.slots).unwrap().0],
    )
    .unwrap();
    db.execute(
        "UPDATE destinations SET specification=?",
        [serde_json::to_string(&a.slots[0]).unwrap()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_claims(launch,root,session_id,run_id)
                SELECT ?,root,?,? FROM delegations",
        params![origin.launch_id, origin.session_id, origin.run_id],
    )
    .unwrap();
    let r = renewal(&auth, &f.approval);
    let before = data_version(&db);
    crate::state::with_test_state_root(f.state.path(), || {
        assert_eq!(f.call("renew", &check(&r)), Err("origin"));
        assert_eq!(f.call("renew", &r), Err("origin"));
    });
    assert_eq!(data_version(&db), before);
    let page = f.call("access", &json!({})).unwrap();
    assert_eq!(page["entries"][0]["expires"], f.approval["expires"]);
    assert_eq!(page["entries"][0]["active"], true);
}

#[test]
fn renewal_keeps_the_consumed_slot_rate_window_unknown_action_and_inbox() {
    let advertised = command(&["--describe".into()]).unwrap();
    assert_eq!(advertised["sessionAuthority"]["renew"], true);
    let mut f = Fixture::new();
    f.approval["per_hour"] = json!(1);
    let auth = f.grant();
    let grant = auth["grant"].as_str().unwrap();
    let mut refused = f.request(&auth);
    refused["expected_model"] = json!("unapproved");
    assert_eq!(f.call("start", &refused).unwrap()["status"], "refused");

    // A prior start consumed the only launch slot and one unit of the
    // rolling window. Keep a separate outstanding result and ticket.
    let db = open(f.state.path(), false).unwrap();
    let launch = fresh();
    let request = fresh();
    let ticket = fresh();
    let digest = "d".repeat(64);
    db.execute(
        "UPDATE destinations SET launch=? WHERE root=?",
        params![launch, grant],
    )
    .unwrap();
    db.execute("UPDATE delegations SET remaining=7", [])
        .unwrap();
    db.execute("UPDATE scopes SET remaining=0", []).unwrap();
    db.execute(
        "INSERT INTO admissions(request,grant_id,root,input,operation,fingerprint,admitted)
                VALUES(?,?,?,?,'start','example',?)",
        params![launch, grant, grant, digest, now().unwrap()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO requests(grant_id,request,digest,launch,binding,ticket)
                VALUES(?,?,?,?,'fixture',?)",
        params![grant, request, digest, launch, ticket],
    )
    .unwrap();
    let r = renewal(&auth, &f.approval);
    for _ in 0..2 {
        assert_eq!(f.call("renew", &r).unwrap(), renewed(&r));
    }
    let mut query = json!({"grant":grant,"key":auth["key"],"request":launch,"input_sha256":digest});
    assert_eq!(f.call("action", &query).unwrap()["status"], "unknown");
    query["request"] = json!(request);
    assert_eq!(
        f.call("receipt", &query).unwrap(),
        json!({"status":"waiting","active":true})
    );
    assert_eq!(f.call("start", &refused).unwrap()["status"], "refused");
    assert!(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM scopes s JOIN delegations d USING(grant_id)
             JOIN destinations t USING(root) JOIN requests q USING(grant_id)
             WHERE s.grant_id=? AND s.expires=? AND s.budget=8 AND s.remaining=0
               AND d.remaining=7 AND d.refusals=1 AND t.launch=? AND q.ticket=?
               AND d.hourly=1 AND d.hourly=(SELECT count(*) FROM admissions WHERE root=d.root AND admitted>?)
               AND (SELECT count(*) FROM renewals)=1)",
        params![grant, r["expires"].as_i64(), launch, ticket, now().unwrap()-3600],
        |row| row.get::<_,bool>(0)).unwrap());
    assert_eq!(f.call("authorize", &f.approval), Err("generation"));
}

#[test]
fn renewal_requires_the_exact_owner_program_and_ordered_approval() {
    let mut f = Fixture::new();
    let mut second = f.approval["slots"][0].clone();
    second["slot"] = json!(1);
    f.approval["slots"].as_array_mut().unwrap().push(second);
    let auth = f.grant();
    let r = renewal(&auth, &f.approval);
    for (field, invalid) in [
        ("key", json!(fresh())),
        ("owner", json!(fresh())),
        ("project", json!(fresh())),
        ("generation", json!(fresh())),
        ("package", json!("example.other")),
        ("sha256", json!("b".repeat(64))),
        ("limit", json!(9)),
        ("per_hour", json!(4)),
        ("expires", json!(now().unwrap() + 1800)),
        ("previous", Value::Null),
        ("previous", f.control(&auth)),
    ] {
        let mut bad = r.clone();
        bad["approval"][field] = invalid;
        assert!(f.call("renew", &bad).is_err(), "{field}");
    }
    for (field, invalid) in [
        ("grant", json!(fresh())),
        ("request", json!(Uuid::nil())),
        ("request", json!("bad")),
        ("approval", json!([])),
        ("expires", f.approval["expires"].clone()),
        ("expires", json!(now().unwrap() + 90000)),
        ("extra", Value::Null),
    ] {
        let mut bad = r.clone();
        bad[field] = invalid;
        assert!(f.call("renew", &bad).is_err(), "{field}");
    }
    let mut reordered = r.clone();
    reordered["approval"]["slots"]
        .as_array_mut()
        .unwrap()
        .reverse();
    assert_eq!(f.call("renew", &reordered), Err("authority"));
    let mut changed = r.clone();
    changed["approval"]["slots"][0]["model"] = json!("replacement");
    assert_eq!(f.call("renew", &changed), Err("authority"));
    let folder = f.state.path().join("workspace");
    let moved = f.state.path().join("original");
    assert_eq!(f.call("renew", &check(&r)).unwrap()["status"], "eligible");
    fs::rename(&folder, &moved).unwrap();
    fs::create_dir(&folder).unwrap();
    assert_eq!(f.call("renew", &check(&r)), Err("authority"));
    assert_eq!(f.call("renew", &r), Err("authority"));
    fs::remove_dir(&folder).unwrap();
    fs::rename(&moved, &folder).unwrap();
    assert_eq!(f.call("renew", &r).unwrap(), renewed(&r));
    assert_eq!(f.call("renew", &changed), Err("authority"));
}

#[test]
fn one_successor_and_one_receipt_commit_together() {
    let f = Fixture::new();
    let auth = f.grant();
    let first = renewal(&auth, &f.approval);
    let competing = renewal(&auth, &f.approval);
    assert_eq!(f.call("renew", &first).unwrap(), renewed(&first));
    assert_eq!(f.call("renew", &competing), Err("stale"));
    let mut next = competing.clone();
    next["approval"]["expires"] = first["expires"].clone();
    next["expires"] = json!(first["expires"].as_i64().unwrap() + 3600);
    let mut reused = next.clone();
    reused["request"] = first["request"].clone();
    assert_eq!(f.call("renew", &check(&reused)), Err("conflict"));
    assert_eq!(f.call("renew", &reused), Err("conflict"));

    let db = open(f.state.path(), false).unwrap();
    let before = data_version(&db);
    assert_eq!(
        f.call("renew", &check(&next)).unwrap()["status"],
        "eligible"
    );
    assert_eq!(data_version(&db), before);
    db.execute_batch(
        "CREATE TRIGGER lose_receipt BEFORE INSERT ON renewals
                      BEGIN SELECT RAISE(FAIL,'interrupted'); END;",
    )
    .unwrap();
    assert_eq!(f.call("renew", &next), Err("store"));
    db.execute_batch("DROP TRIGGER lose_receipt").unwrap();
    assert_eq!(f.call("renew", &first).unwrap(), renewed(&first));
    assert_eq!(f.call("renew", &next).unwrap(), renewed(&next));
    assert_eq!(f.call("renew", &first), Err("stale"));
    assert_eq!(
        f.call("access", &json!({})).unwrap()["entries"][0]["expires"],
        next["expires"]
    );
}

#[test]
fn renewal_cannot_reopen_an_expired_revoked_cancelled_or_suspended_grant() {
    for stop in ["expiry", "revoke", "close", "suspend"] {
        let f = Fixture::new();
        let auth = f.grant();
        let r = renewal(&auth, &f.approval);
        assert_eq!(f.call("renew", &r).unwrap(), renewed(&r));
        let db = open(f.state.path(), false).unwrap();
        match stop {
            "expiry" => {
                db.execute("UPDATE scopes SET expires=0", []).unwrap();
            }
            "revoke" => {
                f.call("revoke", &f.control(&auth)).unwrap();
            }
            "close" => {
                let mut fence = f.approval.clone();
                fence.as_object_mut().unwrap().retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "owner" | "package" | "project" | "generation" | "key"
                    )
                });
                f.call("close", &fence).unwrap();
            }
            _ => {
                f.call("suspend", &f.choice(&auth)).unwrap();
                f.call("unblock", &f.choice(&auth)).unwrap();
            }
        }
        let before = data_version(&db);
        assert_eq!(
            f.call("renew", &check(&r)).unwrap(),
            json!({"status":"closed"})
        );
        assert_eq!(data_version(&db), before);
        assert_eq!(f.call("renew", &r).unwrap(), json!({"status":"closed"}));
        // Simulate the clock moving back. Observed expiry is permanent.
        db.execute("UPDATE scopes SET expires=?", [r["expires"].as_i64()])
            .unwrap();
        let mut approved = f.approval.clone();
        approved["expires"] = r["expires"].clone();
        assert_eq!(
            f.call("renew", &renewal(&auth, &approved)).unwrap(),
            json!({"status":"closed"})
        );
    }
}

#[test]
fn renewal_cannot_promote_an_inbox_or_bypass_a_controller_pin() {
    let f = Fixture::new();
    let mut inbox = f.approval.clone();
    for field in ["slots", "owner", "per_hour"] {
        inbox.as_object_mut().unwrap().remove(field);
    }
    let auth = f.call("grant", &inbox).unwrap();
    assert!(f.call("renew", &renewal(&auth, &f.approval)).is_err());
    let f = Fixture::new();
    let auth = f.grant();
    let r = renewal(&auth, &f.approval);
    let db = open(f.state.path(), false).unwrap();
    db.execute("INSERT INTO pinned_roots SELECT root FROM delegations", [])
        .unwrap();
    assert_eq!(f.call("renew", &check(&r)), Err("authority"));
    assert_eq!(f.call("renew", &r), Err("authority"));
    db.execute("DELETE FROM pinned_roots", []).unwrap();
    db.execute("UPDATE delegations SET retired=1", []).unwrap();
    assert_eq!(f.call("renew", &r), Err("authority"));
}
