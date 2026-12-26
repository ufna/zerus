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
    let root = TempDir::new().unwrap();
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
            "compatible":true,"withdrawn":false,"permissions":sample()["permissions"]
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
    let root = TempDir::new().unwrap();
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
    assert_eq!(updated["packages"][0]["publisherSequence"], 3);
    let store = Packages::new(dir, false);
    change(
        &store,
        json!({"action":"rollback","revision":2,"id":NAME,"current":offered.digest}),
    )
    .unwrap();
    let list = send(dir, json!({"action":"list"})).unwrap();
    assert_eq!(list["packages"][0]["withdrawn"], true);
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
    let dir = TempDir::new().unwrap();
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
