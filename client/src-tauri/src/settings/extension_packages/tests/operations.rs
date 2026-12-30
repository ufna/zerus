use super::publisher::{edition_request, now, sign_request, signed};
use super::*;
use crate::settings::extension_packages::operation::{execute, reply};
use std::path::Path;

const NAME: &str = "orbit.fleet-review";

fn send(dir: &Path, request: Value) -> Result<Value> {
    execute(request.to_string().as_bytes(), dir)
}

fn signed_input(mut request: Value) -> Value {
    let proof = request.as_object_mut().unwrap().remove("proof").unwrap();
    request.as_object_mut().unwrap().remove("acceptNextKey");
    request["text"] = proof["text"].clone();
    request["publicKey"] = proof["publicKey"].clone();
    request
}

#[test]
fn commands_bind_the_current_revision_and_digest_and_install_disabled() {
    let root = ProfileDir::new();
    let dir = root.path().join("fresh");
    let list = json!({"action":"list"});
    assert_eq!(
        send(&dir, list.clone()).unwrap(),
        json!({"apiVersion":1,"revision":0,"packages":[]})
    );
    assert!(!dir.exists());
    let first = EXAMPLE.replace(ID, NAME);
    let next = first.replace("0.1.0", "0.2.0");
    let offer = package(&first, 0, None);
    let digest = offer["digest"].as_str().unwrap();
    let result = send(&dir, offer.clone()).unwrap();
    assert_eq!(result["revision"], 1);
    assert_eq!(
        result["packages"][0],
        json!({
            "id":NAME,"version":"0.1.0","digest":digest,"enabled":false,
            "compatible":true,"withdrawn":false,"blocked":false,"rollbackBlocked":false,"permissions":sample()["permissions"]
        })
    );
    assert_eq!(send(&dir, offer.clone()), Err(Error::Stale));
    let toggle = |action: &str, revision: u64, digest: &str| json!({"action":action,"id":NAME,"revision":revision,"digest":digest});
    assert_eq!(
        send(&dir, toggle("enable", 1, &"0".repeat(64))),
        Err(Error::Stale)
    );
    assert_eq!(
        send(&dir, toggle("enable", 1, digest)).unwrap()["packages"][0]["enabled"],
        true
    );
    assert_eq!(
        send(&dir, toggle("disable", 2, digest)).unwrap()["packages"][0]["enabled"],
        false
    );
    assert_eq!(
        send(&dir, toggle("enable", 3, digest)).unwrap()["packages"][0]["enabled"],
        true
    );
    assert_eq!(
        send(&dir, package(&next, 4, Some(&"f".repeat(64)))),
        Err(Error::Stale)
    );
    let mut changed = package(&next, 4, Some(digest));
    changed["digest"] = json!(digest);
    assert_eq!(send(&dir, changed), Err(Error::Stale));
    let updated = send(&dir, package(&next, 4, Some(digest))).unwrap();
    assert_eq!(updated["revision"], 5);
    assert_eq!(updated["packages"][0]["version"], "0.2.0");
    assert_eq!(updated["packages"][0]["enabled"], false);
    assert!(updated["packages"][0].get("rollbackWithdrawn").is_none());
    assert_eq!(send(&dir, list).unwrap(), updated);
    let snapshot = Packages::new(&dir, false).read().unwrap();
    assert_eq!(
        snapshot.packages[0].previous.as_ref().unwrap().digest,
        digest
    );
    assert_eq!(Packages::new(&dir, true).read().unwrap().revision, 0);
}

