use super::*;
use access::{Action, Target};
type Bot = Worker<FakeAdapter, FakeHost>;

fn user(id: i64) -> Person {
    Person {
        id,
        name: format!("@member{id}"),
    }
}
fn add(w: &mut Bot, target: impl Fn() -> Target, id: i64, manager: bool) -> String {
    let ticket = w.access(target(), Action::Choose).unwrap().ticket.unwrap();
    let request = w.picker.as_ref().unwrap().request;
    w.shared_user(7, request, user(id));
    w.access(target(), Action::Confirm { ticket, manager })
        .unwrap();
    w.store.grant(0, id).unwrap().key.clone()
}
fn session() -> Target {
    Target::Session(0)
}
fn shared() -> Target {
    Target::Forum(0, None)
}
fn project() -> Target {
    Target::Forum(0, Some("design".into()))
}
fn topic(w: &mut Bot) {
    w.store.forums.push(forum(-20, None));
    let chat = &mut w.store.links[0].chat;
    chat.id = Address::Topic {
        group: -20,
        thread: 6,
    };
    chat.scope = Scope::Global;
    chat.large = true;
    w.pin_access(0).unwrap();
}
fn forwarded(mut msg: Incoming) -> Incoming {
    if let Some(Event::Message { forward, .. }) = &mut msg.event {
        *forward = Some("Channel title".into());
    }
    msg
}
fn tick(w: &mut Bot, u: Incoming) {
    w.api.as_ref().unwrap().incoming.replace(vec![u]);
    w.tick().unwrap();
}

#[test]
fn selection_requires_owner_request_scope_confirmation_and_expiry() {
    let (_temp, mut w) = fixture();
    topic(&mut w);
    let ticket = w.access(shared(), Action::Choose).unwrap().ticket.unwrap();
    let request = w.picker.as_ref().unwrap().request;
    w.shared_user(8, request, user(42));
    w.shared_user(7, request.wrapping_add(1), user(42));
    assert!(w
        .access(shared(), Action::Status)
        .unwrap()
        .candidate
        .is_none());
    w.shared_user(7, request, user(9));
    w.shared_user(7, request, user(42));
    assert_eq!(
        w.access(shared(), Action::Status)
            .unwrap()
            .candidate
            .unwrap()
            .id,
        9
    );
    let confirm = || Action::Confirm {
        ticket: ticket.clone(),
        manager: false,
    };
    assert!(w.access(session(), confirm()).is_err());
    assert!(w.store.grant(0, 9).is_none());
    w.picker.as_mut().unwrap().expires = Instant::now();
    assert!(w.access(shared(), confirm()).is_err());
    assert!(w.store.grant(0, 9).is_none());
    add(&mut w, shared, 8, false);
    assert!(w.access(shared(), confirm()).is_err());
}

#[test]
fn inherited_lists_are_live_and_a_new_group_cannot_claim_old_topics() {
    let (_temp, mut w) = fixture();
    topic(&mut w);
    let chat = w.store.links[0].chat.id;
    let key = add(&mut w, shared, 8, false);
    assert!(w.access(project(), Action::Status).unwrap().inherited);
    assert!(w.access(session(), Action::Status).unwrap().inherited);
    assert_eq!(w.store.accepts(chat, 8), Some(0));
    w.access(project(), Action::Customize).unwrap();
    assert_eq!(w.store.accepts(chat, 8), None);
    add(&mut w, project, 9, false);
    w.access(session(), Action::Customize).unwrap();
    add(&mut w, session, 10, false);
    assert_eq!(w.store.accepts(chat, 9), None);
    assert_eq!(w.store.accepts(chat, 7), Some(0));
    w.access(session(), Action::Inherit).unwrap();
    assert_eq!(w.store.accepts(chat, 10), None);
    assert_eq!(w.store.accepts(chat, 9), Some(0));
    w.access(project(), Action::Inherit).unwrap();
    w.store = load(&w.file);
    assert_eq!(w.store.accepts(chat, 9), None);
    assert_eq!(w.store.accepts(chat, 8), Some(0));
    w.access(shared(), Action::Remove { key }).unwrap();
    assert_eq!(w.store.accepts(chat, 8), None);
    add(&mut w, shared, 11, false);
    w.store.forums[0].key = "replacement".into();
    assert_eq!(w.store.accepts(chat, 11), None);
}

