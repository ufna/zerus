use super::*;
use sha2::{Digest, Sha256};

const BYTES: &[u8] = b"fixture never executes";

fn initial() -> Entry {
    let view = json!({"title":"Sample","rows":[],"actions":[]});
    Entry {
        id: "test.service".into(),
        sha256: format!("{:x}", Sha256::digest(BYTES)),
        pin: Pin {
            generation: Uuid::new_v4(),
            revision: 1,
        },
        target: Target {
            name: "codex/fixture/test".into(),
            session_id: Uuid::new_v4().to_string(),
            run_id: Uuid::new_v4().to_string(),
            conversation_id: Uuid::new_v4().to_string(),
        },
        grants: Grants {
            observe: true,
            review: true,
            start: false,
        },
        enabled: true,
        epoch: "initial".into(),
        cursor: 1,
        observed: 1,
        due: None,
        output: serde_json::from_value(json!({"state":"01","page":view,"tab":view})).unwrap(),
        pending: None,
        admitted: false,
        launch: None,
        last: None,
        fault: false,
    }
}

fn open(path: &Path) -> Store {
    Store::open(path).unwrap().unwrap()
}

fn propose(entry: &mut Entry, message: &str) -> Result<()> {
    let mut output = entry.output.clone();
    output.intent = Some(protocol::Intent {
        kind: protocol::Kind::Send,
        text: message.into(),
    });
    entry.apply(output, true, true)
}

#[test]
fn replacing_a_service_during_calculation_discards_the_old_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = store::path(dir.path());
    assert!(Store::open(&path).unwrap().is_none());
    let mut s = initial();
    Store::install(&path, &s, BYTES).unwrap();
    let mut worker = open(&path);
    let lease = worker.lease(&s).unwrap();
    let mut other = open(&path);
    assert!(other.lease(&s).is_err());
    let mut next = s.clone();
    propose(&mut next, "Ready for review").unwrap();
    update(&mut other, Request::Revoke { pin: s.pin.clone() }).unwrap();
    let revoked = other.list().unwrap().remove(0);
    update(&mut other, Request::Retire { pin: revoked.pin }).unwrap();
    let old = s.clone();
    s.pin.generation = Uuid::new_v4();
    Store::install(&path, &s, BYTES).unwrap();
    assert_eq!(worker.save(&old, &mut next), Err("stale"));
    drop(lease);
    assert!(worker.get(&s.pin).unwrap().pending.is_none());
}

#[test]
fn admitted_recovery_is_exact_and_never_uses_an_original_writer() {
    for accepted in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = store::path(dir.path());
        let mut s = initial();
        propose(&mut s, "Ready for review").unwrap();
        Store::install(&path, &s, BYTES).unwrap();
        let mut original = open(&path);
        let mut admitted = s.clone();
        let lease = original.lease(&s).unwrap();
        admitted.admitted = true;
        original.save(&s, &mut admitted).unwrap();
        assert_eq!(original.save(&s, &mut admitted), Err("stale"));
        admitted = original.list().unwrap().remove(0);
        let mut changed = admitted.clone();
        changed.pending.as_mut().unwrap().text.push('x');
        assert!(original.accept(&changed).is_err());
        assert!(original.accepted(&changed).is_err());
        if accepted {
            original.accept(&admitted).unwrap();
        }
        let mut other = open(&path);
        let revoke = || Request::Revoke {
            pin: admitted.pin.clone(),
        };
        assert_eq!(update(&mut other, revoke()), Err("busy"));
        drop(original);
        drop(lease);
        update(&mut other, revoke()).unwrap();
        assert_eq!(update(&mut other, revoke()), Err("stale"));
        let entry = open(&path).list().unwrap().remove(0);
        assert!(entry.pending.is_none() && !entry.admitted && !entry.enabled);
        let receipt = entry.last.unwrap();
        assert_eq!(receipt.token, s.pending.unwrap().token);
        assert!(
            receipt.outcome
                == if accepted {
                    Outcome::Accepted
                } else {
                    Outcome::Unknown
                }
        );
    }
}

