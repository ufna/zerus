use super::*;
use serde_json::Value;

type Bot = Worker<FakeAdapter, FakeHost>;

fn command(thread: Option<i64>) -> Value {
    let mut m = json!({"chat":{"type":"supergroup","id":-17,"is_forum":true},
        "from":{"id":7,"is_bot":false,"language_code":"ru-RU"},
        "date":chrono::Utc::now().timestamp(),"message_id":50,"text":"/progress@Test_Bot"});
    if let Some(thread) = thread {
        m["message_thread_id"] = json!(thread);
        m["is_topic_message"] = json!(true);
    }
    json!({"message":m})
}

fn send(w: &mut Bot, update: Value) {
    let id = w.store.offset + 1;
    let event = telegram::decode(&update);
    assert!(matches!(event, Some(Event::Progress(_))));
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![Incoming { id, event }]);
    w.tick().unwrap();
    assert_eq!(load(&w.file).offset, id + 1);
}

fn press(w: &Bot, action: &str) -> Value {
    let api = w.api.as_ref().unwrap();
    let cards = api.cards.borrow();
    let (chat, id, card) = cards.last().unwrap();
    let data = &card
        .buttons
        .iter()
        .flatten()
        .find(|(_, d)| d.rsplit(':').next() == Some(action))
        .unwrap()
        .1;
    assert!(data.len() <= 64);
    let mut m = command(chat.thread())["message"].take();
    m["chat"]["id"] = json!(chat.group());
    if chat.private() {
        m["chat"]["type"] = json!("private");
    }
    m["from"] = json!({"id":3,"is_bot":true});
    m["message_id"] = json!(id);
    json!({"callback_query":{"id":"query","data":data,"from":{"id":7,"is_bot":false,"language_code":"ru"},"message":m}})
}

fn tap(w: &mut Bot, action: &str) {
    let data = press(w, action);
    send(w, data);
}

fn personal(thread: Option<i64>) -> Value {
    let mut m = command(thread);
    m["message"]["chat"] = json!({"type":"private","id":7});
    m["message"]["text"] = json!("/progress");
    m
}

fn setup() -> (tempfile::TempDir, Bot) {
    let (tmp, mut w) = fixture();
    w.store.recover();
    w.store.forums.push(forum(-17, None));
    let link = &mut w.store.links[0];
    link.chat.id = Address::Topic {
        group: -17,
        thread: 12,
    };
    link.chat.topic = Some(TopicTitle::new(None, "First"));
    link.id.machine = "22222222-2222-4333-8444-555555555555".into();
    link.id.selection.session = "11111111-2222-4333-8444-555555555555".into();
    (tmp, w)
}

