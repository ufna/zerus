use super::*;
use tempfile::{tempdir, TempDir};

mod events;
mod renewal;

struct Fixture {
    state: TempDir,
    owner: String,
    approval: Value,
}
impl Fixture {
    fn new() -> Self {
        let state = tempdir().unwrap();
        let owner = fresh();
        let folder = state.path().canonicalize().unwrap().join("workspace");
        fs::create_dir(&folder).unwrap();
        let approval = json!({"owner":owner,"package":"example.check","sha256":"a".repeat(64),
            "project":fresh(),"generation":fresh(),"key":fresh(),"expires":now().unwrap()+3600,"limit":8,
            "per_hour":3,"slots":[{"agent":"codex","slot":0,"target":"1".repeat(32),"folder":folder}]});
        Self {
            state,
            owner,
            approval,
        }
    }
    fn call(&self, op: &str, data: &Value) -> Result<Value> {
        execute(
            self.state.path(),
            &self.owner,
            op,
            &serde_json::to_vec(data).unwrap(),
        )
    }
    fn grant(&self) -> Value {
        self.call("authorize", &self.approval).unwrap()
    }
    fn control(&self, auth: &Value) -> Value {
        json!({"grant":auth["grant"],"key":auth["key"]})
    }
    fn choice(&self, auth: &Value) -> Value {
        json!({"owner":self.owner,"grant":auth["grant"]})
    }
    fn successor(&self, auth: &Value) -> Value {
        let mut next = self.approval.clone();
        next["previous"] = self.control(auth);
        next["key"] = json!(fresh());
        next["generation"] = json!(fresh());
        next["sha256"] = json!("c".repeat(64));
        next
    }
    fn request(&self, auth: &Value) -> Value {
        json!({"grant":auth["grant"],"key":auth["key"],"request":fresh(),"target":"1".repeat(32),
        "slot":0,"input_sha256":"b".repeat(64)})
    }
}

#[test]
fn interruption_is_opt_in_for_a_codex_slot_and_cannot_be_added_to_a_live_grant() {
    let f = Fixture::new();
    assert_eq!(
        command(&["--describe".into()]).unwrap()["sessionAuthority"]["interrupt"],
        1
    );
    let grant = f.grant();
    let mut review = f.approval.clone();
    for bad in [Value::Null, json!(false), json!("1"), json!(1), json!([])] {
        review["slots"][0]["interrupt"] = bad;
        assert!(f.call("authorize", &review).is_err());
    }
    review["slots"][0]["interrupt"] = json!(true);
    assert_eq!(f.call("authorize", &review), Err("authority"));
    let renew = json!({"request":fresh(),"grant":grant["grant"],"approval":review,
        "expires":now().unwrap()+4100,"check":true});
    assert_eq!(f.call("renew", &renew), Err("authority"));
    f.call("revoke", &f.control(&grant)).unwrap();
    let mut next = f.successor(&grant);
    next["slots"][0]["interrupt"] = json!(true);
    assert_eq!(f.call("authorize", &next), Err("authority"));

    let mut f = Fixture::new();
    f.approval["slots"][0]["interrupt"] = json!(true);
    let mut other = f.approval.clone();
    other["slots"][0]["agent"] = json!("claude");
    assert_eq!(f.call("authorize", &other), Err("slot"));
    let grant = f.grant();
    assert_eq!(f.grant(), grant);
    let mut request = f.request(&grant);
    request["origin"] = json!([]);
    assert_eq!(f.call("interrupt", &request), Err("input"));
    f.call("revoke", &f.control(&grant)).unwrap();
    let mut next = f.successor(&grant);
    next["slots"][0]
        .as_object_mut()
        .unwrap()
        .remove("interrupt");
    assert_eq!(f.call("authorize", &next), Err("authority"));
    f.call("authorize", &f.successor(&grant)).unwrap();
}

