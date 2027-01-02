use super::*;
use std::os::unix::fs::symlink;
use tempfile::tempdir;

mod documents;
mod result_text;

struct Fixture {
    state: tempfile::TempDir,
    owner: String,
    scope: Value,
    auth: Value,
    origin: Origin,
}

impl Fixture {
    fn new() -> Self {
        let state = tempdir().unwrap();
        let owner = fresh();
        let scope = json!({"sha256":"a".repeat(64),"project":fresh(),"generation":fresh(),
          "package":"test.probe","expires":now().unwrap()+3600,"limit":2,"key":fresh()});
        let auth = execute(state.path(), &owner, "grant", scope.to_string().as_bytes()).unwrap();
        let origin = Origin {
            name: "codex/a/b".into(),
            session_id: fresh(),
            run_id: fresh(),
            conversation_id: fresh(),
            launch_id: fresh(),
            machine_id: owner.clone(),
            fingerprint: "a".repeat(64),
        };
        Self {
            state,
            owner,
            scope,
            auth,
            origin,
        }
    }
    fn call(&self, op: &str, data: &Value) -> Result<Value> {
        execute(
            self.state.path(),
            &self.owner,
            op,
            data.to_string().as_bytes(),
        )
    }
    fn lookup(&self) -> Value {
        json!({"grant":self.auth["grant"],"key":self.auth["key"],"request":fresh(),"input_sha256":"b".repeat(64)})
    }
    fn expect(&self, lookup: &Value) -> Result<String> {
        let mut db = open(self.state.path(), false)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        let mut r: Request = serde_json::from_value(lookup.clone()).unwrap();
        r.origin = Some(self.origin.clone());
        let reply = request(&tx, &self.owner, r, false, |_| Some(self.origin.clone()))?;
        tx.commit().unwrap();
        Ok(reply["ticket"].as_str().unwrap().into())
    }
    fn answer(&self, ticket: &str, value: u32) -> Value {
        let mut db = open(self.state.path(), false).unwrap();
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        let reply = result(
            &tx,
            &self.owner,
            Reply {
                ticket: ticket.into(),
                value,
                text: None,
                document: None,
            },
            || Some(self.origin.clone()),
        )
        .unwrap();
        tx.commit().unwrap();
        reply
    }
}

fn report(f: &Fixture, data: Value) -> Result<Value> {
    let mut db = open(f.state.path(), false)?;
    let tx = db.transaction().unwrap();
    let bytes = serde_json::to_vec(&data).unwrap();
    super::documents::frame(&bytes)?;
    let answer = result(&tx, &f.owner, decode(&bytes)?, || Some(f.origin.clone()))?;
    tx.commit().unwrap();
    Ok(answer)
}

#[test]
fn an_inbox_cannot_issue_a_first_input_ticket_even_for_a_verified_process() {
    let mut f = Fixture::new();
    let lookup = f.lookup();
    let established = f.origin.clone();
    f.origin.conversation_id.clear();
    assert_eq!(f.expect(&lookup), Err("authority"));
    assert_eq!(
        f.call("receipt", &lookup).unwrap(),
        json!({"status":"absent","active":true})
    );
    f.origin = established;
    assert!(f.expect(&lookup).is_ok());
}

#[test]
fn grant_response_recovery_neither_changes_the_pin_nor_replenishes_quota() {
    let f = Fixture::new();
    let first = f.lookup();
    let ticket = f.expect(&first).unwrap();
    assert_eq!(f.expect(&first).unwrap(), ticket);
    let next = f.lookup();
    assert_eq!(f.expect(&next), Err("pending"));
    assert_eq!(f.answer(&ticket, 0)["status"], "confirmed");
    let ticket2 = f.expect(&next).unwrap();
    assert_ne!(ticket, ticket2);
    assert_eq!(f.call("grant", &f.scope).unwrap(), f.auth);
    assert_eq!(f.answer(&ticket2, u32::MAX)["status"], "confirmed");
    assert_eq!(f.expect(&f.lookup()), Err("limit"));
    for (field, change) in [
        ("limit", json!(3)),
        ("key", json!(fresh())),
        ("sha256", json!("c".repeat(64))),
        ("generation", json!(fresh())),
    ] {
        let mut other = f.scope.clone();
        other[field] = change;
        assert_eq!(f.call("grant", &other), Err("generation"));
    }
    let mut mutated = first.clone();
    mutated["key"] = json!(fresh());
    assert_eq!(f.call("receipt", &mutated), Err("authority"));
    assert_eq!(
        execute(
            f.state.path(),
            &fresh(),
            "receipt",
            first.to_string().as_bytes()
        ),
        Err("authority")
    );
    assert_eq!(f.call("abandon", &first), Err("settled"));
    assert_eq!(f.call("receipt", &next).unwrap()["value"], u32::MAX);
}