#[test]
fn forwarded_text_and_media_require_the_real_sender_and_survive_restart_once() {
    for actor in [7, 8] {
        let (_temp, mut w) = fixture();
        if actor != 7 {
            add(&mut w, session, 8, false);
        }
        tick(&mut w, forwarded(msg(8, 9, -17)));
        assert!(w.host.deliveries.borrow().is_empty());
        w.host.changed.set(true);
        let message = forwarded(file_message(actor, -17, "one\ntwo"));
        tick(&mut w, message.clone());
        assert!(!std::fs::read_to_string(&w.file)
            .unwrap()
            .contains("Channel title"));
        w.store = load(&w.file);
        w.store.recover();
        w.host.changed.set(false);
        tick(&mut w, message);
        assert!(w.host.deliveries.borrow().is_empty());
        w.store.links[0].batches[0].expire();
        super::collection::settle(&mut w);
        assert_eq!(w.host.deliveries.borrow().len(), 1);
        let text = &w.host.deliveries.borrow()[0];
        assert!(text.contains("Channel title") && text.ends_with("\n> one\n> two"));
        assert_eq!(w.host.attachments.borrow().len(), 1);
    }
}

#[test]
fn revoking_a_grant_cancels_pending_files_even_after_regrant_and_restart() {
    let (_temp, mut w) = fixture();
    let key = add(&mut w, session, 8, false);
    w.host.changed.set(true);
    let mut old = file_message(8, -17, "old");
    old.id = 8;
    if let Some(Event::Message { date, .. }) = &mut old.event {
        *date = 1;
    }
    tick(&mut w, old);
    assert!(w.store.links[0].inbox.is_empty());
    tick(&mut w, forwarded(file_message(8, -17, "private")));
    let mut pending = w.store.links[0].inbox[0].clone();
    pending.grant = None;
    assert!(w
        .api
        .as_ref()
        .unwrap()
        .inbox_key(&w.store.links[0])
        .unwrap()
        .for_batch(pending.batch.clone())
        .open(&pending)
        .is_err());
    w.access(session(), Action::Remove { key }).unwrap();
    add(&mut w, session, 8, false);
    w.store = load(&w.file);
    assert!(w.store.links[0].inbox.is_empty());
    w.host.changed.set(false);
    w.tick().unwrap();
    assert!(w.api.as_ref().unwrap().downloads.borrow().is_empty());
}

#[test]
fn forwarded_voice_is_quoted_after_transcription_and_revocation_cancels_speech() {
    for revoke in [false, true] {
        let (_temp, mut w) = fixture();
        let key = add(&mut w, session, 8, false);
        voice_inbox(&mut w, "line 1\nline 2");
        w.host.speech_hold.store(true, Ordering::Release);
        tick(&mut w, forwarded(note_message(8, Address::Group(-17), 3)));
        assert!(w.voice_job.is_some());
        if revoke {
            w.access(session(), Action::Remove { key }).unwrap();
            assert!(w.voice_job.is_none());
            assert!(load(&w.file).links[0].inbox.is_empty());
        }
        w.host.speech_hold.store(false, Ordering::Release);
        finish_voice(&mut w);
        if !revoke {
            w.store.links[0].batches[0].expire();
            super::collection::settle(&mut w);
        }
        if revoke {
            assert!(w.host.deliveries.borrow().is_empty())
        } else {
            assert!(w.host.deliveries.borrow()[0].ends_with("\n> caption\n> line 1\n> line 2"))
        }
    }
}

#[test]
fn manager_must_still_be_an_admin_and_can_only_manage_guests_in_the_exact_thread() {
    let (_temp, mut w) = fixture();
    topic(&mut w);
    let chat = w.store.links[0].chat.id;
    let mut sibling = w.store.links[0].clone();
    sibling.chat.id = Address::Topic {
        group: -20,
        thread: 45,
    };
    sibling.key = "other".into();
    sibling.id.selection.session = "other".into();
    w.store.links.push(sibling);
    let key = add(&mut w, shared, 8, true);
    add(&mut w, shared, 10, false);
    let cmd = |actor, target, allow| access::Management {
        actor,
        chat,
        target: user(target),
        allow,
        bot: Some("test_bot".into()),
        message: 100,
        date: chrono::Utc::now().timestamp() + 1,
    };
    assert!(w.manage(cmd(10, 9, true)).unwrap().is_none());
    w.api.as_ref().unwrap().no_network.set(true);
    w.manage(cmd(8, 9, true)).unwrap();
    assert!(w.store.grant(0, 9).is_none());
    w.api.as_ref().unwrap().no_network.set(false);
    let mut wrong = cmd(8, 9, true);
    wrong.bot = Some("other_bot".into());
    assert!(w.manage(wrong).unwrap().is_none());
    let update = Incoming {
        id: 8,
        event: Some(Event::Manage(cmd(8, 9, true))),
    };
    tick(&mut w, update.clone());
    tick(&mut w, update);
    assert_eq!(w.api.as_ref().unwrap().sent.borrow().len(), 1);
    w.store = load(&w.file);
    assert!(w.store.grant(0, 9).is_some());
    assert!(w.store.grant(1, 9).is_none());
    assert!(w.manage(cmd(9, 11, true)).unwrap().is_none());
    assert!(w.manage(cmd(8, 7, false)).unwrap().is_none());
    w.manage(cmd(8, 10, false)).unwrap();
    assert!(w.store.grant(0, 10).is_some());
    w.manage(cmd(8, 9, false)).unwrap();
    assert!(w.store.grant(0, 9).is_none());
    w.manage(cmd(8, 9, true)).unwrap();
    w.access(
        shared(),
        Action::Manage {
            key,
            enabled: false,
        },
    )
    .unwrap();
    assert!(load(&w.file).grant(0, 9).is_none());
    assert!(w.store.grant(0, 8).is_some());
    assert!(w.manage(cmd(8, 9, true)).unwrap().is_none());
}