#[test]
fn valid_text_needs_a_current_grant_and_a_known_previous_result() {
    let mut s = initial();
    for invalid in ["/model", "!ls", " text", "text ", "a\nb", "abc\u{202e}"] {
        assert_eq!(propose(&mut s, invalid), Err("grant"));
    }
    s.grants.review = false;
    assert_eq!(propose(&mut s, "Review"), Err("grant"));
    s.grants.review = true;
    s.last = Some(Receipt {
        start: false,
        session: None,
        token: Uuid::new_v4(),
        outcome: Outcome::Unknown,
    });
    assert_eq!(propose(&mut s, "Review"), Err("grant"));
    s.last.as_mut().unwrap().outcome = Outcome::Refused;
    propose(&mut s, "Review").unwrap();
    assert!(s.validate().is_ok());
}

#[test]
fn legacy_sends_keep_their_exact_storage_shape_and_cannot_request_a_launch() {
    let mut entry = initial();
    propose(&mut entry, "Ready").unwrap();
    let review = entry.review().unwrap();
    let encoded = serde_json::to_string(&entry).unwrap();
    assert!(!encoded.contains("start") && !encoded.contains("launch"));
    let old: Entry = serde_json::from_str(&encoded).unwrap();
    assert_eq!(encoded, serde_json::to_string(&old).unwrap());
    assert_eq!(
        json!(review),
        json!({"id":entry.id,"sha256":entry.sha256,"target":entry.target,
        "token":entry.pending.unwrap().token,"text":"Ready"})
    );
    let mut entry = initial();
    let mut output = entry.output.clone();
    output.intent = Some(serde_json::from_value(json!({"kind":"start","text":"Review"})).unwrap());
    assert_eq!(entry.apply(output.clone(), true, true), Err("grant"));
    entry.grants.start = true;
    entry.grants.review = false;
    assert_eq!(propose(&mut entry, "Ready"), Err("grant"));
    assert_eq!(entry.apply(output.clone(), true, false), Err("grant"));
    entry.observed = 2;
    assert_eq!(entry.apply(output, true, true), Err("grant"));
    for intent in [
        json!({"kind":"start","text":"Review","folder":"/tmp"}),
        json!({"kind":"run","text":"Review"}),
    ] {
        assert!(serde_json::from_value::<protocol::Intent>(intent).is_err());
    }
}

#[test]
fn a_start_requires_its_own_reservation_even_with_both_grants() {
    let dir = tempfile::tempdir().unwrap();
    let path = store::path(dir.path());
    let mut s = initial();
    s.grants.start = true;
    propose(&mut s, "For a review").unwrap();
    let offer = s.pending.as_mut().unwrap();
    let token = offer.token;
    let plan = native::Start {
        folder: dir.path().to_str().unwrap().into(),
        tag: format!("service-{token}"),
        account: "native-codex".into(),
        directory: crate::state::live_checkout::DirectoryId::capture(dir.path())
            .unwrap()
            .unwrap(),
    };
    offer.start = Some(plan);
    Store::install(&path, &s, BYTES).unwrap();
    let mut db = open(&path);
    assert_eq!(approve(&mut db, &s, s.review().unwrap()), Err("review"));
    let mut admitted = s.clone();
    admitted.admitted = true;
    assert_eq!(admitted.validate(), Err("store"));
    admitted.launch = Some(serde_json::from_value(json!({"id":Uuid::new_v4(),"until":1})).unwrap());
    db.save(&s, &mut admitted).unwrap();
    assert_eq!(db.journal_state(&admitted), Ok(Some(false)));
    let mut changed = admitted.clone();
    changed.launch.as_mut().unwrap().id = Uuid::new_v4();
    assert_eq!(db.journal_state(&changed), Ok(None));
    let mut colliding = changed.clone();
    colliding.launch.as_mut().unwrap().id = token;
    assert_eq!(colliding.validate(), Err("store"));
    db.save(&admitted, &mut changed).unwrap();
    update(&mut db, Request::Revoke { pin: changed.pin }).unwrap();
    let record = db.list().unwrap().remove(0);
    assert!(!record.enabled && !record.admitted && record.launch.is_none());
    let receipt = record.last.unwrap();
    assert!(receipt.start && receipt.outcome == Outcome::Unknown && receipt.session.is_none());
}
