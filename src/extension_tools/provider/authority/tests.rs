use super::*;
use tempfile::{tempdir, TempDir};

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