#[test]
fn a_server_choice_is_explicit_and_never_part_of_legacy_slot_bytes() {
    let f = Fixture::new();
    let mut slot = f.approval["slots"][0].clone();
    let old: Slot = serde_json::from_value(slot.clone()).unwrap();
    assert!(serde_json::to_value(old).unwrap().get("server").is_none());
    for bad in [
        Value::Null,
        json!(true),
        json!({}),
        json!({"name":"lab"}),
        json!(["lab", "https://example.test"]),
        json!({"name":"lab","root":"https://example.test","token":true}),
    ] {
        slot["server"] = bad;
        assert!(serde_json::from_value::<Slot>(slot.clone()).is_err());
    }
    slot["server"] = json!({"name":"lab","root":"https://example.test"});
    let pin: Slot = serde_json::from_value(slot.clone()).unwrap();
    assert_eq!(pin.directory(), Err("slot"));
    slot["model"] = json!("org/edge:q4");
    for field in ["account", "effort"] {
        let mut bad = slot.clone();
        bad[field] = json!("high");
        assert_eq!(
            serde_json::from_value::<Slot>(bad).unwrap().directory(),
            Err("slot")
        );
    }
    let parsed: Slot = serde_json::from_value(slot.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(parsed).unwrap()["server"],
        slot["server"]
    );
}

#[test]
fn a_model_guard_cannot_be_added_to_a_default_slot_or_rewritten_on_retry() {
    for pinned in [false, true] {
        let mut f = Fixture::new();
        if pinned {
            f.approval["slots"][0]["model"] = json!("pinned");
        }
        let auth = f.grant();
        let mut request = f.request(&auth);
        request["expected_model"] = json!("different");
        for _ in 0..2 {
            assert_eq!(
                f.call("start", &request).unwrap(),
                json!({"status":"refused"})
            );
        }
        request["expected_model"] = json!("pinned");
        assert_eq!(f.call("start", &request), Err("conflict"));
        request.as_object_mut().unwrap().remove("expected_model");
        assert_eq!(f.call("start", &request), Err("conflict"));
    }
}

#[test]
fn effort_is_an_exact_constraint_on_a_new_worker() {
    let mut f = Fixture::new();
    let slot = &mut f.approval["slots"][0];
    slot["effort"] = json!("high");
    let valid = |row: &Value| {
        serde_json::from_value::<Slot>(row.clone()).is_ok_and(|s| s.directory().is_ok())
    };
    assert!(!valid(slot));
    slot["model"] = json!("fixture");
    assert!(!valid(slot));
    slot["account"] = json!("fixture");
    for level in [json!("high"), json!("persistent")] {
        slot["effort"] = level;
        assert!(valid(slot));
    }
    slot["agent"] = json!("claude");
    assert!(!valid(slot));
    for level in [
        Value::Null,
        json!(true),
        json!(""),
        json!("HIGH"),
        json!("--help"),
    ] {
        slot["effort"] = level;
        assert!(!valid(slot));
    }
    slot["effort"] = json!("high");
    assert!(valid(slot));
    let auth = f.grant();
    for (model, level) in [(true, None), (false, Some("high")), (true, Some("low"))] {
        let mut req = f.request(&auth);
        if model {
            req["expected_model"] = json!("fixture");
        }
        if let Some(level) = level {
            req["expected_effort"] = json!(level);
        }
        for _ in 0..2 {
            assert_eq!(f.call("start", &req).unwrap(), json!({"status":"refused"}));
        }
        req["expected_model"] = json!("fixture");
        req["expected_effort"] = json!("high");
        assert_eq!(f.call("start", &req), Err("conflict"));
    }
}

#[test]
fn sixteen_distinct_targets_keep_the_original_slot_and_grant_limits() {
    let mut f = Fixture::new();
    let slot = f.approval["slots"][0].clone();
    let plan = |count: usize| {
        let rows: Vec<_> = (0..count)
            .map(|n| {
                let mut row = slot.clone();
                row["target"] = json!(format!("{:032x}", (n % 16) + 1));
                row["slot"] = json!(n / 16);
                row
            })
            .collect();
        Value::Array(rows)
    };
    f.approval["slots"] = plan(65);
    assert_eq!(f.call("authorize", &f.approval), Err("scope"));
    f.approval["slots"] = plan(17);
    f.approval["slots"][16]["target"] = json!("f".repeat(32));
    assert_eq!(f.call("authorize", &f.approval), Err("scope"));
    f.approval["slots"] = plan(64);
    let auth = f.grant();
    assert_eq!(f.grant(), auth);
    let mut reordered = f.approval.clone();
    reordered["slots"].as_array_mut().unwrap().swap(0, 15);
    assert_eq!(f.call("authorize", &reordered), Err("authority"));
}

