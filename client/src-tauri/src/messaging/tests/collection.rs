use super::*;
use collect::{Action, Control, Delay, Phase};
type Bot = Worker<FakeAdapter, FakeHost>;

pub(super) fn settle(w: &mut Bot) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !w.store.links[0].inbox.is_empty() {
        w.tick().unwrap();
        assert!(Instant::now() < deadline, "collection did not settle");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn poll(w: &mut Bot, batch: Vec<Incoming>) {
    w.api.as_ref().unwrap().incoming.replace(batch);
    w.tick().unwrap();
}
fn forward(mut m: Incoming, id: i64, photo: bool) -> Incoming {
    m.id = id;
    let Some(Event::Message {
        message,
        photo: is_photo,
        forward,
        album,
        file,
        ..
    }) = &mut m.event
    else {
        panic!()
    };
    *message = id + 50;
    *forward = Some("Origin".into());
    *is_photo = photo;
    if photo {
        *album = Some("shared-album".into());
        let file = file.as_mut().unwrap();
        file.name = format!("image-{id}.jpg");
        file.id = format!("private-image-{id}");
    }
    m
}
fn photo(id: i64) -> Incoming {
    forward(file_message(7, -17, "caption"), id, true)
}
fn button(w: &Bot, id: i64, action: Action) -> Incoming {
    let b = &w.store.links[0].batches[0];
    Incoming {
        id,
        event: Some(Event::Control(Control {
            chat: w.store.links[0].chat.id,
            actor: 7,
            message: b.card.unwrap(),
            action,
            bot: None,
            date: 0,
            callback: Some(("callback".into(), b.id.clone(), 3)),
        })),
    }
}

#[test]
fn three_photos_two_forwards_and_comment_make_one_request_and_expiring_receipt() {
    let (_temp, mut w) = fixture();
    poll(
        &mut w,
        vec![
            photo(5),
            photo(6),
            photo(7),
            forward(msg(8, 7, -17), 8, false),
            forward(msg(9, 7, -17), 9, false),
        ],
    );
    assert_eq!(w.store.offset, 10);
    assert_eq!(w.store.links[0].batches.len(), 1);
    let api = w.api.as_ref().unwrap();
    assert_eq!(api.downloads.borrow().len(), 3);
    assert_eq!(api.cards.borrow().len(), 1);
    assert!(api.cards.borrow()[0].2.text.contains("Photos: 3"));
    assert!(api.cards.borrow()[0].2.text.contains("Messages: 2"));
    let deadline = match w.store.links[0].batches[0].phase {
        Phase::Timed(t) => t,
        _ => panic!(),
    };
    w.store.links[0].batches[0].phase = Phase::Timed(deadline - 6000);
    poll(&mut w, vec![msg(10, 7, -17)]);
    assert!(matches!(w.store.links[0].batches[0].phase,Phase::Timed(t) if t>=deadline));
    assert!(w.host.deliveries.borrow().is_empty());
    let saved = std::fs::read_to_string(&w.file).unwrap();
    for secret in ["private-image", "private prompt", "Origin", "caption"] {
        assert!(!saved.contains(secret))
    }
    w.store.links[0].batches[0].expire();
    settle(&mut w);
    let submitted = w.host.deliveries.borrow();
    assert_eq!(submitted.len(), 1);
    assert_eq!(submitted[0].matches("caption").count(), 3);
    assert_eq!(submitted[0].matches("> private prompt").count(), 2);
    assert!(submitted[0].ends_with("Sender’s comment\nprivate prompt"));
    drop(submitted);
    assert_eq!(
        w.host
            .attachments
            .borrow()
            .iter()
            .map(|f| f.name.clone())
            .collect::<Vec<_>>(),
        ["image-5.jpg", "image-6.jpg", "image-7.jpg"]
    );
    let id = w.store.receipts[0].card;
    assert!(w
        .api
        .as_ref()
        .unwrap()
        .cards
        .borrow()
        .iter()
        .all(|c| c.1 == id));
    assert!(w
        .api
        .as_ref()
        .unwrap()
        .cards
        .borrow()
        .last()
        .unwrap()
        .2
        .text
        .contains("accepted"));
    w.store = load(&w.file);
    w.store.recover();
    w.store.receipts[0].delete_at = Some(0);
    poll(&mut w, vec![photo(7)]);
    assert_eq!(w.host.deliveries.borrow().len(), 1);
    assert_eq!(*w.api.as_ref().unwrap().deleted.borrow(), [id]);
}

#[test]
fn hold_resumes_after_restart_and_only_current_sender_and_card_can_submit() {
    let (_temp, mut w) = fixture();
    poll(&mut w, vec![photo(2)]);
    let hold = button(&w, 3, Action::Hold);
    poll(&mut w, vec![hold]);
    w.store = load(&w.file);
    w.store.recover();
    assert_eq!(w.store.links[0].batches[0].phase, Phase::Held);
    for id in 4..=8 {
        let mut bad = button(&w, id, Action::Send);
        let Some(Event::Control(c)) = &mut bad.event else {
            panic!()
        };
        match id {
            4 => c.actor = 42,
            5 => c.message += 1,
            6 => c.callback.as_mut().unwrap().1.push('x'),
            7 => c.callback.as_mut().unwrap().2 += 1,
            _ => {
                c.chat = Address::Topic {
                    group: -17,
                    thread: 23,
                }
            }
        }
        poll(&mut w, vec![bad]);
        assert_eq!(w.store.links[0].batches[0].phase, Phase::Held);
    }
    poll(&mut w, vec![msg(9, 7, -17)]);
    assert_eq!(w.store.links[0].batches[0].phase, Phase::Held);
    let send = button(&w, 10, Action::Send);
    poll(&mut w, vec![send.clone()]);
    settle(&mut w);
    poll(&mut w, vec![send]);
    assert_eq!(w.host.deliveries.borrow().len(), 1);
    assert_eq!(w.api.as_ref().unwrap().answers.borrow().len(), 7);
}

#[test]
fn manual_collection_preserves_both_transcripts_across_retries() {
    let (_temp, mut w) = fixture();
    w.store.collection_delay = Delay::Manual;
    w.store.account.as_mut().unwrap().voice = Some(test_voice());
    w.host.transcript = "voice text".into();
    let note = || note_message(7, Address::Group(-17), 3);
    poll(
        &mut w,
        vec![
            forward(note(), 7, false),
            photo(8),
            forward(note(), 9, false),
        ],
    );
    assert_eq!(w.store.links[0].batches[0].phase, Phase::Held);
    let send = button(&w, 10, Action::Send);
    w.host.refuse.set(true);
    poll(&mut w, vec![send]);
    let limit = Instant::now() + Duration::from_secs(3);
    while !w.store.links[0].batches[0].unavailable {
        assert!(Instant::now() < limit);
        w.tick().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(w.host.deliveries.borrow().is_empty());
    assert_eq!(w.host.speech.lock().unwrap().len(), 2);
    w.store = load(&w.file);
    w.transfers = None;
    w.host.refuse.set(false);
    settle(&mut w);
    assert_eq!(w.host.speech.lock().unwrap().len(), 2);
    assert_eq!(
        w.host.deliveries.borrow()[0]
            .matches("> voice text")
            .count(),
        2
    );
    assert_eq!(w.host.attachments.borrow().len(), 1);
}

#[test]
fn failed_download_holds_everything_until_retry_and_explicit_send() {
    let (_temp, mut w) = fixture();
    w.store.collection_delay = Delay::Manual;
    w.api.as_ref().unwrap().download_failed.set(true);
    poll(&mut w, vec![photo(7)]);
    let limit = Instant::now() + Duration::from_secs(3);
    while w.store.links[0].batches[0].phase != Phase::Retry {
        assert!(Instant::now() < limit);
        w.tick().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    poll(&mut w, vec![msg(8, 7, -17)]);
    w.api.as_ref().unwrap().download_failed.set(false);
    let retry = button(&w, 9, Action::Retry);
    poll(&mut w, vec![retry]);
    assert_eq!(w.store.links[0].batches[0].phase, Phase::Held);
    assert!(w.host.deliveries.borrow().is_empty());
    let send = button(&w, 10, Action::Send);
    poll(&mut w, vec![send]);
    settle(&mut w);
    assert_eq!(w.host.attachments.borrow().len(), 1);
    assert!(w.host.deliveries.borrow()[0].ends_with("private prompt"));
}

#[test]
fn cancel_removes_the_entire_encrypted_collection_and_retires_its_card() {
    let (_temp, mut w) = fixture();
    poll(&mut w, vec![photo(7), photo(8)]);
    let cancel = button(&w, 9, Action::Cancel);
    poll(&mut w, vec![cancel]);
    let stored = load(&w.file);
    assert!(stored.links[0].inbox.is_empty() && stored.links[0].batches.is_empty());
    assert!(w.transfers.is_none());
    assert!(w.host.deliveries.borrow().is_empty());
    assert!(w
        .api
        .as_ref()
        .unwrap()
        .cards
        .borrow()
        .last()
        .unwrap()
        .2
        .buttons
        .is_empty());
}

#[test]
fn refused_forward_keeps_a_safe_actionable_reason_without_replay() {
    let (_temp, mut w) = fixture();
    w.host.denied.set(true);
    poll(&mut w, vec![photo(10)]);
    w.store.links[0].batches[0].expire();
    settle(&mut w);
    w.store = load(&w.file);
    w.store.recover();
    w.host.denied.set(false);
    poll(&mut w, vec![photo(10)]);
    let api = w.api.as_ref().unwrap();
    let cards = api.cards.borrow();
    let (_, id, card) = cards.last().unwrap();
    assert_eq!(*id, cards[0].1);
    assert!(card.text.contains("pending request"));
    assert!(w.host.deliveries.borrow().is_empty());
    assert!(api.deleted.borrow().is_empty());
    use collect::Refusal;
    let cause = Refusal::from_failure(
        "hgs: terminal has a draft, dialog, or unrecognized prompt; private path",
    );
    assert_eq!(cause, Refusal::Terminal);
    assert!(cause.label().contains("Terminal") && !cause.label().contains("private"));
    assert_eq!(Refusal::from_failure("private details"), Refusal::Other);
    assert_eq!(Refusal::from_failure("hgs: agent busy"), Refusal::Busy);
}

#[test]
fn uncertain_delivery_keeps_warning_without_replay_on_restart() {
    let (_temp, mut w) = fixture();
    w.host.uncertain_send.set(true);
    poll(&mut w, vec![forward(msg(10, 7, -17), 10, false)]);
    w.store.links[0].batches[0].expire();
    settle(&mut w);
    w.store = load(&w.file);
    assert!(w.store.valid_collections());
    w.store.recover();
    w.host.uncertain_send.set(false);
    poll(&mut w, vec![forward(msg(10, 7, -17), 10, false)]);
    let api = w.api.as_ref().unwrap();
    assert!(api
        .cards
        .borrow()
        .last()
        .unwrap()
        .2
        .text
        .contains("uncertain"));
    assert!(api.deleted.borrow().is_empty());
    assert!(w.store.receipts.is_empty());
    assert_eq!(w.host.deliveries.borrow().len(), 1);
}

#[test]
fn lone_photo_has_a_short_window_but_forwarded_photos_and_albums_do_not() {
    for (forwarded, album, seconds) in [(false, false, 3), (true, false, 10), (false, true, 10)] {
        let (_temp, mut w) = fixture();
        let mut single = photo(10);
        let Some(Event::Message {
            forward,
            album: group,
            ..
        }) = &mut single.event
        else {
            panic!()
        };
        if !forwarded {
            *forward = None;
        }
        if !album {
            *group = None;
        }
        let start = collect::now();
        poll(&mut w, vec![single]);
        let Phase::Timed(deadline) = w.store.links[0].batches[0].phase else {
            panic!()
        };
        assert!((start..=collect::now()).contains(&(deadline - seconds * 1000)));
        assert!(w.store.valid_collections());
        w.store.links[0].inbox[0].batch = None;
        assert!(!w.store.valid_collections());
    }
}

#[test]
fn manual_command_collects_plain_text_and_voice_until_send() {
    let (_temp, mut w) = fixture();
    let command = |id, action| Incoming {
        id,
        event: Some(Event::Control(Control {
            chat: Address::Group(-17),
            actor: 7,
            message: id,
            action,
            bot: None,
            date: 0,
            callback: None,
        })),
    };
    poll(&mut w, vec![command(7, Action::Hold)]);
    poll(&mut w, vec![msg(8, 7, -17)]);
    assert_eq!(w.store.links[0].batches[0].phase, Phase::Held);
    w.store.account.as_mut().unwrap().voice = Some(test_voice());
    w.host.transcript = "add voice".into();
    let mut voice = note_message(7, Address::Group(-17), 3);
    voice.id = 9;
    poll(&mut w, vec![voice, command(10, Action::Send)]);
    settle(&mut w);
    let deliveries = w.host.deliveries.borrow();
    assert_eq!(deliveries.len(), 1);
    assert!(deliveries[0].ends_with("add voice"));
}

#[test]
fn offline_bursts_split_by_sender_time_but_one_album_stays_together() {
    for album in [false, true] {
        let (_temp, mut w) = fixture();
        w.host.changed.set(true);
        let item = |id| {
            if album {
                photo(id)
            } else {
                forward(msg(id, 7, -17), id, false)
            }
        };
        let mut old = item(8);
        let Some(Event::Message { date, .. }) = &mut old.event else {
            panic!()
        };
        *date -= 100;
        poll(&mut w, vec![old, item(9)]);
        let b = &w.store.links[0].batches;
        if album {
            assert_eq!(b.len(), 1);
            assert_eq!(b[0].count, 2);
        } else {
            assert_eq!(b.len(), 2);
            assert_eq!(b[0].phase, Phase::Ready);
            assert!(matches!(b[1].phase, Phase::Timed(_)));
        }
        assert!(w.host.deliveries.borrow().is_empty());
    }
}

#[test]
fn oversized_album_cannot_send_a_partial_followup_after_restart() {
    let (_temp, mut w) = fixture();
    let mut large = photo(8);
    let Some(Event::Message { file: Some(f), .. }) = &mut large.event else {
        panic!()
    };
    f.size = Some(11 << 20);
    poll(&mut w, vec![large]);
    w.store = load(&w.file);
    assert!(w.store.valid_collections());
    w.store.recover();
    poll(&mut w, vec![photo(9), msg(10, 7, -17)]);
    assert!(w.store.links[0].inbox.is_empty());
    assert!(w.host.deliveries.borrow().is_empty());
    let api = w.api.as_ref().unwrap();
    assert!(api.downloads.borrow().is_empty());
    assert!(api
        .cards
        .borrow()
        .last()
        .unwrap()
        .2
        .text
        .contains("not sent"));
}

#[test]
fn comment_and_forward_wait_in_order_across_restart_and_keep_their_own_cards() {
    let (_temp, mut w) = fixture();
    w.host.pending_input.set(true);
    poll(&mut w, vec![msg(9, 7, -17)]);
    poll(&mut w, vec![forward(msg(10, 7, -17), 10, false)]);
    assert_eq!(w.store.links[0].batches.len(), 2);
    w.store.links[0].batches[1].expire();
    w.tick().unwrap();
    w.tick().unwrap();
    assert_eq!(w.host.probes.get(), 1);
    let queued = load(&w.file);
    assert_eq!(queued.offset, 11);
    assert!(queued.valid_collections());
    assert_eq!(queued.links[0].inbox.len(), 2);
    assert!(queued.links[0].cursor.requests.is_empty());
    assert!(!std::fs::read_to_string(&w.file)
        .unwrap()
        .contains("private prompt"));
    let ids = queued.links[0]
        .batches
        .iter()
        .map(|b| {
            assert_eq!(b.waiting_run.as_deref(), Some("run"));
            b.card.unwrap()
        })
        .collect::<Vec<_>>();
    {
        let api = w.api.as_ref().unwrap();
        let cards = api.cards.borrow();
        for (i, id) in ids.iter().enumerate() {
            let view = &cards.iter().rev().find(|c| c.1 == *id).unwrap().2;
            assert!(view.text.contains("Queued"), "{view:?}");
            assert_eq!(view.reply_to, Some([9, 60][i]));
        }
        assert!(api.sent.borrow().is_empty());
    }
    w.store = queued;
    w.store.recover();
    w.host.pending_input.set(false);
    poll(&mut w, vec![msg(9, 7, -17)]);
    assert_eq!(w.host.deliveries.borrow().len(), 1);
    w.host.pending_input.set(true);
    w.tick().unwrap();
    assert_eq!(w.host.deliveries.borrow().len(), 1);
    w.host.pending_input.set(false);
    w.store.links[0].batches[0].check_after = None;
    w.tick().unwrap();
    w.tick().unwrap();
    let sent = w.host.deliveries.borrow();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], "private prompt");
    assert!(sent[1].contains("Origin"));
    let api = w.api.as_ref().unwrap();
    for id in ids {
        assert_eq!(
            api.cards
                .borrow()
                .iter()
                .filter(|c| c.1 == id && c.2.text.contains("accepted"))
                .count(),
            1
        );
    }
    assert!(w.store.links[0].inbox.is_empty());
    assert!(w.store.links[0].batches.is_empty());
}

#[test]
fn pending_gate_race_restores_only_known_unsent_items_and_honors_cancel_or_run_change() {
    for mode in ["cancel", "changed", "send", "unknown"] {
        let (_temp, mut w) = fixture();
        w.host.gate_race.set(true);
        poll(&mut w, vec![msg(10, 7, -17)]);
        w.tick().unwrap();
        let saved = load(&w.file);
        assert!(saved.links[0].cursor.requests.is_empty());
        assert_eq!(saved.links[0].inbox.len(), 1);
        assert!(saved.links[0].batches[0].card.is_some());
        assert!(!saved.links[0].sending);
        match mode {
            "cancel" => {
                let cancel = button(&w, 11, Action::Cancel);
                poll(&mut w, vec![cancel]);
            }
            "changed" => w.store.links[0].batches[0].waiting_run = Some("previous-run".into()),
            "unknown" => w.host.uncertain_send.set(true),
            _ => {}
        }
        if let Some(b) = w.store.links[0].batches.first_mut() {
            b.check_after = None;
        }
        w.tick().unwrap();
        w.store = load(&w.file);
        w.store.recover();
        w.tick().unwrap();
        assert_eq!(
            w.host.deliveries.borrow().len(),
            usize::from(matches!(mode, "send" | "unknown"))
        );
        assert!(w.store.links[0].inbox.is_empty());
        assert_eq!(w.store.links[0].uncertain, mode == "unknown");
        if mode == "changed" {
            assert!(w
                .api
                .as_ref()
                .unwrap()
                .cards
                .borrow()
                .last()
                .unwrap()
                .2
                .text
                .contains("restarted"));
        }
    }
}

#[test]
fn pending_input_during_speech_keeps_the_transcript_and_releases_the_recognizer() {
    let (_temp, mut w) = fixture();
    voice_inbox(&mut w, "private transcript");
    w.host.speech_hold.store(true, Ordering::Release);
    w.tick().unwrap();
    assert!(w.voice_job.is_some());
    w.host.pending_input.set(true);
    w.tick().unwrap();
    assert_eq!(w.host.probes.get(), 0);
    w.host.speech_hold.store(false, Ordering::Release);
    finish_voice(&mut w);
    assert!(w.host.deliveries.borrow().is_empty());
    assert!(!std::fs::read_to_string(&w.file)
        .unwrap()
        .contains("private transcript"));
    w.store = load(&w.file);
    w.store.recover();
    assert!(w.store.links[0].batches[0].card.is_some());
    w.host.pending_input.set(false);
    settle(&mut w);
    assert_eq!(
        *w.host.deliveries.borrow(),
        vec!["caption\nprivate transcript"]
    );
    assert_eq!(w.host.speech.lock().unwrap().len(), 1);
    assert_eq!(w.api.as_ref().unwrap().downloads.borrow().len(), 1);
}

#[test]
fn a_raced_album_reuses_the_card_and_keeps_all_attachments() {
    let (_temp, mut w) = fixture();
    poll(&mut w, vec![photo(9), photo(10)]);
    let card = w.store.links[0].batches[0].card.unwrap();
    w.host.gate_race.set(true);
    w.store.links[0].batches[0].expire();
    let deadline = Instant::now() + Duration::from_secs(3);
    while w.host.gate_race.get() {
        w.tick().unwrap();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    let saved = load(&w.file);
    assert_eq!(saved.links[0].inbox.len(), 2);
    assert_eq!(saved.links[0].batches[0].card, Some(card));
    assert!(saved.receipts.is_empty());
    w.store.links[0].batches[0].check_after = None;
    settle(&mut w);
    assert_eq!(w.host.deliveries.borrow().len(), 1);
    assert_eq!(w.host.attachments.borrow().len(), 2);
    assert!(w
        .api
        .as_ref()
        .unwrap()
        .cards
        .borrow()
        .iter()
        .all(|c| c.1 == card));
}
