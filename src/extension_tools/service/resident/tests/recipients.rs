use super::*;

fn dual() -> Entry {
    let mut entry = watching();
    let mut other = initial().target;
    other.name = "codex/fixture/recipient".into();
    entry.grants.reply = true;
    entry.grants.secondary = Some(other);
    entry.pair = Some(watch::Pair {
        primary: "ab".repeat(32),
        secondary: "cd".repeat(32),
    });
    entry.observations.insert(0, 1);
    entry.validate().unwrap();
    entry
}

pub(in super::super) fn proposed(slot: Recipient) -> Entry {
    let mut s = dual();
    let token = Uuid::new_v4();
    let text = reply::prompt("Check the change".to_owned(), token).unwrap();
    let launch = match slot {
        Recipient::Primary => "ab",
        Recipient::Secondary => "cd",
    };
    s.reply_binding = Some(reply::Binding::new(launch.repeat(32), &text));
    s.pending = Some(Offer {
        compare: None,
        recipient: Some(slot),
        token,
        text,
        start: None,
        interrupt: None,
    });
    s.validate().unwrap();
    s
}

#[test]
fn secondary_requires_a_distinct_named_target_and_both_message_grants() {
    let e = dual();
    let mut raw = json!(e.grants);
    let key = "session.send.secondary.review/1";
    assert!(serde_json::from_value::<Grants>(raw.clone())
        .unwrap()
        .valid());
    for name in [
        "session.reply/1",
        "session.observe/1",
        "session.send.review/1",
    ] {
        let mut bad = raw.clone();
        bad[name] = json!(false);
        assert!(!serde_json::from_value::<Grants>(bad).unwrap().valid());
    }
    for bad in [
        Value::Null,
        json!(true),
        json!(1),
        json!(["a", "b", "c", "d"]),
    ] {
        raw[key] = bad;
        assert!(serde_json::from_value::<Grants>(raw.clone()).is_err());
    }
    let mut missing = e.clone();
    missing.pair = None;
    assert_eq!(missing.validate(), Err("store"));
    for target in std::iter::once(&e.target).chain(e.grants.watch.iter().flatten()) {
        let mut duplicate = e.clone();
        duplicate.grants.secondary = Some(target.clone());
        assert_eq!(duplicate.validate(), Err("store"));
    }
    let mut full = e;
    full.grants.watch.as_mut().unwrap().push(initial().target);
    assert!(!full.grants.valid());
}

#[test]
fn routes_are_explicit_and_never_derived_from_an_observation_index() {
    for invalid in [
        Value::Null,
        json!(1),
        json!("codex/fixture/recipient"),
        json!("watch"),
        json!({"secondary":null}),
    ] {
        assert!(serde_json::from_value::<protocol::Intent>(
            json!({"kind":"send","recipient":invalid,"text":"msg"})
        )
        .is_err());
    }
    let mut single = watching();
    let mut both = dual();
    let mut output = both.output.clone();
    output.intent = Some(
        serde_json::from_value(json!({"kind":"send","recipient":"secondary","text":"msg"}))
            .unwrap(),
    );
    assert_eq!(single.apply(output.clone(), true, true), Err("grant"));
    assert!(single.destination(Some(Recipient::Secondary)).is_err());
    assert!(both.destination(None).is_err());
    assert_eq!(propose(&mut both, "msg"), Err("grant"));
    assert_eq!(both.apply(output.clone(), true, false), Err("grant"));
    assert_eq!(both.apply(output.clone(), false, true), Err("grant"));
    for (i, code) in [(0, 2), (0, 3), (1, 3), (2, 3)] {
        let mut unavailable = both.clone();
        unavailable.observations[i] = code;
        assert_eq!(unavailable.apply(output.clone(), true, true), Err("grant"));
    }
    assert!(watch::available(&both)); // The first read-only participant is busy.
    let view = both.view(Some("initial"));
    assert_eq!(view["secondary"]["status"], "idle");
    assert_eq!(view["watch"][0]["status"], "busy");
    assert_eq!(view["watch"].as_array().unwrap().len(), 2);
    assert_eq!(view["secondary"]["target"], json!(both.grants.secondary));
    assert_ne!(view["secondary"]["target"], view["watch"][0]["target"]);
}

#[test]
fn admission_and_recovery_pin_each_recipient_and_the_other_launch() {
    for (slot, other) in [
        (Recipient::Primary, Recipient::Secondary),
        (Recipient::Secondary, Recipient::Primary),
    ] {
        let s = proposed(slot);
        let token = s.pending.as_ref().unwrap().token;
        let dest = s.destination(Some(slot)).unwrap();
        let counterpart = s.destination(Some(other)).unwrap();
        let permit = Admission::for_entry(&s);
        assert_eq!(permit.observers().len(), 3);
        assert_eq!(&permit.observers()[0].0, counterpart);
        assert_ne!(permit.observers()[0].2.as_deref(), permit.reply_launch());
        assert!(permit.observers()[1..]
            .iter()
            .all(|(_, _, pin)| pin.is_none()));
        let mut tampered = s.clone();
        tampered.pending.as_mut().unwrap().recipient = Some(other);
        assert_eq!(tampered.validate(), Err("store"));
        let dir = tempfile::tempdir().unwrap();
        let path = store::path(dir.path());
        Store::install(&path, &s, BYTES).unwrap();
        let mut store = open(&path);
        let mut admitted = s.clone();
        admitted.admitted = true;
        store.save(&s, &mut admitted).unwrap();
        assert_eq!(
            reply::locate(vec![admitted.clone()], token, |t, _| t == dest).err(),
            Some("busy")
        );
        assert_eq!(
            reply::locate(vec![admitted.clone()], token, |t, _| t == counterpart).err(),
            Some("reply")
        );
        store.accept(&admitted).unwrap();
        assert!(store.accepted_message(&admitted, token).is_ok());
        for mutation in 0..5 {
            let mut changed = admitted.clone();
            match mutation {
                0 => changed.pending.as_mut().unwrap().recipient = Some(other),
                1 => {
                    changed.grants.secondary.as_mut().unwrap().session_id =
                        Uuid::new_v4().to_string()
                }
                2 => changed.pair.as_mut().unwrap().secondary = "ef".repeat(32),
                3 => changed.pair.as_mut().unwrap().primary = "ef".repeat(32),
                _ => changed.grants.watch.as_mut().unwrap().reverse(),
            }
            assert_eq!(store.journal_state(&changed), Ok(None));
            assert_eq!(store.accepted_message(&changed, token), Err("reply"));
        }
        finish(&mut store, &admitted, Outcome::Accepted, true).unwrap();
        let closed = store.list().unwrap().remove(0);
        assert!(!closed.enabled);
        assert_eq!(closed.last.unwrap().recipient, Some(slot));
    }
}