#[test]
fn history_and_abandoned_requests_do_not_authorize_replacements() {
    let f = Fixture::new();
    let first = f.lookup();
    let ticket = f.expect(&first).unwrap();
    for _ in 0..2 {
        assert_eq!(f.call("abandon", &first).unwrap()["status"], "abandoned");
    }
    assert_eq!(f.answer(&ticket, 4)["status"], "closed");
    assert_eq!(f.call("receipt", &first).unwrap()["late"], 4);
    assert_eq!(f.expect(&first), Err("conflict"));
    let next = f.lookup();
    let next_ticket = f.expect(&next).unwrap();
    assert_eq!(f.answer(&ticket, 5)["status"], "closed");
    assert_eq!(f.call("receipt", &next).unwrap()["status"], "waiting");
    f.answer(&next_ticket, 1);
    let control = json!({"grant":f.auth["grant"],"key":f.auth["key"]});
    for _ in 0..2 {
        f.call("revoke", &control).unwrap();
    }
    let history = f.call("receipt", &next).unwrap();
    assert_eq!(
        history,
        json!({"value":1,"status":"confirmed","active":false})
    );
    assert_eq!(f.call("grant", &f.scope), Err("generation"));
    let mut replacement = f.scope.clone();
    replacement["generation"] = json!(fresh());
    replacement["key"] = json!(fresh());
    let other = f.call("grant", &replacement).unwrap();
    let lookup = json!({"grant":other["grant"],"key":other["key"],"request":next["request"],"input_sha256":next["input_sha256"]});
    assert_eq!(f.call("receipt", &lookup).unwrap()["status"], "absent");
}

#[test]
fn expiry_is_terminal_even_after_clock_rollback() {
    let f = Fixture::new();
    let item = f.lookup();
    let ticket = f.expect(&item).unwrap();
    let db = open(f.state.path(), false).unwrap();
    db.execute("UPDATE scopes SET expires=0", []).unwrap();
    assert_eq!(f.answer(&ticket, 2)["status"], "closed");
    db.execute("UPDATE scopes SET expires=?", [now().unwrap() + 3600])
        .unwrap();
    assert_eq!(f.answer(&ticket, 9)["status"], "closed");
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"status":"closed","late":2,"active":false})
    );
    assert_eq!(
        db.query_row("SELECT revoked FROM scopes", [], |r| r.get::<_, bool>(0)),
        Ok(true)
    );
}

#[test]
fn lost_store_and_symbolic_paths_never_produce_absence() {
    let f = Fixture::new();
    let item = f.lookup();
    f.expect(&item).unwrap();
    let db = f.state.path().join("provider-inbox-v1/results.sqlite3");
    let backup = db.with_extension("backup");
    fs::rename(&db, &backup).unwrap();
    assert_eq!(f.call("receipt", &item), Err("store"));
    assert!(!db.exists());
    symlink(&backup, &db).unwrap();
    assert_eq!(f.call("receipt", &item), Err("store"));
    fs::remove_file(&db).unwrap();
    fs::rename(&backup, &db).unwrap();
    symlink("does-not-exist", db.with_extension("sqlite3-journal")).unwrap();
    assert_eq!(f.call("receipt", &item), Err("store"));
}

#[test]
fn strict_wire_refuses_masked_or_malformed_input() {
    assert!(decode::<Reply>(br#"{"ticket":"a","value":2,"value":1}"#).is_err());
    assert!(decode::<Reply>(br#"{"ticket":"a","value":true}"#).is_err());
    assert!(decode::<Reply>(br#"{"ticket":"a","value":1,"name":"operator"}"#).is_err());
    let f = Fixture::new();
    let mut bad = f.scope.clone();
    bad["expires"] = json!(now().unwrap() * 1000);
    assert_eq!(f.call("grant", &bad), Err("scope"));
    bad = f.scope.clone();
    bad["key"] = json!("0".repeat(32));
    assert_eq!(f.call("grant", &bad), Err("scope"));
}

#[test]
fn conflicting_report_after_expiry_cannot_reopen_history() {
    let f = Fixture::new();
    let item = f.lookup();
    let ticket = f.expect(&item).unwrap();
    f.answer(&ticket, 42);
    let db = open(f.state.path(), false).unwrap();
    db.execute("UPDATE scopes SET expires=0", []).unwrap();
    assert_eq!(f.answer(&ticket, 43)["error"], "conflict");
    db.execute("UPDATE scopes SET expires=?", [now().unwrap() + 3600])
        .unwrap();
    assert_eq!(
        f.call("receipt", &item).unwrap(),
        json!({"status":"confirmed","value":42,"active":false})
    );
}