#[test]
fn signed_editions_bind_authority_and_block_warned_copies_after_desktop_rollback() {
    let root = ProfileDir::new();
    let dir = root.path();
    let first = EXAMPLE.replace(ID, NAME);
    let next = first.replace("0.1.0", "0.2.0");
    let previous = Preview::parse(&first).unwrap();
    let offered = Preview::parse(&next).unwrap();
    let current = Some(previous.digest.as_str());
    let initial = signed_input(edition_request(&first, 0, None, (1, None), 1, now()));
    assert_eq!(
        send(dir, signed_input(signed(&first, 0, None, 1))),
        Err(Error::Publisher)
    );
    assert_eq!(
        send(
            dir,
            signed_input(edition_request(&first, 0, None, (1, None), 1, now() - 7200))
        ),
        Err(Error::Expired)
    );
    let mut wrong = initial.clone();
    wrong["digest"] = json!(offered.digest);
    assert_eq!(send(dir, wrong), Err(Error::Stale));
    let saved = send(dir, initial.clone()).unwrap();
    assert_eq!(saved["packages"][0]["publisherKey"], initial["publicKey"]);
    assert_eq!(saved["packages"][0]["publisherSequence"], 1);
    let attempt = |seed, seq| signed_input(edition_request(&next, 1, current, seed, seq, now()));
    assert_eq!(send(dir, attempt((1, None), 1)), Err(Error::Sequence));
    assert_eq!(send(dir, attempt((1, Some(2)), 2)), Err(Error::Publisher));
    assert_eq!(send(dir, attempt((2, None), 2)), Err(Error::Publisher));
    assert_eq!(send(dir, package(&next, 1, current)), Err(Error::Publisher));
    let mut update = package(&next, 1, current);
    let edition = Catalog::build(
        "orbit".into(),
        vec![offered.clone()],
        vec![previous.clone()],
    )
    .unwrap();
    sign_request(&mut update, edition, (1, None), 3, now());
    let updated = send(dir, signed_input(update)).unwrap();
    assert_eq!(updated["packages"][0]["withdrawn"], false);
    assert_eq!(updated["packages"][0]["rollbackWithdrawn"], true);
    assert_eq!(updated["packages"][0]["rollbackBlocked"], false);
    let status = send(dir, json!({"action":"incidentstatus"})).unwrap();
    assert_eq!(status["packages"], updated["packages"]);
    assert_eq!(updated["packages"][0]["publisherSequence"], 3);
    let store = Packages::new(dir, false);
    change(
        &store,
        json!({"action":"rollback","revision":2,"id":NAME,"current":offered.digest}),
    )
    .unwrap();
    let list = send(dir, json!({"action":"list"})).unwrap();
    assert_eq!(list["packages"][0]["withdrawn"], true);
    assert!(list["packages"][0].get("rollbackWithdrawn").is_none());
    assert_eq!(
        send(
            dir,
            json!({"action":"enable","revision":3,"id":NAME,"digest":previous.digest})
        ),
        Err(Error::Withdrawn)
    );
    assert_eq!(send(dir, json!({"action":"list"})).unwrap(), list);
}