#[test]
fn enrollment_is_exact_and_result_inboxes_do_not_gain_authority() {
    let f = Fixture::new();
    let mut simple = f.approval.clone();
    for field in ["slots", "owner", "per_hour"] {
        simple.as_object_mut().unwrap().remove(field);
    }
    let legacy = f.call("grant", &simple).unwrap();
    assert_eq!(f.call("authorize", &f.approval), Err("authority"));
    assert_eq!(f.call("start", &f.request(&legacy)), Err("authority"));
    let f = Fixture::new();
    let auth = f.grant();
    assert_eq!(f.grant(), auth);
    for (field, substitute) in [
        ("account", "other"),
        ("model", "other"),
        ("agent", "claude"),
    ] {
        let mut changed = f.approval.clone();
        changed["slots"][0][field] = json!(substitute);
        assert_eq!(f.call("authorize", &changed), Err("authority"));
    }
    let mut changed = f.approval.clone();
    changed["owner"] = json!(fresh());
    assert_eq!(f.call("authorize", &changed), Err("scope"));
    changed = f.approval.clone();
    changed["per_hour"] = json!(4);
    assert_eq!(f.call("authorize", &changed), Err("authority"));
    changed = f.approval.clone();
    changed["slots"][0]["command"] = json!("not-an-argument");
    assert_eq!(f.call("authorize", &changed), Err("input"));
}

#[test]
fn cancellation_before_or_after_enrollment_is_terminal() {
    for enroll in [false, true] {
        let f = Fixture::new();
        let auth = enroll.then(|| f.grant());
        let mut close = f.approval.clone();
        close.as_object_mut().unwrap().retain(|k, _| {
            matches!(
                k.as_str(),
                "owner" | "package" | "project" | "generation" | "key"
            )
        });
        for _ in 0..2 {
            assert_eq!(
                f.call("close", &close).unwrap(),
                json!({"status":"revoked"})
            );
        }
        let mut other = close.clone();
        other["key"] = json!(fresh());
        assert_eq!(f.call("close", &other), Err("authority"));
        assert_eq!(f.call("authorize", &f.approval), Err("closed"));
        if let Some(auth) = auth {
            assert_eq!(
                f.call("start", &f.request(&auth)).unwrap(),
                json!({"status":"refused"})
            )
        }
    }
}

#[test]
fn veto_works_before_or_during_rotation_and_unblocking_never_reactivates() {
    for rotating in [false, true] {
        let f = Fixture::new();
        let auth = f.grant();
        let choice = f.choice(&auth);
        if rotating {
            f.call("revoke", &f.control(&auth)).unwrap();
        }
        let next = f.successor(&auth);
        for _ in 0..2 {
            assert_eq!(f.call("suspend", &choice).unwrap()["status"], "suspended")
        }
        let page = f.call("access", &json!({})).unwrap();
        assert_eq!(page["entries"][0]["active"], false);
        assert_eq!(page["entries"][0]["blocked"], true);
        assert!(!page.to_string().contains(auth["key"].as_str().unwrap()));
        assert_eq!(f.call("authorize", &next), Err("closed"));
        let mut fresh_scope = next.clone();
        fresh_scope.as_object_mut().unwrap().remove("previous");
        assert_eq!(f.call("authorize", &fresh_scope), Err("closed"));
        f.call("unblock", &choice).unwrap();
        assert_eq!(f.call("authorize", &next), Err("authority"));
        assert_eq!(f.call("authorize", &f.approval), Err("generation"));
        assert_eq!(
            f.call("start", &f.request(&auth)).unwrap()["status"],
            "refused"
        );
        let later = f.call("authorize", &fresh_scope).unwrap();
        assert_eq!(f.call("suspend", &choice), Err("stale"));
        f.call("suspend", &f.choice(&later)).unwrap();
        assert_eq!(f.call("unblock", &choice), Err("stale"));
    }
}

