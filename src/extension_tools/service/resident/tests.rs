use super::*;
use sha2::{Digest, Sha256};

pub(super) const BYTES: &[u8] = b"fixture never executes";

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
        pair: None,
        grants: Grants {
            snapshot: false,
            compare: false,
            secondary: None,
            reply: false,
            watch: None,
            observe: true,
            review: true,
            start: false,
            follow: false,
            message: false,
            interrupt: false,
            worktree: false,
        },
        enabled: true,
        epoch: "initial".into(),
        cursor: 1,
        observed: 1,
        observations: vec![],
        due: None,
        output: serde_json::from_value(json!({"state":"01","page":view,"tab":view})).unwrap(),
        pending: None,
        admitted: false,
        launch: None,
        last: None,
        response: None,
        reply_binding: None,
        follow: None,
        turn: None,
        spent_turn: None,
        fault: false,
    }
}

pub(super) fn open(path: &Path) -> Store {
    Store::open(path).unwrap().unwrap()
}

fn propose(entry: &mut Entry, message: &str) -> Result<()> {
    let mut output = entry.output.clone();
    output.intent = Some(protocol::Intent {
        compare: None,
        recipient: None,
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
        assert_eq!(original.journal_state(&changed), Ok(None));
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
        snapshot_sha256: None,
        compare: None,
        comparison: None,
        recipient: None,
        interrupt: None,
        worktree: None,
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
        worktree: None,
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

fn followed(message: Option<follow::Message>) -> Entry {
    let mut entry = initial();
    let token = Uuid::new_v4();
    let source = entry.target.clone();
    entry.target = initial().target;
    entry.target.name = format!("codex/project/service-{token}");
    entry.last = Some(Receipt {
        snapshot_sha256: None,
        compare: None,
        comparison: None,
        recipient: None,
        interrupt: None,
        worktree: None,
        token,
        outcome: Outcome::Accepted,
        start: true,
        session: Some(entry.target.name.clone()),
    });
    entry.grants.review = false;
    entry.follow = Some(follow::Link::Active {
        source,
        launch: Uuid::new_v4(),
        message,
    });
    entry
}

#[test]
fn read_only_follow_cannot_start_send_or_restore_an_old_parent_control() {
    let mut entry = followed(None);
    let Some(follow::Link::Active { source, .. }) = entry.follow.clone() else {
        unreachable!()
    };
    assert!(entry.validate().is_ok());
    let view = entry.view(Some(&entry.epoch));
    assert_eq!(view["follow"], json!({"state":"active"}));
    assert!(!view.to_string().contains(&source.run_id));
    for kind in [
        protocol::Kind::Send,
        protocol::Kind::Start,
        protocol::Kind::Interrupt,
    ] {
        let mut output = entry.output.clone();
        output.intent = Some(protocol::Intent {
            compare: None,
            recipient: None,
            kind,
            text: "A new task".into(),
        });
        assert_eq!(entry.apply(output, true, true), Err("grant"));
    }
    let mut changed = entry.clone();
    changed.target.run_id = source.run_id;
    assert_eq!(changed.validate(), Err("store"));
    let mut changed = entry.clone();
    changed.grants.review = true;
    assert_eq!(changed.validate(), Err("store"));
    let mut changed = entry.clone();
    changed.grants.start = true;
    assert_eq!(changed.validate(), Err("store"));
    changed = entry.clone();
    changed.last = None;
    assert_eq!(changed.validate(), Err("store"));
    entry.enabled = false;
    assert!(entry.validate().is_ok());
    assert!(entry.view(None).get("follow").is_none());
}

fn interrupt_proposal() -> Entry {
    let mut entry = initial();
    entry.grants.interrupt = true;
    entry.observed = 2;
    let turn = "1793000000.5".to_owned();
    entry.turn = Some(turn.clone());
    entry.pending = Some(Offer {
        compare: None,
        recipient: None,
        token: Uuid::new_v4(),
        text: "Change direction".into(),
        start: None,
        interrupt: Some(turn),
    });
    entry.validate().unwrap();
    entry
}

#[test]
fn session_activity_alone_cannot_authorize_an_interrupt() {
    let mut entry = initial();
    let mut output = entry.output.clone();
    output.intent = Some(protocol::Intent {
        compare: None,
        recipient: None,
        kind: protocol::Kind::Interrupt,
        text: "Change direction".into(),
    });
    entry.observed = 2;
    assert_eq!(entry.apply(output.clone(), true, true), Err("grant"));
    entry.grants.interrupt = true;
    assert_eq!(entry.apply(output.clone(), true, true), Err("grant"));
    entry.turn = Some("1793000000.5".into());
    assert_eq!(entry.apply(output.clone(), true, false), Err("grant"));
    assert_eq!(entry.apply(output.clone(), false, true), Err("grant"));
    entry.observed = 1;
    assert_eq!(entry.apply(output, true, true), Err("grant"));
    assert_eq!(entry.validate(), Err("store"));

    let mut entry = interrupt_proposal();
    entry.grants.interrupt = false;
    assert_eq!(entry.validate(), Err("store"));
    entry.grants.interrupt = true;
    entry.turn = Some("1793000000.75".into());
    assert_eq!(entry.validate(), Err("store"));
    let mut entry = interrupt_proposal();
    entry.spent_turn.clone_from(&entry.turn);
    assert_eq!(entry.validate(), Err("store"));
    entry.spent_turn = Some("1793000000.25".into());
    entry.validate().unwrap();
    let mut entry = followed(None);
    entry.grants.interrupt = true;
    assert_eq!(entry.validate(), Err("store"));
}

#[test]
fn interrupt_receipts_remain_turn_bound_through_recovery_and_revocation() {
    for accepted in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = store::path(dir.path());
        let entry = interrupt_proposal();
        let review = entry.review().unwrap();
        assert_eq!(json!(review)["interrupt"], "1793000000.5");
        Store::install(&path, &entry, BYTES).unwrap();
        let mut db = open(&path);
        assert_eq!(approve(&mut db, &entry, review.clone()), Err("review"));
        let mut admitted = entry.clone();
        admitted.admitted = true;
        db.save(&entry, &mut admitted).unwrap();
        assert_eq!(db.journal_state(&admitted), Ok(Some(false)));
        let mut altered = admitted.clone();
        altered.pending.as_mut().unwrap().interrupt = Some("1793000000.75".into());
        assert_eq!(db.journal_state(&altered), Ok(None));
        if accepted {
            db.accept(&admitted).unwrap();
        }
        drop(db);
        let mut db = open(&path);
        update(&mut db, Request::Revoke { pin: admitted.pin }).unwrap();
        let result = db.list().unwrap().remove(0);
        assert!(!result.enabled && result.pending.is_none() && result.turn.is_none());
        assert_eq!(result.spent_turn, review.interrupt);
        let last = json!(result.last);
        assert_eq!(last["interrupt"], "1793000000.5");
        assert_eq!(
            last["outcome"],
            if accepted { "accepted" } else { "unknown" }
        );
        assert_eq!(last["token"], json!(review.token));
    }
}

#[test]
fn a_message_for_the_new_run_needs_named_rights_and_an_explicit_idle_action() {
    let mut source = initial();
    source.grants.review = false;
    source.grants.start = true;
    source.grants.message = true;
    assert_eq!(source.validate(), Err("store"));
    source.grants.follow = true;
    source.validate().unwrap();
    assert_eq!(propose(&mut source, "Review"), Err("grant"));
    for array in [
        json!([true, false, true, true, true]),
        json!([true, false, true, true, false, true]),
    ] {
        let install = json!({"op":"install","id":source.id,"sha256":source.sha256,
            "target":source.target,"module":"sample.wasm","grants":array});
        assert!(serde_json::from_value::<Request>(install).is_err());
    }

    let mut child = followed(Some(follow::Message::Available));
    let mut output = child.output.clone();
    output.intent = Some(protocol::Intent {
        compare: None,
        recipient: None,
        kind: protocol::Kind::Send,
        text: "Review".into(),
    });
    assert_eq!(child.apply(output, true, false), Err("grant"));
    for status in [0, 2, 3] {
        child.observed = status;
        assert_eq!(propose(&mut child, "Review"), Err("grant"));
    }
    child.observed = 1;
    propose(&mut child, "Review").unwrap();
    assert_eq!(propose(&mut child, "Replace"), Err("grant"));
    assert_eq!(child.review().unwrap().text, "Review");
    child.validate().unwrap();
}

#[test]
fn every_message_outcome_consumes_the_opportunity_and_preserves_launch_evidence() {
    for result in [Outcome::Accepted, Outcome::Refused, Outcome::Unknown] {
        let dir = tempfile::tempdir().unwrap();
        let path = store::path(dir.path());
        let mut s = followed(Some(follow::Message::Available));
        let creation = json!(s.last);
        propose(&mut s, "Review").unwrap();
        let token = s.review().unwrap().token;
        Store::install(&path, &s, BYTES).unwrap();
        let mut db = open(&path);
        if result == Outcome::Refused {
            update(&mut db, Request::Reject { pin: s.pin }).unwrap();
        } else {
            let mut admitted = s.clone();
            admitted.admitted = true;
            db.save(&s, &mut admitted).unwrap();
            if result == Outcome::Accepted {
                db.accept(&admitted).unwrap();
            } else {
                // Simulate the original helper exiting and losing its reservation.
                let raw = rusqlite::Connection::open(path.join("services.sqlite3")).unwrap();
                assert_eq!(raw.execute("DELETE FROM journal", []).unwrap(), 1);
            }
            update(&mut open(&path), Request::Revoke { pin: admitted.pin }).unwrap();
        }
        let mut entry = open(&path).list().unwrap().remove(0);
        let reply = entry.view(None);
        assert_eq!(
            reply["follow"],
            json!({"state":"active","message":true,"creation":creation})
        );
        assert_eq!(reply["last"], json!({"outcome":result,"token":token}));
        let mut malformed = json!(entry);
        malformed["follow"]["active"]["message"]["spent"]["recipient"] = json!("primary");
        let invalid: Entry = serde_json::from_value(malformed).unwrap();
        assert_eq!(invalid.validate(), Err("store"));
        assert!(entry.following() && !entry.send_allowed());
        assert_eq!(propose(&mut entry, "Again"), Err("grant"));
        entry.last.as_mut().unwrap().token =
            serde_json::from_value(creation["token"].clone()).unwrap();
        assert_eq!(entry.validate(), Err("store"));
    }
}

#[test]
fn follow_is_optional_and_a_candidate_needs_the_current_creation_receipt() {
    let mut entry = initial();
    assert!(!json!(entry).to_string().contains("follow"));
    entry.grants.follow = true;
    assert_eq!(entry.validate(), Err("store"));
    entry.grants.start = true;
    let dir = tempfile::tempdir().unwrap();
    let path = store::path(dir.path());
    propose(&mut entry, "For a review").unwrap();
    let offer = entry.pending.as_mut().unwrap();
    let token = offer.token;
    let name = format!(
        "codex/{}/service-{token}",
        crate::cli::launch_project(dir.path().to_str().unwrap(), None)
    );
    offer.start = Some(native::Start {
        folder: dir.path().to_str().unwrap().into(),
        account: "native-codex".into(),
        tag: format!("service-{token}"),
        worktree: None,
        directory: crate::state::live_checkout::DirectoryId::capture(dir.path())
            .unwrap()
            .unwrap(),
    });
    Store::install(&path, &entry, BYTES).unwrap();
    let mut db = open(&path);
    let mut admitted = entry.clone();
    admitted.admitted = true;
    admitted.launch = Some(serde_json::from_value(json!({"id":Uuid::new_v4(),"until":1})).unwrap());
    db.save(&entry, &mut admitted).unwrap();
    let mut target = initial().target;
    target.name = name.clone();
    target.conversation_id.clear();
    let mut waiting = admitted.clone();
    waiting.follow = follow::candidate(&admitted, &target).unwrap();
    waiting.pending = None;
    waiting.launch = None;
    waiting.admitted = false;
    waiting.last = Some(Receipt {
        snapshot_sha256: None,
        compare: None,
        comparison: None,
        recipient: None,
        interrupt: None,
        worktree: None,
        token,
        start: true,
        session: Some(name),
        outcome: Outcome::Accepted,
    });
    assert!(waiting.validate().is_ok());
    assert_eq!(waiting.view(None)["follow"], json!({"state":"waiting"}));
    for (field, value) in [
        ("recipient", json!("primary")),
        ("secondary", json!(target)),
    ] {
        let mut malformed = json!(waiting);
        malformed["follow"]["candidate"]["review"][field] = value;
        let invalid: Entry = serde_json::from_value(malformed).unwrap();
        assert_eq!(invalid.validate(), Err("store"));
    }
    let mut corrupted = waiting.clone();
    corrupted.last.as_mut().unwrap().token = Uuid::new_v4();
    assert_eq!(corrupted.validate(), Err("store"));
    let mut next = waiting.clone();
    propose(&mut next, "Another proposal").unwrap();
    assert!(next.follow.is_none());
    assert!(next.validate().is_ok());
    // An expired candidate never follows a later run by the same label.
    assert!(follow::refresh(&db, &mut waiting, false).unwrap());
    assert!(waiting.follow.is_none());
    assert_eq!(waiting.target, entry.target);
    assert!(waiting.validate().is_ok());
}

#[test]
fn separate_placement_needs_the_reviewed_git_details_and_a_distinct_request() {
    let mut entry = initial();
    entry.grants.worktree = true;
    assert_eq!(entry.validate(), Err("store"));
    entry.grants.start = true;
    propose(&mut entry, "Review code").unwrap();
    let token = entry.pending.as_ref().unwrap().token;
    let branch = format!("work-{:.8}", token.to_string());
    let dir = json!({"device":1,"inode":2,"birth":null});
    let source = "/home/example/repo";
    let tree = json!({"folder":format!("{source}-{branch}"),"branch":branch,"common":format!("{source}/.git"),
        "base":"a".repeat(40),"parentDirectory":dir,"commonDirectory":dir});
    let mut plan = json!({"folder":source,"tag":format!("service-{token}"),"directory":dir,
                         "account":"native-codex","worktree":tree});
    entry.pending.as_mut().unwrap().start = Some(serde_json::from_value(plan.clone()).unwrap());
    assert_eq!(entry.validate(), Ok(()));
    let mut mismatch = entry.clone();
    mismatch.grants.worktree = false;
    assert_eq!(mismatch.validate(), Err("store"));
    let mut shared = entry.clone();
    shared
        .pending
        .as_mut()
        .unwrap()
        .start
        .as_mut()
        .unwrap()
        .worktree = None;
    assert_eq!(shared.validate(), Err("store"));
    for (field, invalid) in [
        ("folder", "/home/example/alternate"),
        ("branch", "main"),
        ("base", "HEAD"),
        ("common", "relative"),
    ] {
        plan["worktree"] = tree.clone();
        plan["worktree"][field] = json!(invalid);
        mismatch = entry.clone();
        mismatch.pending.as_mut().unwrap().start =
            Some(serde_json::from_value(plan.clone()).unwrap());
        assert_eq!(mismatch.validate(), Err("store"));
    }

    entry.admitted = true;
    let id = Uuid::new_v4();
    for request in [id, token, Uuid::nil(), Uuid::new_v4()] {
        entry.launch =
            Some(serde_json::from_value(json!({"id":id,"worktree":request,"until":1})).unwrap());
        assert_eq!(
            entry.validate().is_ok(),
            request != id && request != token && !request.is_nil()
        );
    }
    entry.launch = Some(serde_json::from_value(json!({"id":id,"until":1})).unwrap());
    assert_eq!(entry.validate(), Err("store"));
}

#[test]
fn old_installations_keep_shared_folder_placement_and_unchanged_bytes() {
    let grants = json!({"session.observe/1":true,"session.send.review/1":false,
                        "session.start.review/1":true,"session.follow.review/1":true});
    let decoded: Grants = serde_json::from_value(grants.clone()).unwrap();
    assert!(!decoded.worktree);
    assert_eq!(serde_json::to_value(decoded).unwrap(), grants);
    let launch = json!({"id":Uuid::new_v4(),"until":1});
    let decoded: start::Launch = serde_json::from_value(launch.clone()).unwrap();
    assert!(decoded.worktree.is_none());
    assert_eq!(serde_json::to_value(decoded).unwrap(), launch);
}

fn watching() -> Entry {
    let mut entry = initial();
    let mut b = initial().target;
    b.name = "codex/fixture/second".into();
    let mut c = initial().target;
    c.name = "codex/fixture/third".into();
    entry.grants.watch = Some(vec![b, c]);
    entry.observations = vec![2, 1];
    entry
}

#[test]
fn observation_grant_is_ordered_named_and_distinct_from_the_recipient() {
    let mut entry = watching();
    entry.validate().unwrap();
    let raw = json!(entry.grants);
    let parsed: Grants = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(parsed.watch, entry.grants.watch);
    let peers = parsed.watch.unwrap();
    assert_eq!(
        Admission::for_entry(&entry).observers(),
        &[(peers[0].clone(), 2, None), (peers[1].clone(), 1, None)]
    );
    assert!(Admission::for_entry(&initial()).observers().is_empty());
    let mut bad = raw.clone();
    for invalid in [
        Value::Null,
        json!(true),
        json!([null]),
        json!([["name", "session", "run", "conversation"]]),
    ] {
        bad["session.observe.set/1"] = invalid;
        assert!(serde_json::from_value::<Grants>(bad.clone()).is_err());
    }
    for key in ["name", "sessionId", "runId", "conversationId"] {
        for other in [&entry.target, &entry.grants.watch.as_ref().unwrap()[0]] {
            let mut duplicate = raw.clone();
            duplicate["session.observe.set/1"][1][key] = json!(other)[key].clone();
            let grant: Grants = serde_json::from_value(duplicate).unwrap();
            assert!(!watch::scope(&entry.target, &grant));
        }
    }
    for i in [0, 4] {
        let mut grant = entry.grants.clone();
        grant.watch = Some(vec![entry.target.clone(); i]);
        assert!(!grant.valid());
    }
    for key in [
        "session.start.review/1",
        "session.follow.review/1",
        "session.interrupt.review/1",
        "session.follow.message.review/1",
        "session.worktree.review/1",
    ] {
        let mut bad = raw.clone();
        bad[key] = json!(true);
        assert!(!serde_json::from_value::<Grants>(bad).unwrap().valid());
    }
    for sample in [vec![2], vec![0, 1], vec![1, 4], vec![2, 1, 1]] {
        entry.observations = sample;
        assert_eq!(entry.validate(), Err("store"));
    }
    let old = initial();
    assert!(json!(&old.grants).get("session.observe.set/1").is_none());
    assert!(json!(&old).get("observations").is_none());
    assert!(old.view(Some("initial")).get("watch").is_none());
}

#[test]
fn a_status_set_cannot_route_messages_or_generate_them_without_an_action() {
    let mut entry = watching();
    let live = entry.view(Some("initial"));
    assert_eq!(live["watch"][0]["status"], "busy");
    assert_eq!(live["watch"][1]["status"], "idle");
    assert_eq!(live["target"], json!(entry.target));
    assert_eq!(entry.view(None)["watch"][0]["status"], "paused");
    assert_eq!(entry.view(Some("other"))["watch"][0]["status"], "waiting");
    let mut offer = entry.output.clone();
    offer.intent = Some(protocol::Intent {
        compare: None,
        recipient: None,
        kind: protocol::Kind::Send,
        text: "Review".into(),
    });
    assert_eq!(entry.apply(offer.clone(), true, false), Err("grant"));
    entry.observations[0] = 3;
    assert_eq!(entry.apply(offer.clone(), true, true), Err("grant"));
    entry.observations[0] = 2;
    entry.grants.review = false;
    assert_eq!(entry.apply(offer.clone(), true, true), Err("grant"));
    entry.grants.review = true;
    // The guest may legitimately send to the idle primary while observing busy work.
    entry.apply(offer, true, true).unwrap();
    let review = entry.review().unwrap();
    assert_eq!(review.target, entry.target);
    assert_eq!(review.watch, entry.grants.watch);
    let dir = tempfile::tempdir().unwrap();
    let path = store::path(dir.path());
    Store::install(&path, &entry, BYTES).unwrap();
    let mut db = open(&path);
    let mut admitted = entry.clone();
    admitted.admitted = true;
    db.save(&entry, &mut admitted).unwrap();
    assert_eq!(db.journal_state(&admitted), Ok(Some(false)));
    let mut different = admitted.clone();
    different.grants.watch.as_mut().unwrap().reverse();
    assert_eq!(db.journal_state(&different), Ok(None));
    different.grants.watch = None;
    different.observations.clear();
    assert_eq!(db.journal_state(&different), Ok(None));
    assert!(different.review().unwrap() != review);
    assert_eq!(
        update(&mut db, Request::Revoke { pin: admitted.pin }),
        Ok(())
    );
    let entry = db.list().unwrap().remove(0);
    assert!(!entry.enabled);
    assert_eq!(entry.view(None)["watch"][0]["status"], "fault");
}

#[test]
fn replies_need_a_reviewed_message_and_its_original_accepted_journal_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = store::path(dir.path());
    let mut entry = watching();
    assert!(json!(entry.grants).get("session.reply/1").is_none());
    assert!(entry.view(None).get("reply").is_none());
    entry.grants.reply = true;
    for key in [
        "session.start.review/1",
        "session.interrupt.review/1",
        "session.send.review/1",
    ] {
        let mut bad = json!(entry.grants);
        bad[key] = json!(key != "session.send.review/1");
        assert!(!serde_json::from_value::<Grants>(bad).unwrap().valid());
    }
    let mut output = entry.output.clone();
    output.intent = Some(protocol::Intent {
        compare: None,
        recipient: None,
        kind: protocol::Kind::Send,
        text: "Review".into(),
    });
    assert_eq!(entry.apply(output.clone(), true, false), Err("grant"));
    assert_eq!(entry.apply(output, false, true), Err("grant"));
    let token = Uuid::new_v4();
    let text = reply::prompt("Review".into(), token).unwrap();
    entry.pending = Some(Offer {
        compare: None,
        recipient: None,
        token,
        text: text.clone(),
        start: None,
        interrupt: None,
    });
    assert_eq!(entry.validate(), Err("store"));
    entry.reply_binding = Some(reply::Binding::new("ab".repeat(32), &text));
    entry.validate().unwrap();
    assert!(entry.review().unwrap().reply);
    assert_eq!(
        Admission::for_entry(&entry).reply_launch(),
        entry.reply_launch()
    );
    let mut tampered = entry.clone();
    tampered.pending.as_mut().unwrap().token = Uuid::new_v4();
    assert_eq!(tampered.validate(), Err("store"));
    Store::install(&path, &entry, BYTES).unwrap();
    let mut store = open(&path);
    let mut admitted = entry.clone();
    admitted.admitted = true;
    assert_eq!(
        reply::locate(vec![entry.clone()], token, |_, _| true).err(),
        Some("reply")
    );
    assert_eq!(
        reply::locate(vec![admitted.clone()], token, |_, _| true).err(),
        Some("busy")
    );
    assert_eq!(
        reply::locate(vec![admitted.clone()], token, |_, _| false).err(),
        Some("reply")
    );
    store.save(&entry, &mut admitted).unwrap();
    assert!(store.accepted_message(&admitted, token).is_err());
    store.accept(&admitted).unwrap();
    assert_eq!(store.accepted_message(&admitted, token), Ok(text.clone()));
    let mut changed = admitted.clone();
    changed.reply_binding = Some(reply::Binding::new(
        "ab".repeat(32),
        &text.replace("Review", "Other"),
    ));
    assert!(store.accepted_message(&changed, token).is_err());
    assert!(store.accepted_message(&admitted, Uuid::new_v4()).is_err());
    for variant in 0..6 {
        let mut other = admitted.clone();
        match variant {
            0 => other.pin.generation = Uuid::new_v4(),
            1 => other.reply_binding.as_mut().unwrap().launch = "cd".repeat(32),
            2 => other.target.run_id = Uuid::new_v4().to_string(),
            3 => other.grants.watch.as_mut().unwrap().reverse(),
            4 => other.sha256 = "ff".repeat(32),
            _ => other.grants.reply = false,
        }
        assert!(store.accepted_message(&other, token).is_err());
    }
}

pub(super) mod recipients;