#[test]
fn moving_a_topic_retires_inherited_access_before_downloading_queued_files() {
    let (_temp, mut w) = fixture();
    topic(&mut w);
    add(&mut w, shared, 8, false);
    let chat = w.store.links[0].chat.id;
    w.host.changed.set(true);
    let mut u = file_message(8, -20, "pending");
    if let Some(Event::Message { chat: address, .. }) = &mut u.event {
        *address = chat;
    }
    tick(&mut w, u);
    assert_eq!(w.store.links[0].inbox.len(), 1);
    w.host.moved.set(true);
    w.host.changed.set(false);
    w.tick().unwrap();
    w.store = load(&w.file);
    assert!(w.store.links[0].inbox.is_empty());
    assert_eq!(w.store.accepts(chat, 8), None);
    assert_eq!(w.store.accepts(chat, 7), Some(0));
    assert!(w.api.as_ref().unwrap().downloads.borrow().is_empty());
}

#[test]
fn revoking_one_of_two_collectors_retires_only_their_card_and_content() {
    let (_temp, mut w) = fixture();
    let key = add(&mut w, session, 8, false);
    tick(&mut w, forwarded(msg(8, 8, -17)));
    tick(&mut w, forwarded(msg(9, 7, -17)));
    let drafts = &w.store.links[0].batches;
    assert_eq!(drafts.len(), 2);
    let guest_card = drafts[0].card.unwrap();
    let owner_card = drafts[1].card.unwrap();
    w.access(session(), Action::Remove { key }).unwrap();
    w.store = load(&w.file);
    w.store.recover();
    assert!(w.store.valid_collections());
    let l = &w.store.links[0];
    assert_eq!(l.batches.len(), 1);
    assert_eq!(l.batches[0].card, Some(owner_card));
    assert_eq!(l.inbox.len(), 1);
    assert_eq!(w.store.receipts[0].card, guest_card);
    tick(&mut w, msg(10, 7, -17));
    w.store.links[0].batches[0].expire();
    super::collection::settle(&mut w);
    assert_eq!(
        w.host.deliveries.borrow()[0]
            .matches("private prompt")
            .count(),
        2
    );
}

#[test]
fn the_private_menu_respects_guest_grants_project_moves_and_the_operator_identity() {
    use profile::{Request, Role};
    let (_temp, mut w) = fixture();
    topic(&mut w);
    w.access(project(), Action::Customize).unwrap();
    add(&mut w, project, 23, true);
    add(&mut w, project, 24, false);
    let date = chrono::Utc::now().timestamp() + 2;
    let request = |actor| Request {
        actor,
        unlinked: None,
        date,
        help: false,
        russian: false,
        bot: Some("TEST_bot".into()),
    };
    for (actor, role) in [
        (7, Role::Owner),
        (23, Role::Manager),
        (24, Role::Member),
        (25, Role::Visitor),
    ] {
        assert_eq!(w.menu_role(&request(actor), date), Ok(Some(role)));
    }
    let mut stale = request(23);
    stale.date -= 60;
    assert_eq!(w.menu_role(&stale, date), Ok(Some(Role::Visitor)));
    w.host.moved.set(true);
    assert_eq!(w.menu_role(&request(23), date), Ok(Some(Role::Visitor)));
    assert_eq!(w.menu_role(&request(24), date), Ok(Some(Role::Visitor)));
    let mut other = request(7);
    other.bot = Some("other_bot".into());
    assert_eq!(w.menu_role(&other, date), Ok(None));
    assert_eq!(w.menu_role(&request(7), date + 601), Ok(None));
}