#[test]
fn original_folder_and_failed_request_are_both_pinned() {
    let f = Fixture::new();
    let auth = f.grant();
    let folder = f.state.path().join("workspace");
    let moved = f.state.path().join("other");
    fs::rename(&folder, &moved).unwrap();
    fs::create_dir(&folder).unwrap();
    assert_eq!(f.call("authorize", &f.approval), Err("authority"));
    let req = f.request(&auth);
    assert_eq!(f.call("start", &req).unwrap()["status"], "refused");
    fs::remove_dir(&folder).unwrap();
    fs::rename(&moved, &folder).unwrap();
    assert_eq!(f.grant(), auth);
    assert_eq!(f.call("start", &req).unwrap()["status"], "refused");
    let mut query = req.clone();
    for k in ["target", "slot"] {
        query.as_object_mut().unwrap().remove(k);
    }
    assert_eq!(f.call("action", &query).unwrap()["status"], "refused");
    query["input_sha256"] = json!("c".repeat(64));
    assert_eq!(f.call("action", &query), Err("conflict"));
    assert_eq!(
        f.call("access", &json!({})).unwrap()["entries"][0]["remaining"],
        8
    );
}

#[test]
fn original_launch_cannot_be_taken_or_rotated_past_a_transfer() {
    let f = Fixture::new();
    let original = f.grant();
    let first = original["grant"].as_str().unwrap();
    let mut second = f.approval.clone();
    second["project"] = json!(fresh());
    let other = f.call("authorize", &second).unwrap();
    let next = other["grant"].as_str().unwrap();
    let launch = fresh();
    let mut db = open(f.state.path(), false).unwrap();
    // Model a launch on a version predating session_claims, including its
    // unsettled reservation. A revoked sender can still be inside native I/O.
    db.execute(
        "UPDATE destinations SET launch=? WHERE root=?",
        params![launch, first],
    )
    .unwrap();
    db.execute(
        "INSERT INTO admissions(request,grant_id,root,input,operation,fingerprint,admitted)
        VALUES(?,?,?,'example','start','example',1)",
        params![launch, first, first],
    )
    .unwrap();
    assert_eq!(attachment::claim(&db, next, &launch), Err("occupied"));
    f.call("revoke", &f.control(&original)).unwrap();
    assert_eq!(attachment::claim(&db, next, &launch), Err("occupied"));
    db.execute(
        "UPDATE admissions SET outcome='{}' WHERE request=?",
        [&launch],
    )
    .unwrap();
    let tx = db.transaction().unwrap();
    attachment::claim(&tx, next, &launch).unwrap();
    assert_eq!(attachment::claim(&tx, next, &launch), Err("slot"));
    tx.rollback().unwrap();
    assert!(!attachment::owns(&db, next, &launch).unwrap());
    attachment::claim(&db, next, &launch).unwrap();
    assert!(attachment::owns(&db, next, &launch).unwrap());
    assert_eq!(
        f.call("authorize", &f.successor(&original)),
        Err("authority")
    );
}

#[test]
fn a_borrowed_worker_is_exclusive_after_rotation_and_expiry_is_latched() {
    let f = Fixture::new();
    let original = f.grant();
    let first = original["grant"].as_str().unwrap();
    let launch = fresh();
    let db = open(f.state.path(), false).unwrap();
    attachment::claim(&db, first, &launch).unwrap();
    f.call("revoke", &f.control(&original)).unwrap();
    let successor = f.call("authorize", &f.successor(&original)).unwrap();
    let mut second = f.approval.clone();
    second["project"] = json!(fresh());
    let other = f.call("authorize", &second).unwrap();
    let next = other["grant"].as_str().unwrap();
    assert_eq!(attachment::claim(&db, next, &launch), Err("occupied"));
    let grant = successor["grant"].as_str().unwrap();
    db.execute("UPDATE scopes SET expires=0 WHERE grant_id=?", [grant])
        .unwrap();
    attachment::claim(&db, next, &launch).unwrap();
    assert!(attachment::owns(&db, next, &launch).unwrap());
    assert!(!attachment::owns(&db, first, &launch).unwrap());
    assert!(
        control(&db, &f.owner, grant, successor["key"].as_str().unwrap())
            .unwrap()
            .0
    );
}