#[test]
fn requests_are_bounded_and_fail_closed_without_echoing_input() {
    let dir = ProfileDir::new();
    for raw in [
        r#"{"action":"list","action":"list"}"#,
        r#"{"action":"list","text":"private"}"#,
        r#"{"action":"list","id":null}"#,
        r#"["list"]"#,
        r#"{"action":"remove","revision":1,"id":"private"}"#,
        r#"{"action":"enable","revision":1,"id":"private","digest":"x","text":"x"}"#,
        r#"{"action":"install","revision":0,"id":"private","digest":"x","text":"{}","publicKey":null}"#,
        r#"{"action":"install","revision":0,"revision":0,"id":"private","digest":"x","text":"{}"}"#,
        r#"{"action":"update","revision":0,"id":"private","digest":"x","text":"{}"}"#,
        r#"{"action":"list"} {"action":"list"}"#,
    ] {
        let result = execute(raw.as_bytes(), dir.path());
        assert_eq!(result, Err(Error::Invalid), "{raw}");
        let mut output = vec![];
        assert_eq!(reply(result, &mut output), 1);
        assert_eq!(
            serde_json::from_slice::<Value>(&output).unwrap(),
            json!({"apiVersion":1,"error":"invalid"})
        );
    }
    let mut input = std::io::repeat(b' ');
    assert_eq!(execute(&mut input, dir.path()), Err(Error::Limit));
    for (field, value) in [
        ("publicKey", Value::Null),
        ("current", Value::Null),
        ("digest", json!("A".repeat(64))),
        ("acceptNextKey", json!("x")),
    ] {
        let mut req = package(EXAMPLE, 0, None);
        req[field] = value;
        assert_eq!(send(dir.path(), req), Err(Error::Invalid));
    }
    assert_eq!(
        send(Path::new("relative"), json!({"action":"list"})),
        Err(Error::Storage)
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

fn journal(pin: &str, issued: u64, clear: bool, revision: u64, reviewer: u8) -> Value {
    incident_for(ID, "0.1.0", pin, issued, clear, revision, reviewer)
}
fn incident_for(
    id: &str,
    version: &str,
    pin: &str,
    issued: u64,
    clear: bool,
    revision: u64,
    reviewer: u8,
) -> Value {
    use ed25519_dalek::{Signer, SigningKey};
    use zerus_extension_contract::incidents::Bulletin;
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
    let operator = SigningKey::from_bytes(&[5; 32]);
    let review = SigningKey::from_bytes(&[reviewer; 32]);
    let op = hex(operator.verifying_key().as_bytes());
    let re = hex(review.verifying_key().as_bytes());
    let event = json!({"at":1000,"case":7,"id":id,"version":version,"digest":pin,"action":"block","reason":"privacy"});
    let mut events = vec![event.clone()];
    if clear {
        let mut next = event;
        next["reason"] = json!("false-alarm");
        next["action"] = json!("clear");
        next["at"] = json!(1001);
        events.push(next);
    }
    let bulletin = json!({"schema":1,"issuedAt":issued,"expiresAt":issued+3600,"events":events});
    let bytes = Bulletin::parse(&bulletin.to_string())
        .unwrap()
        .signing_bytes(&op, &re)
        .unwrap();
    let text =
        json!({"bulletin":bulletin,"operatorSignature":hex(&operator.sign(&bytes).to_bytes()),
        "reviewerSignature":hex(&review.sign(&bytes).to_bytes())})
        .to_string();
    json!({"action":"incidents","revision":revision,"apply":true,"text":text,"sha256":storage::checksum(text.as_bytes()),"operator":op,"reviewer":re})
}

#[test]
fn emergency_hold_arriving_during_review_protects_install_enable_update_and_rollback() {
    let dir = ProfileDir::new();
    let path = dir.path();
    let store = Packages::new(path, false);
    let pin = Preview::parse(EXAMPLE).unwrap().digest;
    let at = now() - 60;
    let install = package(EXAMPLE, 0, None);
    let mut req = journal(&pin, at, false, 0, 9);
    req["apply"] = json!(false);
    assert_eq!(send(path, req.clone()).unwrap()["mode"], "review");
    assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    req["apply"] = json!(true);
    send(path, req.clone()).unwrap();
    assert_eq!(send(path, install), Err(Error::Stale));
    assert_eq!(send(path, package(EXAMPLE, 1, None)), Err(Error::Blocked));
    assert_eq!(send(path, req), Err(Error::Stale));
    assert_eq!(
        send(path, journal(&pin, at, false, 1, 9)),
        Err(Error::Sequence)
    );
    assert_eq!(
        send(path, journal(&pin, at + 1, true, 1, 8)),
        Err(Error::Publisher)
    );
    assert_eq!(
        send(path, journal(&"b".repeat(64), at + 1, false, 1, 9)),
        Err(Error::Sequence)
    );
    let clear = journal(&pin, at + 1, true, 1, 9);
    send(path, clear).unwrap();
    send(path, package(EXAMPLE, 2, None)).unwrap();
    change(&store, control("enable", 3, &pin)).unwrap();

    let other = ProfileDir::new();
    let path = other.path();
    let store = Packages::new(path, false);
    change(&store, package(EXAMPLE, 0, None)).unwrap();
    change(&store, control("enable", 1, &pin)).unwrap();
    let response = send(path, journal(&pin, at, false, 2, 9)).unwrap();
    assert_eq!(response["packages"][0]["blocked"], true);
    assert_eq!(response["packages"][0]["enabled"], true);
    change(&store, control("disable", 3, &pin)).unwrap();
    assert_eq!(
        change(&store, control("enable", 4, &pin)),
        Err(Error::Blocked)
    );
    let fixed = EXAMPLE.replace("0.1.0", "0.1.1");
    let report = send(path, package(&fixed, 4, Some(&pin))).unwrap();
    assert_eq!(report["packages"][0]["rollbackBlocked"], true);
    let updated = Preview::parse(&fixed).unwrap().digest;
    let reopened = Packages::new(path, false);
    assert_eq!(
        change(&reopened, control("rollback", 5, &updated)),
        Err(Error::Blocked)
    );
    change(&reopened, control("remove", 5, &updated)).unwrap();
    let older = EXAMPLE.replace("0.1.0", "0.0.9");
    let old = Preview::parse(&older).unwrap().digest;
    change(&reopened, package(&older, 6, None)).unwrap();
    assert_eq!(
        send(path, package(EXAMPLE, 7, Some(&old))),
        Err(Error::Blocked)
    );
    assert_eq!(
        send(path, json!({"action":"incidentstatus"})).unwrap()["revision"],
        7
    );
}

#[test]
fn invalid_authority_or_expired_admission_cannot_initialize_a_profile() {
    let dir = ProfileDir::new();
    let pin = Preview::parse(EXAMPLE).unwrap().digest;
    let at = now();
    for time in [at - 7200, at + 7200] {
        assert_eq!(
            send(dir.path(), journal(&pin, time, false, 0, 7)),
            Err(Error::Expired)
        );
    }
    let mut req = journal(&pin, at, false, 0, 7);
    req["reviewer"] = req["operator"].clone();
    assert_eq!(send(dir.path(), req), Err(Error::Publisher));
    let mut req = journal(&pin, at, false, 0, 7);
    let text = req["text"]
        .as_str()
        .unwrap()
        .replace("privacy", "integrity");
    req["sha256"] = json!(storage::checksum(text.as_bytes()));
    req["text"] = json!(text);
    assert_eq!(send(dir.path(), req), Err(Error::Publisher));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn blocking_an_extension_freezes_jobs_without_trapping_the_installation() {
    let dir = ProfileDir::new();
    let path = dir.path();
    let text = include_str!("../../../../../../crates/extension-contract/examples/board.json");
    let digest = Preview::parse(text).unwrap().digest;
    let id = "ember.board";
    send(path, package(text, 0, None)).unwrap();
    send(
        path,
        json!({"action":"enable","id":id,"digest":digest,"revision":1}),
    )
    .unwrap();
    let call = |action: &str, revision: u64, extra: Value| {
        let mut req = json!({"api":"board.tasks/1","action":action,"id":id,"digest":digest,"packageRevision":2,
            "task":"sample","requestId":uuid::Uuid::new_v4().to_string(),"revision":revision});
        req.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        send(path, json!({"action":"board","text":req.to_string()})).unwrap();
    };
    call("create", 0, json!({"title":"Draft","assignee":"Editor"}));
    call("start", 1, json!({}));
    call(
        "job",
        2,
        json!({"attempt":1,"stage":1,"job":{"op":"enqueue","recipe":"manifest/1","sha256":"c".repeat(64)}}),
    );
    send(
        path,
        incident_for(id, "1.0.0", &digest, now() - 60, false, 2, 9),
    )
    .unwrap();
    let read =
        json!({"api":"board.tasks/1","action":"list","id":id,"digest":digest,"packageRevision":3});
    assert_eq!(
        send(path, json!({"action":"board","text":read.to_string()})),
        Err(Error::Permissions)
    );
    send(
        path,
        json!({"action":"disable","id":id,"digest":digest,"revision":3}),
    )
    .unwrap();
    change(
        &Packages::new(path, false),
        json!({"action":"remove","id":id,"current":digest,"revision":4}),
    )
    .unwrap();
}