#[test]
fn group_applies_to_existing_and_new_topics_while_chat_wins_and_resets() {
    let (_tmp, mut w) = setup();
    w.set_update_defaults(Some("design".into()), Some(false))
        .unwrap();
    let changes = Arc::new(AtomicU64::default());
    let signal = changes.clone();
    w.settings_changed = Some(Arc::new(move || {
        signal.fetch_add(1, Ordering::Relaxed);
    }));
    send(&mut w, command(Some(12)));
    let first = w.api.as_ref().unwrap().cards.borrow()[0].clone();
    assert_eq!(first.2.reply_to, Some(50));
    assert!(first.2.text.contains("Эта тема") && first.2.text.contains("Вся группа"));
    assert!(first.2.link.is_some());
    let once = press(&w, "all-on");
    send(&mut w, once.clone());
    assert!(load(&w.file).group_updates[&-17]);
    assert_eq!(changes.load(Ordering::Relaxed), 1);
    assert!(w.store.links[0].cursor.updates_enabled());
    send(&mut w, once);
    assert_eq!(changes.load(Ordering::Relaxed), 1);
    assert_eq!(w.api.as_ref().unwrap().cards.borrow().len(), 2);
    tap(&mut w, "off");
    assert_eq!(w.store.links[0].update_override, Some(false));
    assert!(!w.store.links[0].cursor.updates_enabled());
    let mut new = w.store.links[0].id.clone();
    new.selection.session = "new".into();
    w.attach_topic(
        new,
        &forum(-17, None),
        TopicTitle::new(None, "Next"),
        None,
        None,
    )
    .unwrap();
    assert!(w.store.links[1].cursor.updates_enabled());
    assert!(!w.resolve_updates(&w.store.links[1].id, -99, None));
    let group = serde_json::to_value(w.store.group_rules()).unwrap();
    assert_eq!(group[0]["enabled"], true);
    assert!(group[0].get("group").is_none());
    tap(&mut w, "reset");
    assert_eq!(w.store.links[0].update_override, None);
    assert!(w
        .api
        .as_ref()
        .unwrap()
        .cards
        .borrow()
        .iter()
        .all(|(a, id, c)| *a == first.0 && *id == first.1 && c.link.is_some()));
    tap(&mut w, "all-reset");
    assert!(w.store.group_updates.is_empty());
    assert!(w
        .store
        .links
        .iter()
        .all(|l| !l.cursor.updates_enabled() && l.inbox.is_empty()));
    assert_eq!(changes.load(Ordering::Relaxed), 4);
}

#[test]
fn general_has_no_chat_toggle_and_never_resets_a_session_override() {
    let (_tmp, mut w) = setup();
    w.set_updates(0, "binding", Some(true)).unwrap();
    send(&mut w, command(None));
    let card = w.api.as_ref().unwrap().cards.borrow()[0].2.clone();
    assert!(card.link.is_none() && card.buttons.len() == 1);
    tap(&mut w, "all-off");
    w.store = load(&w.file);
    w.store.recover();
    assert_eq!(w.store.group_updates.get(&-17), Some(&false));
    assert!(w.store.links[0].cursor.updates_enabled());
    assert_eq!(w.store.links[0].update_override, Some(true));
    tap(&mut w, "all-on");
    assert_eq!(w.store.group_updates.get(&-17), Some(&false));
    w.store.forums.clear();
    w.persist().unwrap();
    assert_eq!(w.store.group_updates.len(), 1);
    w.store.links.clear();
    w.persist().unwrap();
    assert!(load(&w.file).group_updates.is_empty());
}

#[test]
fn direct_group_and_private_topic_only_change_the_linked_session() {
    for private in [false, true] {
        let (_tmp, mut w) = fixture();
        w.store.recover();
        let mut u = command(private.then_some(12));
        u["message"]["chat"] = if private {
            w.store.links[0].chat.id = Address::Private {
                owner: 7,
                thread: 12,
            };
            json!({"type":"private","id":7})
        } else {
            json!({"type":"group","id":-17})
        };
        send(&mut w, u);
        assert_eq!(w.api.as_ref().unwrap().cards.borrow()[0].2.buttons.len(), 1);
        tap(&mut w, "on");
        assert_eq!(load(&w.file).links[0].update_override, Some(true));
        tap(&mut w, "reset");
        assert_eq!(load(&w.file).links[0].update_override, None);
        assert!(w.store.group_updates.is_empty());
    }
}