#[test]
fn returning_control_requires_both_revoke_and_known_delivery() {
    use crate::session_control::{available, Resource};
    let f = Fixture::new();
    let state = f.state.path();
    let project = f.approval["project"].as_str().unwrap();
    assert!(available(state, Resource::Project(project)));
    let auth = f.grant();
    let root = auth["grant"].as_str().unwrap();
    let db = open(state, false).unwrap();
    let (launch, session, run) = (fresh(), fresh(), fresh());
    db.execute(
        "INSERT INTO session_claims VALUES(?,?,?,?)",
        params![launch, root, session, run],
    )
    .unwrap();
    let check = |value| {
        for resource in [
            Resource::Project(project),
            Resource::Launch(&launch),
            Resource::Session(&session),
            Resource::Run(&run),
        ] {
            assert_eq!(available(state, resource), value);
        }
        assert!(available(state, Resource::Session(&fresh())));
    };
    check(false);
    let request = fresh();
    db.execute(
        "INSERT INTO admissions(request,grant_id,root,input,operation,fingerprint,admitted)
        VALUES(?,?,?,'example','send','example',1)",
        params![request, root, root],
    )
    .unwrap();
    let discard = || available(state, Resource::Discard(project));
    assert!(!discard());
    let active = Sender::acquire(&db, state, &request).unwrap();
    f.call("revoke", &f.control(&auth)).unwrap();
    assert!(!discard());
    let path = active.path.clone();
    let mut child = {
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("/bin/cat");
        cmd.stdin(Stdio::piped()).stdout(Stdio::null());
        active.guard.inherit(&mut cmd).unwrap();
        cmd.spawn().unwrap()
    };
    // The operator may have exited long ago. A native sender still
    // holding this exact file description prevents even an empty return.
    drop(active);
    assert!(!discard());
    assert!(child.wait().unwrap().success());
    db.execute(
        "UPDATE admissions SET admitted=? WHERE request=?",
        params![now().unwrap(), request],
    )
    .unwrap();
    assert!(!discard());
    db.execute(
        "UPDATE admissions SET admitted=1 WHERE request=?",
        [&request],
    )
    .unwrap();
    assert!(discard());
    check(false);
    // Even an old admission with an unlocked sender file cannot prove
    // the tmux helper for an interrupt has exited after an owner crash.
    db.execute(
        "UPDATE admissions SET operation='interrupt' WHERE request=?",
        [&request],
    )
    .unwrap();
    assert!(!discard());
    db.execute(
        "UPDATE admissions SET operation='send' WHERE request=?",
        [&request],
    )
    .unwrap();
    fs::rename(&path, state.join("held")).unwrap();
    assert!(!discard());
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    assert!(!discard());
    db.execute(
        "UPDATE admissions SET outcome=? WHERE root=?",
        params![json!({"status":"refused"}).to_string(), root],
    )
    .unwrap();
    check(true);
}

#[test]
fn owner_refuses_rotation_of_an_activation_pinned_to_a_control_transfer() {
    let f = Fixture::new();
    let original = f.grant();
    let db = open(f.state.path(), false).unwrap();
    let root = original["grant"].as_str().unwrap();
    db.execute("INSERT INTO pinned_roots VALUES(?)", [root])
        .unwrap();
    assert_eq!(f.grant()["pinned"], true);
    f.call("revoke", &f.control(&original)).unwrap();
    assert_eq!(
        f.call("authorize", &f.successor(&original)),
        Err("authority")
    );
}

#[test]
fn rotation_preserves_window_and_never_issues_two_successors() {
    let f = Fixture::new();
    let auth = f.grant();
    let next = f.successor(&auth);
    assert_eq!(f.call("authorize", &next), Err("authority"));
    f.call("revoke", &f.control(&auth)).unwrap();
    let mut expanded = next.clone();
    expanded["limit"] = json!(9);
    assert_eq!(f.call("authorize", &expanded), Err("authority"));
    let successor = f.call("authorize", &next).unwrap();
    assert_eq!(f.call("authorize", &next).unwrap(), successor);
    f.call("revoke", &f.control(&successor)).unwrap();
    assert!(f.call("authorize", &f.successor(&auth)).is_err());
    let first = f.call("access", &json!({"limit":1})).unwrap();
    let second = f
        .call("access", &json!({"limit":1,"after":first["next"]}))
        .unwrap();
    assert_eq!(first["entries"][0]["grant"], auth["grant"]);
    assert_eq!(second["entries"][0]["grant"], successor["grant"]);
    assert_eq!(second["next"], Value::Null);
    assert_eq!(f.call("access", &json!({"limit":101})), Err("page"));
}