#[test]
fn only_fresh_owner_controls_in_the_exact_chat_can_change_progress() {
    let (_tmp, mut w) = setup();
    for (field, val) in [
        ("forward_origin", json!({"type":"hidden_user"})),
        ("sender_chat", json!({"id":-1})),
        ("via_bot", json!({"id":10})),
    ] {
        let mut u = command(Some(12));
        u["message"][field] = val;
        assert!(telegram::decode(&u).is_none());
    }
    for (field, val) in [
        ("message_id", json!(5)),
        ("date", json!(1)),
        ("text", json!("/progress@other")),
    ] {
        let mut u = command(Some(12));
        u["message"][field] = val;
        send(&mut w, u);
    }
    let mut other = command(Some(12));
    other["message"]["from"]["id"] = json!(8);
    send(&mut w, other);
    assert!(w.api.as_ref().unwrap().cards.borrow().is_empty());
    send(&mut w, command(Some(12)));
    for path in [
        "/from/id",
        "/message/from/id",
        "/message/chat/id",
        "/message/message_id",
        "/message/message_thread_id",
    ] {
        let mut u = press(&w, "all-on");
        *u["callback_query"].pointer_mut(path).unwrap() =
            json!(if path == "/message/chat/id" { -88 } else { 88 });
        send(&mut w, u);
        assert!(w.store.group_updates.is_empty());
    }
    w.store.links[0].key = "rebound".into();
    tap(&mut w, "all-on");
    assert!(w.store.group_updates.is_empty());
    send(&mut w, command(Some(12)));
    w.set_updates(0, "rebound", Some(true)).unwrap();
    tap(&mut w, "off");
    assert_eq!(w.store.links[0].update_override, Some(true));
}

#[test]
fn desktop_group_controls_are_scoped_to_the_current_destination() {
    let (temp, fixture) = setup();
    let host = Host {
        pump: crate::pump::Pump::default(),
        actions: crate::actions::Actions::new(temp.path().join("marks")),
    };
    let mut w = Worker::<Telegram>::new(fixture.file, host, Default::default()).unwrap();
    w.store = fixture.store;
    w.store.forums[0].key = "forum-key".into();
    w.change_group_updates(-17, Some(false));
    let command = |key: &str, enabled| Command::ForumUpdates {
        key: key.into(),
        enabled,
    };
    let s = w.store.links[0].id.selection.clone();
    assert!(matches!(
        w.handle(command("forum-key", None), Some(s)),
        Err(STALE)
    ));
    assert!(matches!(w.handle(command("old", None), None), Err(STALE)));
    let changed = w.handle(command("forum-key", Some(true)), None).unwrap();
    let rendered = serde_json::to_value(changed).unwrap();
    assert_eq!(
        rendered["group_rules"],
        json!([{"key":"forum-key","title":"Forum","enabled":true}])
    );
    assert!(w
        .handle(command("forum-key", None), None)
        .unwrap()
        .group_rules
        .is_empty());
    assert!(load(&w.file).group_updates.is_empty());
}

#[test]
fn a_failed_commit_cannot_acknowledge_or_edit_a_progress_card() {
    let (tmp, mut w) = setup();
    send(&mut w, command(Some(12)));
    let u = press(&w, "all-on");
    let api = w.api.as_ref().unwrap();
    api.incoming.replace(vec![Incoming {
        id: w.store.offset,
        event: telegram::decode(&u),
    }]);
    let old = w.file.clone();
    w.file = tmp.path().to_owned();
    assert_eq!(w.tick(), Err(STATE));
    assert!(w.stopped && w.api.is_none());
    assert!(load(&old).group_updates.is_empty());
}

#[test]
fn private_root_and_new_threads_pick_a_destination_without_routing_input() {
    for thread in [None, Some(21)] {
        let (_tmp, mut w) = setup();
        let card = |w: &Bot| {
            w.api
                .as_ref()
                .unwrap()
                .cards
                .borrow()
                .last()
                .unwrap()
                .clone()
        };
        send(&mut w, personal(thread));
        let (origin, id, first) = card(&w);
        assert!(origin.private() && origin.thread() == thread);
        assert!(first.link.is_none() && first.buttons.len() == 2);
        assert!(first.buttons[0][0].0.contains("Forum"));
        assert!(first.buttons[1][0].0.contains("First"));
        assert!(!format!("{:?}", first.buttons).contains("binding"));
        tap(&mut w, "pick0");
        assert!(card(&w).2.text.contains("Forum\n\n"));
        assert!(w.store.group_updates.is_empty());
        tap(&mut w, "all-on");
        assert!(load(&w.file).group_updates[&-17]);
        tap(&mut w, "back");
        tap(&mut w, "pick1");
        assert!(card(&w).2.text.contains("First"));
        assert!(card(&w).2.link.is_some());
        tap(&mut w, "off");
        assert_eq!(load(&w.file).links[0].update_override, Some(false));
        tap(&mut w, "reset");
        assert_eq!(load(&w.file).links[0].update_override, None);
        assert!(w
            .api
            .as_ref()
            .unwrap()
            .cards
            .borrow()
            .iter()
            .all(|(chat, mid, _)| *chat == origin && *mid == id));
        assert!(w.host.deliveries.borrow().is_empty());
    }
}

#[test]
fn private_picker_pages_recheck_owner_thread_binding_and_target_on_each_tap() {
    let (_tmp, mut w) = setup();
    for n in 0..7 {
        let mut extra = forum(-24 - n, Some("extra"));
        extra.key = format!("forum-{n}");
        extra.project = Some(format!("extra-{n}"));
        extra.title = format!("Group {n}");
        w.store.forums.push(extra);
    }
    let mut visitor = personal(Some(21));
    visitor["message"]["chat"]["id"] = json!(9);
    visitor["message"]["from"]["id"] = json!(9);
    send(&mut w, visitor);
    assert!(w.api.as_ref().unwrap().cards.borrow().is_empty());
    send(&mut w, personal(Some(21)));
    tap(&mut w, "next");
    tap(&mut w, "prev");
    tap(&mut w, "pick0");
    let mut other = press(&w, "all-on");
    other["callback_query"]["message"]["message_thread_id"] = json!(22);
    send(&mut w, other);
    assert!(w.store.group_updates.is_empty());
    w.store.forums[0].key = "replaced".into();
    tap(&mut w, "all-on");
    assert!(w.store.group_updates.is_empty());
    send(&mut w, personal(Some(21)));
    tap(&mut w, "pick0");
    w.store.links[0].chat.id = Address::Private {
        owner: 7,
        thread: 21,
    };
    w.store.links[0].chat.scope = Scope::Session;
    tap(&mut w, "all-on");
    assert!(w.store.group_updates.is_empty());
}

#[test]
fn ordinary_unlinked_private_input_only_gets_guidance_and_does_not_download() {
    let (_tmp, mut w) = setup();
    for (i, thread) in [None, Some(21)].into_iter().enumerate() {
        let mut u = personal(thread);
        let m = &mut u["message"];
        m.as_object_mut().unwrap().remove("text");
        m["photo"] = json!([{"file_id":"fixture","width":40,"height":30,"file_size":42}]);
        let event = telegram::decode(&u);
        assert!(event.is_some());
        w.api.as_ref().unwrap().incoming.replace(vec![Incoming {
            id: 47 + 2 * i as i64,
            event,
        }]);
        w.tick().unwrap();
        let req = profile::Request {
            actor: 7,
            bot: None,
            help: false,
            date: 0,
            russian: false,
            unlinked: Some(Address::Private {
                owner: 7,
                thread: thread.unwrap_or(0),
            }),
        };
        let menu = telegram::menu_body(&req, profile::Role::Owner, &w.store.links);
        assert_eq!(menu["message_thread_id"].as_i64(), thread);
        assert_eq!(menu["disable_notification"], true);
        assert!(menu["text"].as_str().unwrap().contains("Nothing was sent"));
        let followup = Incoming {
            id: w.store.offset,
            event: telegram::decode(&u),
        };
        w.api.as_ref().unwrap().incoming.replace(vec![followup]);
        w.tick().unwrap();
        assert_eq!(w.api.as_ref().unwrap().menus.borrow().len(), i + 1);
    }
    assert!(w.host.deliveries.borrow().is_empty());
    assert!(w.api.as_ref().unwrap().downloads.borrow().is_empty());
    assert!(w.store.links[0].inbox.is_empty());
}
