//! The voice composer against `tray/src/speech/SpeechComposer.cpp`.
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use zerus_client_core::attachments::{Attachment, Draft};
use zerus_client_core::drafts::StoredDraft;
use zerus_client_core::voice;
use zerus_client_core::voice_composer::{self, *};

const MACHINE: &str = "11111111-2222-4333-8444-555555555555";

fn id(n: u64) -> String {
    format!("00000000-0000-4000-8000-{n:012x}")
}

struct Driver {
    composer: VoiceComposer,
    saves: VecDeque<(u64, String, StoredDraft)>,
    calls: VecDeque<(u64, Call)>,
    loads: VecDeque<(u64, String)>,
    inserts: VecDeque<(u64, String, String, u64)>,
    polls: VecDeque<u64>,
    asks: VecDeque<Ask>,
    other: Vec<Effect>,
}

fn target() -> Target {
    Target {
        key: "local\nclaude/p/fix".into(),
        host: String::new(),
        session: "claude/p/fix".into(),
        run: "run-1".into(),
        conversation: "conv-1".into(),
        available: true,
        ..Target::default()
    }
}

fn preferences() -> Preferences {
    Preferences {
        machine_id: MACHINE.into(),
        profile_id: "local".into(),
        ..Preferences::default()
    }
}

impl Driver {
    fn new(target: Target, preferences: Preferences) -> Driver {
        Self::with_draft(target, preferences, None)
    }

    fn with_draft(target: Target, preferences: Preferences, draft: Option<StoredDraft>) -> Driver {
        let next = Arc::new(AtomicU64::new(0));
        let mut driver = Driver {
            composer: VoiceComposer::new(move || id(next.fetch_add(1, Ordering::SeqCst) + 1)),
            saves: VecDeque::new(),
            calls: VecDeque::new(),
            loads: VecDeque::new(),
            inserts: VecDeque::new(),
            polls: VecDeque::new(),
            asks: VecDeque::new(),
            other: Vec::new(),
        };
        let effects = driver.composer.update(target, true, preferences);
        driver.take(effects);
        let (token, _) = driver.loads.pop_front().unwrap();
        let effects = driver.composer.loaded(token, draft);
        driver.take(effects);
        driver
    }

    fn take(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Save { token, key, draft } => self.saves.push_back((token, key, *draft)),
                Effect::Call { token, call } => self.calls.push_back((token, call)),
                Effect::Load { token, key, .. } => self.loads.push_back((token, key)),
                Effect::Insert {
                    token,
                    text,
                    id,
                    revision,
                } => self.inserts.push_back((token, text, id, revision)),
                Effect::PollLater { token } => self.polls.push_back(token),
                Effect::Ask(ask) => self.asks.push_back(ask),
                other => self.other.push(other),
            }
        }
    }

    fn expire(&mut self) {
        let ticket = self.shown().countdown.expect("three-second countdown");
        assert!(!self.shown().send_enabled);
        let effects = self.composer.countdown_elapsed(ticket, elapsed());
        self.take(effects);
        assert!(self
            .composer
            .countdown_elapsed(ticket, elapsed())
            .is_empty());
    }

    fn save(&mut self, ok: bool) -> StoredDraft {
        let (token, _, draft) = self.saves.pop_front().expect("a save");
        let effects = self.composer.saved(token, ok);
        self.take(effects);
        draft
    }

    fn call(&mut self) -> (u64, Call) {
        self.calls.pop_front().expect("a call")
    }

    fn answer(&mut self, token: u64, reply: Result<Value, String>) {
        let reply = reply.map(|value| value.as_object().cloned().unwrap());
        let effects = self.composer.answered(token, reply);
        self.take(effects);
    }

    fn profiles(&mut self, reply: Value) {
        let (token, call) = self.call();
        assert!(
            matches!(&call, Call::Voice { payload, .. } | Call::Speech { payload } if payload["action"].as_str().unwrap().ends_with("profiles"))
        );
        self.answer(token, Ok(reply));
    }

    fn shown(&self) -> Shown {
        voice_composer::shown(&self.composer, false)
    }
}

fn providers() -> Value {
    json!({"schema": 1, "features": ["voice_video"], "computers": [{"machine_id": MACHINE, "name": "arch",
        "profiles": [{"id": "local", "name": "Whisper", "available": true, "profile_revision": 3},
                     {"id": "cloud", "available": true}]}]})
}

fn elapsed() -> std::time::Instant {
    std::time::Instant::now() + std::time::Duration::from_secs(3)
}

fn pcm(seconds: usize) -> Vec<u8> {
    vec![1u8; seconds * 32000]
}

fn accepted(message: &str) -> Value {
    json!({"schema": 1, "message": {"id": message, "run_id": "run-1", "conversation_id": "conv-1"}})
}

#[test]
fn send_while_recording_saves_then_sends_once() {
    let mut driver = Driver::new(target(), preferences());
    let effects = driver.composer.press();
    driver.take(effects);
    assert!(driver.other.contains(&Effect::Record {
        video: false,
        microphone: String::new()
    }));
    assert_eq!(driver.composer.state(), State::Starting);
    driver.profiles(providers());
    let effects = driver.composer.started();
    driver.take(effects);
    driver.composer.elapsed(2);
    let shown = driver.shown();
    assert_eq!(shown.voice_label, "Finish (0:02)");
    assert_eq!(
        shown.hint.as_deref(),
        Some("Recording. Space starts a 3-second countdown. Esc keeps a preview.")
    );
    assert_eq!(shown.providers[0].label, "arch / Whisper");
    // Send while recording: stop, save, then send.
    let effects = driver.composer.press();
    driver.take(effects);
    assert!(driver
        .other
        .contains(&Effect::StopRecorder { video: false }));
    let effects = driver.composer.recorded(pcm(2), None);
    driver.take(effects);
    assert!(driver.calls.is_empty());
    let recording = driver.save(true);
    assert_eq!(recording.label, "Voice message (claude/p/fix)");
    assert_eq!(recording.draft.attachments[0].name, "voice.wav");
    assert_eq!(recording.form_state["submitted"], false);
    assert_eq!(recording.form_state["kind"], "voice_message");
    // The submit is checkpointed before anything is sent.
    assert!(driver.calls.is_empty());
    driver.expire();
    let checkpoint = driver.save(true);
    assert_eq!(checkpoint.form_state["submitted"], true);
    assert_eq!(driver.composer.state(), State::Submitting);
    let message = driver.composer.id().to_owned();
    let (token, call) = driver.call();
    let Call::Voice {
        session, payload, ..
    } = call
    else {
        panic!("voice call")
    };
    assert_eq!(session, "claude/p/fix");
    assert_eq!(payload["action"], "submit");
    assert_eq!(payload["request_id"], message.as_str());
    assert_eq!(payload["expected_run_id"], "run-1");
    assert_eq!(
        payload["speech"],
        json!({"machine_id": MACHINE, "profile_id": "local", "profile_revision": 3})
    );
    assert_eq!(payload["audio"], voice::audio(&pcm(2)));
    driver.answer(token, Ok(accepted(&message)));
    assert!(driver
        .other
        .iter()
        .any(|effect| matches!(effect, Effect::Message { .. })));
    let cleared = driver.save(true);
    assert!(cleared.draft.attachments.is_empty());
    assert_eq!(driver.composer.state(), State::Idle);
}

#[test]
fn without_a_confirmed_provider_send_keeps_the_recording_for_review() {
    let mut driver = Driver::new(target(), Preferences::default());
    let effects = driver.composer.press();
    driver.take(effects);
    let effects = driver.composer.started();
    driver.take(effects);
    // Providers are still loading: Send stops to preview instead.
    let effects = driver.composer.press();
    driver.take(effects);
    let effects = driver.composer.recorded(pcm(1), None);
    driver.take(effects);
    driver.save(true);
    assert_eq!(driver.composer.state(), State::Preview);
    assert!(driver.saves.is_empty() && driver.calls.len() == 1);
    assert_eq!(
        driver.composer.notice().1,
        "Review the transcription provider before sending. The recording is kept."
    );
    driver.profiles(providers());
    assert!(driver.shown().send_enabled);
    assert!(driver.shown().countdown.is_none());
    assert!(driver.calls.is_empty());
}

fn pinned() -> Preferences {
    Preferences {
        profile_revision: 3,
        ..preferences()
    }
}

fn short_recording(target: Target, prefs: Preferences, escape: bool) -> Driver {
    let mut d = Driver::new(target, prefs);
    let effects = d.composer.press();
    d.take(effects);
    let effects = d.composer.started();
    d.take(effects);
    let effects = if escape {
        d.composer.stop_recording(true)
    } else {
        d.composer.finish_recording()
    };
    d.take(effects);
    let effects = d.composer.recorded(vec![1; MIN_PCM_BYTES], None);
    d.take(effects);
    d
}

#[test]
fn short_recording_uses_the_original_countdown_for_the_exact_saved_service() {
    for before_save in [true, false] {
        let mut d = short_recording(target(), pinned(), false);
        let (token, Call::Voice { payload, .. }) = d.call() else {
            panic!()
        };
        assert_eq!(payload["preferred_machine_id"], MACHINE);
        assert_eq!(payload["action"], "profiles");
        assert!(payload.get("audio").is_none());
        if before_save {
            d.answer(token, Ok(providers()));
            assert!(d.shown().countdown.is_none());
        }
        let saved = d.save(true);
        let speech = json!({"machine_id":MACHINE,"profile_id":"local","profile_revision":3});
        assert_eq!(saved.form_state["speech"], speech);
        let ticket = d.shown().countdown.unwrap();
        if !before_save {
            assert!(d.shown().checking_providers);
            assert!(d.composer.selected_profile().is_empty());
            d.answer(token, Ok(providers()));
            assert_eq!(d.shown().countdown, Some(ticket));
        }
        assert!(d.saves.is_empty() && d.calls.is_empty());
        d.expire();
        assert!(d.calls.is_empty());
        d.save(true);
        let (_, Call::Voice { payload, .. }) = d.call() else {
            panic!()
        };
        assert_eq!(payload["action"], "submit");
        assert_eq!(payload["speech"], speech);
        assert_eq!(payload["expected_conversation_id"], "conv-1");
        assert!(d.calls.is_empty());
    }
}

#[test]
fn discovering_other_computers_never_replaces_the_confirmed_provider() {
    let mut d = short_recording(target(), pinned(), false);
    d.save(true);
    let ticket = d.shown().countdown.unwrap();
    let mut first = providers();
    first["preferred_only"] = json!(true);
    d.profiles(first);
    let selected = d.composer.selected_profile();
    let (token, Call::Voice { payload, .. }) = d.call() else {
        panic!()
    };
    assert_eq!(payload["action"], "profiles");
    assert!(payload.get("preferred_machine_id").is_none());
    let mut all = providers();
    all["computers"][0]["profiles"][0]["profile_revision"] = json!(4);
    let mut other = all["computers"][0].clone();
    other["machine_id"] = json!(id(99));
    all["computers"].as_array_mut().unwrap().push(other);
    d.answer(token, Ok(all));
    assert_eq!(d.shown().providers.len(), 4);
    assert_eq!(d.shown().countdown, Some(ticket));
    assert_eq!(d.composer.selected_profile(), selected);
    assert!(d.saves.is_empty() && d.calls.is_empty());
}

#[test]
fn a_late_or_changed_service_cannot_rearm_or_redirect_a_short_recording() {
    for case in [
        "stop",
        "deadline",
        "switch",
        "error",
        "revision",
        "missing",
        "settings",
        "edit",
        "recipient",
    ] {
        let mut d = short_recording(target(), pinned(), false);
        d.save(true);
        let ticket = d.shown().countdown.unwrap();
        let mut reply = Ok(providers());
        match case {
            "stop" => d.composer.cancel_countdown(),
            "deadline" => d.expire(),
            "switch" => {
                let effects = d.composer.leaving_session(&target());
                assert!(matches!(
                    effects.as_slice(),
                    [Effect::BackgroundFailure { .. }]
                ));
            }
            "error" => reply = Err("offline".into()),
            "revision" => {
                reply.as_mut().unwrap()["computers"][0]["profiles"][0]["profile_revision"] =
                    json!(4)
            }
            "missing" => reply.as_mut().unwrap()["computers"][0]["machine_id"] = json!(id(99)),
            _ => {
                let mut current = target();
                let mut prefs = pinned();
                match case {
                    "edit" => current.draft_revision = Some(5),
                    "recipient" => current.conversation = "conv-2".into(),
                    "settings" => prefs.profile_revision = 4,
                    _ => unreachable!(),
                }
                let effects = d.composer.update(current, true, prefs);
                d.take(effects);
            }
        }
        let (token, _) = d.call();
        d.answer(token, reply);
        assert_eq!(d.shown().countdown, None, "{case}");
        assert!(d.composer.countdown_elapsed(ticket, elapsed()).is_empty());
        assert_eq!(d.composer.state(), State::Preview);
        if case == "deadline" {
            assert!(d.shown().review_provider && d.shown().send_enabled);
        }
        assert!(
            d.calls.is_empty()
                && d.saves
                    .iter()
                    .all(|(_, _, draft)| draft.form_state["submitted"] == false)
        );
    }
}

#[test]
fn a_short_recording_still_needs_an_eligible_finish_and_successful_save() {
    for (target, prefs, escape, saved) in [
        (target(), pinned(), true, true),
        (target(), pinned(), false, false),
        (target(), preferences(), false, true),
        (
            target(),
            Preferences {
                preview_before_send: true,
                ..pinned()
            },
            false,
            true,
        ),
        (
            Target {
                draft_revision: Some(1),
                ..target()
            },
            pinned(),
            false,
            true,
        ),
        (
            Target {
                warning: "Cold cache".into(),
                ..target()
            },
            pinned(),
            false,
            true,
        ),
    ] {
        let mut d = short_recording(target, prefs, escape);
        d.save(saved);
        assert!(d.shown().countdown.is_none());
        d.profiles(providers());
        assert!(d.shown().countdown.is_none() && d.calls.is_empty());
        assert_eq!(d.composer.state(), State::Preview);
    }
}

#[test]
fn space_follows_the_latched_action_and_escape_always_keeps_the_recording() {
    for preview_before_send in [true, false] {
        for escape in [true, false] {
            let prefs = Preferences {
                preview_before_send,
                ..preferences()
            };
            let mut driver = Driver::new(target(), prefs);
            assert!(driver.composer.finish_recording().is_empty());
            let effects = driver.composer.press();
            driver.take(effects);
            driver.profiles(providers());
            let effects = driver.composer.started();
            driver.take(effects);
            // Settings may change in a second window during a recording.
            let effects = driver.composer.update(
                target(),
                true,
                Preferences {
                    preview_before_send: !preview_before_send,
                    ..preferences()
                },
            );
            driver.take(effects);
            let stop = if escape {
                driver.composer.stop_recording(false)
            } else {
                driver.composer.finish_recording()
            };
            assert_eq!(stop, [Effect::StopRecorder { video: false }]);
            assert!(driver.composer.finish_recording().is_empty());
            let effects = driver.composer.recorded(pcm(1), None);
            driver.take(effects);
            assert_eq!(driver.save(true).form_state["submitted"], false);
            assert!(driver.calls.is_empty());
            if escape || preview_before_send {
                assert!(driver.shown().play_enabled && driver.saves.is_empty());
                assert_eq!(driver.shown().state, State::Preview);
                assert!(driver.composer.finish_recording().is_empty());
                assert!(driver.calls.is_empty());
            } else {
                driver.expire();
                assert_eq!(driver.save(true).form_state["submitted"], true);
                assert_eq!(driver.calls.len(), 1);
                assert_eq!(driver.shown().state, State::Submitting);
            }
        }
    }
}

#[test]
fn the_time_limit_keeps_a_preview_even_with_one_click_send() {
    let mut driver = Driver::new(target(), preferences());
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    let effects = driver.composer.started();
    driver.take(effects);
    driver.composer.elapsed(120);
    // The device finishes without a Stop or Send click.
    let effects = driver.composer.recorded(pcm(120), None);
    driver.take(effects);
    assert!(!driver.save(true).form_state["submitted"].as_bool().unwrap());
    let shown = driver.shown();
    assert_eq!(shown.state, State::Preview);
    assert_eq!(shown.duration_ms, 120_000);
    assert_eq!(shown.waveform.len(), 64);
    assert!(shown.play_enabled && shown.send_enabled);
    assert!(driver.calls.is_empty() && driver.saves.is_empty());
}

fn automatic() -> Driver {
    let mut driver = Driver::new(target(), preferences());
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    driver.composer.started();
    driver.composer.finish_recording();
    let effects = driver.composer.recorded(pcm(3), None);
    driver.take(effects);
    driver.save(true);
    assert!(driver.shown().countdown.is_some());
    driver
}

fn preview() -> Driver {
    let mut driver = Driver::new(
        target(),
        Preferences {
            preview_before_send: true,
            ..preferences()
        },
    );
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    let effects = driver.composer.started();
    driver.take(effects);
    assert_eq!(driver.shown().voice_label, "Stop (0:00)");
    let effects = driver.composer.stop_recording(false);
    driver.take(effects);
    assert_eq!(driver.composer.state(), State::Saving);
    let effects = driver.composer.recorded(pcm(3), None);
    driver.take(effects);
    driver.save(true);
    assert_eq!(driver.composer.state(), State::Preview);
    driver
}

#[test]
fn playback_reads_only_the_exact_saved_recording_without_any_delivery_effect() {
    let mut driver = preview();
    let id = driver.composer.id().to_owned();
    assert_eq!(driver.shown().key, target().key);
    assert_eq!(driver.shown().id, id);
    let before = (driver.saves.len(), driver.calls.len());
    let saved = driver.composer.preview(&id).unwrap();
    assert_eq!(saved.pcm, pcm(3));
    assert!(saved.video.is_empty());
    assert_eq!(saved.id, id);
    assert!(driver.composer.preview("").is_none());
    assert!(driver.composer.preview("another-recording").is_none());
    assert_eq!(before, (driver.saves.len(), driver.calls.len()));
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    assert!(
        driver.composer.preview(&id).is_none(),
        "delivery locks playback"
    );
}

#[test]
fn preview_then_send_and_a_lost_answer_is_only_checked() {
    let mut driver = preview();
    let shown = driver.shown();
    assert_eq!(shown.preview.as_deref(), Some("Voice 0:03"));
    assert!(shown.send_enabled);
    assert_eq!(shown.send_label, "Send voice");
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    driver.save(true);
    let (token, _) = driver.call();
    driver.answer(token, Err("connection lost".into()));
    assert_eq!(driver.composer.state(), State::Uncertain);
    assert_eq!(driver.composer.notice().1, "connection lost");
    let shown = driver.shown();
    assert_eq!(
        (shown.send_label.as_str(), shown.discard_label.as_str()),
        ("Check message", "Cancel message")
    );
    // Check reads the message's status; it never sends the audio again.
    let effects = driver.composer.send();
    driver.take(effects);
    let (token, call) = driver.call();
    let Call::Voice { payload, .. } = call else {
        panic!()
    };
    assert_eq!(payload["action"], "status");
    assert_eq!(payload["message_id"], driver.composer.id());
    assert!(payload.get("audio").is_none());
    let message = driver.composer.id().to_owned();
    driver.answer(token, Ok(accepted(&message)));
    driver.save(true);
    assert_eq!(driver.composer.state(), State::Idle);
}

#[test]
fn an_interrupted_send_reopens_uncertain_and_cancel_asks_the_computer() {
    let mut first = preview();
    let effects = first.composer.send();
    first.take(effects);
    assert!(first.shown().countdown.is_none());
    let checkpoint = first.save(true);
    // The app quit here. The saved draft reopens uncertain.
    let next = Arc::new(AtomicU64::new(100));
    let mut composer = VoiceComposer::new(move || id(next.fetch_add(1, Ordering::SeqCst)));
    let effects = composer.update(target(), true, preferences());
    let token = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Load { token, key, .. } => {
                assert_eq!(key, "voice-message-draft\nlocal\nclaude/p/fix");
                Some(*token)
            }
            _ => None,
        })
        .unwrap();
    let effects = composer.loaded(token, Some(checkpoint));
    assert_eq!(composer.state(), State::Uncertain);
    assert_eq!(composer.notice().1, voice_composer::INTERRUPTED);
    assert!(effects.iter().all(|effect| match effect {
        Effect::Call {
            call: Call::Voice { payload, .. },
            ..
        } => payload["action"] == "profiles",
        _ => true,
    }));
    let effects = composer.discard();
    let cancel = effects.iter().find_map(|effect| match effect {
        Effect::Call {
            call: Call::Voice { payload, .. },
            ..
        } => Some(payload.clone()),
        _ => None,
    });
    assert_eq!(cancel.unwrap()["action"], "cancel");
    assert_eq!(composer.state(), State::Submitting);
}

#[test]
fn a_cold_cache_asks_and_a_changed_composer_sends_nothing() {
    let mut driver = preview();
    let warm = target();
    let cold = Target {
        warning: "The prompt cache expired.".into(),
        ..warm.clone()
    };
    let effects = driver.composer.update(cold, true, preferences());
    driver.take(effects);
    let effects = driver.composer.send();
    driver.take(effects);
    let Some(Ask::ColdCache { warning, ticket }) = driver.asks.pop_front() else {
        panic!()
    };
    assert_eq!(warning, "The prompt cache expired.");
    let effects = driver.composer.send_confirmed(ticket, false);
    driver.take(effects);
    assert!(driver.saves.is_empty() && driver.composer.state() == State::Preview);
    let effects = driver.composer.send();
    driver.take(effects);
    let Some(Ask::ColdCache { ticket, .. }) = driver.asks.pop_front() else {
        panic!()
    };
    let effects = driver.composer.send_confirmed(ticket, true);
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    assert_eq!(driver.composer.state(), State::Submitting);
    // A ticket is answered once.
    assert!(driver.composer.send_confirmed(ticket, true).is_empty());
}

#[test]
fn automatic_finish_keeps_its_countdown_after_a_required_confirmation() {
    let mut driver = Driver::new(
        Target {
            warning: "Cold cache".into(),
            ..target()
        },
        preferences(),
    );
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    driver.composer.started();
    driver.composer.finish_recording();
    let effects = driver.composer.recorded(pcm(3), None);
    driver.take(effects);
    driver.save(true);
    let Some(Ask::ColdCache { ticket, .. }) = driver.asks.pop_front() else {
        panic!()
    };
    assert!(driver.shown().countdown.is_none());
    let effects = driver.composer.send_confirmed(ticket, true);
    driver.take(effects);
    assert!(driver.saves.is_empty() && driver.calls.is_empty());
    driver.expire();
    driver.save(true);
    assert_eq!(driver.calls.len(), 1);
}

#[test]
fn stopped_countdown_cannot_delay_or_duplicate_a_reviewed_send() {
    let mut driver = automatic();
    let ticket = driver.shown().countdown.unwrap();
    assert!(driver.shown().play_enabled && driver.shown().discard_enabled);
    assert!(driver.composer.send().is_empty());
    assert_eq!(driver.shown().countdown, Some(ticket));
    assert!(driver.composer.stop_recording(false).is_empty());
    assert!(driver.shown().countdown.is_none() && driver.shown().send_enabled);
    let effects = driver.composer.send();
    driver.take(effects);
    assert_eq!(driver.shown().state, State::Submitting);
    assert!(driver.shown().countdown.is_none());
    assert!(driver.composer.send().is_empty());
    assert!(driver
        .composer
        .countdown_elapsed(ticket, elapsed())
        .is_empty());
    assert!(driver.calls.is_empty());
    assert_eq!(driver.saves.len(), 1);
    driver.save(true);
    assert_eq!(driver.calls.len(), 1);
}

#[test]
fn an_early_timer_callback_cannot_submit_an_automatic_recording() {
    let mut driver = automatic();
    let ticket = driver.shown().countdown.unwrap();
    assert!(driver
        .composer
        .countdown_elapsed(ticket, std::time::Instant::now())
        .is_empty());
    assert!(driver.calls.is_empty() && driver.saves.is_empty());
    assert_eq!(driver.shown().state, State::Preview);
}

#[test]
fn stopping_during_save_and_reopening_during_countdown_both_leave_a_draft() {
    for stop_during_save in [true, false] {
        let mut d = Driver::new(target(), preferences());
        let effects = d.composer.press();
        d.take(effects);
        d.profiles(providers());
        let effects = d.composer.started();
        d.take(effects);
        let effects = d.composer.finish_recording();
        d.take(effects);
        let effects = d.composer.recorded(pcm(3), None);
        d.take(effects);
        if stop_during_save {
            assert!(d.composer.stop_recording(false).is_empty());
        }
        let checkpoint = d.save(true);
        assert_eq!(d.shown().countdown.is_none(), stop_during_save);
        assert!(d.calls.is_empty() && d.saves.is_empty());
        assert_eq!(checkpoint.form_state["submitted"], false);
        let mut restored = Driver::with_draft(target(), preferences(), Some(checkpoint));
        restored.profiles(providers());
        assert!(restored.shown().countdown.is_none());
        assert!(restored.shown().play_enabled && restored.shown().send_enabled);
        // Discovery persists the selected provider, never a submission.
        assert_eq!(restored.save(true).form_state["submitted"], false);
        assert!(restored.calls.is_empty() && restored.saves.is_empty());
    }
}

#[test]
fn the_countdown_does_not_follow_a_changed_recipient_or_provider() {
    for case in 0..4 {
        let mut d = automatic();
        let ticket = d.shown().countdown.unwrap();
        let effects = match case {
            0 => d.composer.update(
                Target {
                    run: "another".into(),
                    ..target()
                },
                true,
                preferences(),
            ),
            1 => d.composer.update(
                Target {
                    warning: "Cold".into(),
                    ..target()
                },
                true,
                preferences(),
            ),
            2 => d.composer.choose_provider(1),
            _ => d.composer.update(
                Target {
                    available: false,
                    ..target()
                },
                true,
                preferences(),
            ),
        };
        d.take(effects);
        assert!(d.shown().countdown.is_none());
        assert!(d.composer.countdown_elapsed(ticket, elapsed()).is_empty());
        assert!(d.calls.is_empty());
        assert_eq!(d.shown().state, State::Preview);
    }
}

#[test]
fn trash_stops_capture_or_countdown_before_asking_and_keep_never_resumes() {
    for during_capture in [true, false] {
        let mut d = if during_capture {
            Driver::new(target(), preferences())
        } else {
            automatic()
        };
        if during_capture {
            let effects = d.composer.press();
            d.take(effects);
            d.profiles(providers());
            let effects = d.composer.started();
            d.take(effects);
        }
        let old = d.shown().countdown;
        let effects = d.composer.discard();
        d.take(effects);
        if during_capture {
            assert!(d.other.contains(&Effect::StopRecorder { video: false }));
            let effects = d.composer.recorded(pcm(3), None);
            d.take(effects);
            assert_eq!(d.save(true).form_state["submitted"], false);
        }
        let Some(Ask::Discard { ticket, .. }) = d.asks.pop_front() else {
            panic!()
        };
        assert!(d.shown().countdown.is_none());
        assert!(d.composer.discard_confirmed(ticket, false).is_empty());
        if let Some(old) = old {
            assert!(d.composer.countdown_elapsed(old, elapsed()).is_empty());
        }
        assert!(d.shown().play_enabled && d.shown().send_enabled);
        assert!(d.calls.is_empty() && d.saves.is_empty());
    }
}

#[test]
fn discarding_a_saved_recording_asks_first() {
    let mut driver = preview();
    let effects = driver.composer.discard();
    driver.take(effects);
    let Some(Ask::Discard { session, ticket }) = driver.asks.pop_front() else {
        panic!()
    };
    assert_eq!(session, "claude/p/fix");
    assert!(driver.saves.is_empty());
    let effects = driver.composer.discard_confirmed(ticket, true);
    driver.take(effects);
    let cleared = driver.save(true);
    assert!(cleared.draft.attachments.is_empty());
    assert_eq!(driver.composer.state(), State::Idle);
}

fn rejection(request: &str, message: &str, intent: Value, generation: i64) -> Value {
    json!({"schema": 1, "rejection": {"schema": 1, "state": "rejected_before_acceptance",
        "request_id": request, "message_id": message, "run_id": "run-1", "conversation_id": "conv-1",
        "intent": intent, "payload_sha256": "a".repeat(64), "generation": generation,
        "retry_token": "abcdef00-0000-4000-8000-000000000001", "code": "queue_full", "detail": "Queue is full."}})
}

#[test]
fn a_refusal_before_acceptance_retries_the_same_recording_and_provider() {
    let mut driver = preview();
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    driver.save(true);
    let (token, call) = driver.call();
    let Call::Voice { payload, .. } = call else {
        panic!()
    };
    let message = driver.composer.id().to_owned();
    let wav = voice::wav(&pcm(3));
    let intent = json!({"speech": {"machine_id": MACHINE, "profile_id": "local", "profile_revision": 3},
        "audio": {"format": "pcm_s16le", "sample_rate": 16000, "channels": 1, "bytes": wav.len(),
                  "sha256": sha256(&wav)}});
    // A proof for another recording is not a refusal: the outcome is unknown.
    let mut wrong = intent.clone();
    wrong["audio"]["bytes"] = json!(1);
    driver.answer(
        token,
        Ok(rejection(
            payload["request_id"].as_str().unwrap(),
            &message,
            wrong,
            1,
        )),
    );
    assert_eq!(driver.composer.state(), State::Uncertain);

    let mut driver = preview();
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    driver.save(true);
    let (token, call) = driver.call();
    let Call::Voice { payload, .. } = call else {
        panic!()
    };
    let message = driver.composer.id().to_owned();
    driver.answer(
        token,
        Ok(rejection(
            payload["request_id"].as_str().unwrap(),
            &message,
            intent,
            1,
        )),
    );
    assert_eq!(driver.composer.state(), State::Saving);
    let saved = driver.save(true);
    assert_eq!(saved.form_state["rejection"]["generation"], 1);
    assert_eq!(driver.composer.state(), State::Preview);
    assert_eq!(driver.composer.notice().1, voice_composer::REFUSED);
    // The provider stays bound to the refused request.
    assert!(!driver.shown().provider_enabled);
    assert!(driver.composer.choose_provider(1).is_empty());
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    driver.save(true);
    let (_, call) = driver.call();
    let Call::Voice { payload, .. } = call else {
        panic!()
    };
    assert_eq!(payload["message_id"], message.as_str());
    assert_ne!(payload["request_id"], message.as_str());
    assert_eq!(payload["rejection"]["generation"], 1);
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn an_answer_after_the_composer_moved_on_still_records_the_message() {
    let mut driver = preview();
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    driver.save(true);
    let (token, _) = driver.call();
    let message = driver.composer.id().to_owned();
    let other = Target {
        key: "local\nclaude/p/other".into(),
        session: "claude/p/other".into(),
        ..target()
    };
    let effects = driver.composer.update(other, true, preferences());
    driver.take(effects);
    driver.answer(token, Ok(accepted(&message)));
    assert!(driver.other.iter().any(
        |effect| matches!(effect, Effect::Message { key, .. } if key == "local\nclaude/p/fix")
    ));
    let (token, key, draft) = driver.saves.pop_back().unwrap();
    assert_eq!(key, "voice-message-draft\nlocal\nclaude/p/fix");
    assert!(driver.composer.saved(token, true).is_empty());
    assert!(draft.draft.attachments.is_empty());
}

#[test]
fn providers_follow_the_saved_choice_and_its_revision() {
    // A profile ID alone matches when it is unique.
    let mut driver = Driver::new(
        target(),
        Preferences {
            profile_id: "cloud".into(),
            ..Preferences::default()
        },
    );
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    assert_eq!(driver.shown().provider, Some(1));
    // An unknown preferred provider shows the placeholder and the reason.
    let mut driver = Driver::new(
        target(),
        Preferences {
            machine_id: MACHINE.into(),
            profile_id: "gone".into(),
            ..Preferences::default()
        },
    );
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    let shown = driver.shown();
    assert_eq!(
        shown.providers.last().unwrap().label,
        "Selected provider (unavailable)"
    );
    assert_eq!(shown.provider, Some(2));
    assert_eq!(shown.provider_tooltip, voice_composer::PROVIDER_CHANGED);
    assert!(driver.composer.selected_profile().is_empty());
    // Invalid machines, profile IDs and revisions are skipped.
    let mut driver = Driver::new(target(), Preferences::default());
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(json!({"schema": 1, "computers": [
        {"machine_id": "not-a-uuid", "name": "x", "profiles": [{"id": "a", "available": true}]},
        {"machine_id": MACHINE, "name": "arch", "profiles": [
            {"id": "bad id", "available": true}, {"id": "r", "available": true, "profile_revision": 1.5},
            {"id": "off", "available": false}, {"id": "ok", "available": true}]}]}));
    let shown = driver.shown();
    assert_eq!(shown.providers.len(), 1);
    assert_eq!(shown.providers[0].label, "arch / ok");
    assert_eq!(shown.provider, Some(0));
}

#[test]
fn short_video_requires_both_the_pinned_profile_and_video_support() {
    for (supported, with_text) in [(true, false), (false, false), (true, true)] {
        let current = Target {
            draft_revision: with_text.then_some(1),
            ..target()
        };
        let mut d = Driver::new(
            current,
            Preferences {
                video_mode: true,
                ..pinned()
            },
        );
        let effects = d.composer.press();
        d.take(effects);
        let (token, Call::Voice { payload, .. }) = d.call() else {
            panic!()
        };
        assert_eq!(payload["preferred_machine_id"], MACHINE);
        let effects = d.composer.started();
        d.take(effects);
        let effects = d.composer.finish_recording();
        d.take(effects);
        let video = Video {
            mp4: vec![1, 2, 3],
            meta: json!({"duration_ms":1000,"format":"mp4"})
                .as_object()
                .unwrap()
                .clone(),
        };
        let effects = d.composer.recorded(pcm(1), Some(video));
        d.take(effects);
        d.save(true);
        let shown = d.shown();
        assert_eq!(shown.preview.as_deref(), Some("Video 0:01"));
        assert_eq!(
            shown.send_label,
            if with_text { "Send" } else { "Send video" }
        );
        assert_eq!(shown.countdown.is_some(), !with_text);
        assert!(shown.video_preview && !shown.send_enabled);
        assert_ne!(shown.notice_detail, VIDEO_NEEDS_UPDATE);
        let mut reply = providers();
        if !supported {
            reply["features"] = json!([]);
        }
        d.answer(token, Ok(reply));
        if !supported {
            assert_eq!(d.shown().provider_tooltip, VIDEO_NEEDS_UPDATE);
            assert!(d.shown().countdown.is_none() && !d.shown().send_enabled);
            assert!(d
                .composer
                .countdown_elapsed(shown.countdown.unwrap(), elapsed())
                .is_empty());
        } else if with_text {
            assert!(d.shown().countdown.is_none() && d.shown().send_enabled);
        } else {
            d.expire();
            d.save(true);
            let (_, Call::Voice { payload, .. }) = d.call() else {
                panic!()
            };
            assert_eq!(payload["action"], "submit");
            assert_eq!(payload["video"]["data_base64"], "AQID");
        }
        assert!(d.calls.is_empty());
    }
}

#[test]
fn mixed_video_recovers_the_same_speech_job_and_hands_off_only_the_original_mp4_once() {
    let current = Target {
        draft_revision: Some(19),
        ..target()
    };
    let prefs = Preferences {
        video_mode: true,
        ..pinned()
    };
    let mut d = Driver::new(current.clone(), prefs.clone());
    let effects = d.composer.press();
    d.take(effects);
    d.profiles(providers());
    d.composer.started();
    d.composer.finish_recording();
    let video = Video {
        mp4: vec![1, 2, 3],
        meta: json!({"duration_ms":999,"format":"mp4"})
            .as_object()
            .unwrap()
            .clone(),
    };
    let effects = d.composer.recorded(pcm(1), Some(video));
    d.take(effects);
    d.save(true);
    assert!(d.shown().combined && d.shown().countdown.is_none());
    let id = d.shown().id;
    let effects = d.composer.send();
    d.take(effects);
    assert!(d.shown().countdown.is_none());
    let saved = d.save(true);
    let (token, Call::Clip { payload, .. }) = d.call() else {
        panic!()
    };
    assert_eq!(saved.form_state["clip_jobs"][&id], payload["request_id"]);
    assert_eq!(payload["audio"], voice::audio(&pcm(1)));
    assert!(payload.get("video").is_none());
    d.answer(token, Err("no receipt".into()));
    assert!(d.shown().notice_visible && d.calls.is_empty());
    assert_eq!(d.composer.preview(&id).unwrap().video, [1, 2, 3]);

    let mut broken = saved.clone();
    broken.draft.attachments.pop();
    let invalid = Driver::with_draft(current.clone(), prefs.clone(), Some(broken));
    assert!(invalid.shown().notice_visible && !invalid.shown().send_enabled);
    assert!(invalid.calls.is_empty());

    let mut failed = Driver::with_draft(current.clone(), prefs.clone(), Some(saved.clone()));
    failed.profiles(providers());
    failed.save(true);
    let effects = failed.composer.transcribe(id.clone());
    failed.take(effects);
    let (
        token,
        Call::Clip {
            payload: status, ..
        },
    ) = failed.call()
    else {
        panic!()
    };
    assert_eq!(status["action"], "draft_status");
    failed.answer(
        token,
        Ok(json!({"schema":1,"state":"failed","job_id":status["job_id"]})),
    );
    let kept = failed.save(true);
    assert_eq!(kept.draft.attachments.len(), 2);
    assert_eq!(&*kept.draft.attachments[1].bytes, &[1, 2, 3]);
    assert!(failed.shown().notice_visible && failed.calls.is_empty());

    let mut r = Driver::with_draft(current.clone(), prefs.clone(), Some(saved));
    r.profiles(providers());
    r.save(true);
    assert!(r.shown().video_preview && r.shown().combined);
    let effects = r.composer.send();
    r.take(effects);
    assert!(r.shown().countdown.is_none());
    let (
        token,
        Call::Clip {
            payload: status, ..
        },
    ) = r.call()
    else {
        panic!()
    };
    assert_eq!(status["action"], "draft_status");
    assert_eq!(status["job_id"], payload["request_id"]);
    r.answer(
        token,
        Ok(json!({"schema":1,"state":"completed","text":"тест","job_id":status["job_id"]})),
    );
    r.save(true);
    let checkpoint = r.save(true);
    assert_eq!(checkpoint.form_state["combined_handoff"], true);
    let (token, Call::Compose(message)) = r.call() else {
        panic!()
    };
    assert_eq!(message.target, current);
    assert_eq!(message.recordings.len(), 1);
    let (file, text) = &message.recordings[0];
    assert_eq!(text, "тест");
    assert_eq!(file.name, format!("zerus-video-{id}-8-999.mp4"));
    assert_eq!(file.mime, "video/mp4");
    assert_eq!(&*file.bytes, &[1, 2, 3]);
    let mut restored = Driver::with_draft(current, prefs, Some(checkpoint));
    assert_eq!(restored.shown().state, State::Uncertain);
    assert!(restored.shown().handed && restored.composer.send().is_empty());
    r.answer(token, Ok(json!({"accepted":true})));
    assert!(r.save(true).draft.attachments.is_empty());
    assert!(r.calls.is_empty());
}

#[test]
fn a_video_needs_a_computer_that_takes_video() {
    let mut driver = Driver::new(
        target(),
        Preferences {
            video_mode: true,
            ..preferences()
        },
    );
    assert_eq!(driver.shown().voice_label, "Video");
    let effects = driver.composer.press();
    driver.take(effects);
    assert!(driver.other.contains(&Effect::Record {
        video: true,
        microphone: String::new()
    }));
    let mut older = providers();
    older["features"] = json!([]);
    driver.profiles(older);
    assert_eq!(
        driver.shown().provider_tooltip,
        voice_composer::VIDEO_NEEDS_UPDATE
    );
}

#[test]
fn dictation_transcribes_into_the_draft() {
    let draft_target = Target {
        key: "draft\ntask-1".into(),
        draft_only: true,
        draft_revision: Some(7),
        run: String::new(),
        conversation: String::new(),
        ..target()
    };
    let mut driver = Driver::new(draft_target, preferences());
    assert!(!driver.shown().mode_visible);
    let effects = driver.composer.press();
    driver.take(effects);
    let (token, call) = driver.call();
    assert_eq!(
        call,
        Call::Speech {
            payload: json!({"action": "draft_profiles"})
        }
    );
    driver.answer(token, Ok(providers()));
    let effects = driver.composer.started();
    driver.take(effects);
    // Dictation always previews.
    assert_eq!(driver.shown().voice_label, "Stop (0:00)");
    let effects = driver.composer.press();
    driver.take(effects);
    let effects = driver.composer.recorded(pcm(1), None);
    driver.take(effects);
    driver.save(true);
    assert_eq!(driver.shown().send_label, "Transcribe");
    let effects = driver.composer.send();
    driver.take(effects);
    driver.save(true);
    let (token, call) = driver.call();
    let Call::Speech { payload } = call else {
        panic!()
    };
    assert_eq!(payload["action"], "draft_submit");
    assert_eq!(payload["profile_revision"], 3);
    let job = driver.composer.id().to_owned();
    driver.answer(
        token,
        Ok(json!({"schema": 1, "job_id": job, "state": "running"})),
    );
    let poll = driver.polls.pop_front().unwrap();
    let effects = driver.composer.poll(poll);
    driver.take(effects);
    let (token, call) = driver.call();
    assert!(matches!(call, Call::Speech { ref payload } if payload["action"] == "draft_status"));
    driver.answer(
        token,
        Ok(json!({"schema": 1, "job_id": job, "state": "completed", "text": "hello there"})),
    );
    driver.save(true);
    let (token, text, inserted_id, revision) = driver.inserts.pop_front().unwrap();
    assert_eq!(revision, 7);
    assert_eq!(
        (text.as_str(), inserted_id.as_str()),
        ("hello there", job.as_str())
    );
    let effects = driver.composer.inserted(token, Inserted::Saved(true));
    driver.take(effects);
    driver.save(true);
    assert_eq!(driver.composer.state(), State::Idle);
}

#[test]
fn a_draft_that_changed_keeps_the_transcript_for_add_to_draft() {
    let draft_target = Target {
        key: "draft\ntask-1".into(),
        draft_only: true,
        draft_revision: Some(7),
        ..target()
    };
    let mut driver = Driver::new(draft_target, preferences());
    let effects = driver.composer.press();
    driver.take(effects);
    let (token, _) = driver.call();
    driver.answer(token, Ok(providers()));
    let effects = driver.composer.started();
    driver.take(effects);
    let effects = driver.composer.press();
    driver.take(effects);
    let effects = driver.composer.recorded(pcm(1), None);
    driver.take(effects);
    driver.save(true);
    let effects = driver.composer.send();
    driver.take(effects);
    driver.save(true);
    let (token, _) = driver.call();
    let job = driver.composer.id().to_owned();
    driver.answer(
        token,
        Ok(json!({"schema": 1, "job_id": job, "state": "completed", "text": "hi"})),
    );
    driver.save(true);
    let (token, _, _, _) = driver.inserts.pop_front().unwrap();
    let effects = driver.composer.inserted(token, Inserted::Refused);
    driver.take(effects);
    assert_eq!(driver.composer.notice().1, voice_composer::DRAFT_CHANGED);
    assert_eq!(driver.shown().send_label, "Add to draft");
}

#[test]
fn a_restored_transcription_keeps_its_revision_and_needs_an_explicit_insertion() {
    let mut first = dictation_preview();
    let effects = first.composer.send();
    first.take(effects);
    let checkpoint = first.save(true);
    let (_, Call::Speech { payload }) = first.call() else {
        panic!()
    };
    let capture = first.composer.id().to_owned();
    assert_eq!(payload["action"], "draft_submit");
    assert_eq!(payload["request_id"], capture);
    assert_eq!(checkpoint.form_state["draft_revision"], 7);
    assert_eq!(checkpoint.form_state["operation_id"], capture);
    assert_eq!(checkpoint.form_state["speech"]["profile_revision"], 3);
    drop(first);

    // Even a reused counter value after restart is only historical evidence.
    for revision in [7, 9] {
        let mut current = dictation_target();
        current.draft_revision = Some(revision);
        let mut restored = Driver::with_draft(current, preferences(), Some(checkpoint.clone()));
        restored.profiles(providers());
        assert!(restored.calls.is_empty());
        let effects = restored.composer.send();
        restored.take(effects);
        let (token, call) = restored.call();
        assert!(matches!(call, Call::Speech { ref payload }
            if payload == &json!({"action":"draft_status","machine_id":MACHINE,"job_id":capture})));
        restored.answer(
            token,
            Ok(json!({"schema":1,"job_id":capture,
            "state":"completed","text":"Recovered transcript"})),
        );
        let saved = restored.save(true);
        assert_eq!(saved.form_state["draft_revision"], 7);
        assert_eq!(saved.form_state["id"], capture);
        assert!(restored.inserts.is_empty());
        assert_eq!(restored.composer.notice().1, voice_composer::DRAFT_CHANGED);

        // Add to draft checkpoints a fresh explicit revision; it emits no
        // audio or message request and retains the insertion UUID.
        let effects = restored.composer.send();
        restored.take(effects);
        assert!(restored.inserts.is_empty());
        let saved = restored.save(true);
        assert_eq!(saved.form_state["draft_revision"], revision);
        let (_, text, inserted, expected_revision) = restored.inserts.pop_front().unwrap();
        assert_eq!(expected_revision, revision);
        assert_eq!(inserted, capture);
        assert_eq!(text, "Recovered transcript");
        assert!(restored.calls.is_empty());
    }
}

#[test]
fn a_draft_revision_change_during_transcription_keeps_the_original_for_review() {
    let mut driver = dictation_preview();
    let effects = driver.composer.send();
    driver.take(effects);
    driver.save(true);
    let (token, _) = driver.call();
    let capture = driver.composer.id().to_owned();
    let mut changed = dictation_target();
    changed.draft_revision = Some(8);
    let effects = driver.composer.update(changed, true, preferences());
    driver.take(effects);
    driver.answer(
        token,
        Ok(json!({"schema":1,"job_id":capture,
        "state":"completed","text":"Keep this transcript"})),
    );
    let saved = driver.save(true);
    assert_eq!(saved.form_state["draft_revision"], 7);
    assert_eq!(saved.form_state["transcript"], "Keep this transcript");
    assert!(driver.inserts.is_empty());
    assert_eq!(driver.composer.notice().1, voice_composer::DRAFT_CHANGED);
}

#[test]
fn legacy_transcriptions_never_borrow_the_current_draft_revision_for_status() {
    let mut first = dictation_preview();
    let effects = first.composer.send();
    first.take(effects);
    let mut checkpoint = first.save(true);
    checkpoint.form_state.remove("draft_revision");
    let capture = first.composer.id().to_owned();
    let mut restored = Driver::with_draft(dictation_target(), preferences(), Some(checkpoint));
    restored.profiles(providers());
    let effects = restored.composer.send();
    restored.take(effects);
    let (token, call) = restored.call();
    assert!(matches!(call, Call::Speech { ref payload } if payload["action"] == "draft_status"));
    restored.answer(
        token,
        Ok(json!({"schema":1,"job_id":capture,
        "state":"completed","text":"Legacy transcript"})),
    );
    let saved = restored.save(true);
    assert!(!saved.form_state.contains_key("draft_revision"));
    assert!(restored.inserts.is_empty());
    assert!(restored.calls.is_empty());
}

fn dictation_target() -> Target {
    Target {
        key: "draft\ntask-1".into(),
        draft_only: true,
        draft_revision: Some(7),
        ..target()
    }
}

fn dictation_preview() -> Driver {
    let mut driver = Driver::new(dictation_target(), preferences());
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    let effects = driver.composer.started();
    driver.take(effects);
    let effects = driver.composer.press();
    driver.take(effects);
    let effects = driver.composer.recorded(pcm(1), None);
    driver.take(effects);
    driver.save(true);
    driver
}

#[test]
fn a_denied_microphone_offers_its_settings() {
    let mut driver = Driver::new(target(), preferences());
    let effects = driver.composer.press();
    driver.take(effects);
    let effects = driver
        .composer
        .failed(Failure::PermissionDenied, "Microphone access was denied.");
    driver.take(effects);
    assert!(driver.other.contains(&Effect::PermissionRecovery));
    assert_eq!(driver.composer.state(), State::Idle);
    let shown = driver.shown();
    assert_eq!(shown.notice_label, "Microphone access");
    assert_eq!(shown.notice_detail, "Microphone access was denied.");
    // Its chip reopens the recovery, not the notice text (Qt's showResult).
    assert!(shown.notice_permission);
    assert_eq!(
        microphone_settings_url(Platform::Macos),
        Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
    );
    assert_eq!(microphone_settings_url(Platform::Linux), None);
    assert!(permission_text(Platform::Windows)
        .starts_with("Open Settings > Privacy & security > Microphone."));
}

#[test]
fn recordings_are_checked() {
    let mut driver = Driver::new(target(), preferences());
    let effects = driver.composer.press();
    driver.take(effects);
    let effects = driver.composer.started();
    driver.take(effects);
    let effects = driver.composer.stop_recording(false);
    driver.take(effects);
    let effects = driver.composer.recorded(vec![0; 3199], None);
    driver.take(effects);
    assert_eq!(
        driver.composer.notice().1,
        "The voice recording is invalid."
    );
    let shown = driver.shown();
    assert!(shown.notice_visible && !shown.notice_permission);
    assert_eq!(shown.notice_label, "Voice notice");
    assert_eq!(driver.composer.state(), State::Idle);
    // A saved draft that is not a WAV recording is reported, not loaded.
    let next = Arc::new(AtomicU64::new(1));
    let mut composer = VoiceComposer::new(move || id(next.fetch_add(1, Ordering::SeqCst)));
    let effects = composer.update(target(), true, preferences());
    let token = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Load { token, .. } => Some(*token),
            _ => None,
        })
        .unwrap();
    let broken = StoredDraft {
        draft: Draft {
            attachments: vec![Attachment {
                name: "voice.wav".into(),
                mime: "audio/wav".into(),
                bytes: Arc::from(vec![0u8; 4000]),
                reference: String::new(),
            }],
            ..Draft::default()
        },
        form_state: Map::new(),
        ..StoredDraft::default()
    };
    composer.loaded(token, Some(broken));
    assert_eq!(composer.notice().1, "The saved voice recording is invalid.");
    assert_eq!(composer.state(), State::Idle);
}

#[test]
fn numbers_compare_by_value_as_qt_does() {
    assert!(json_equal(&json!({"a": 1}), &json!({"a": 1.0})));
    assert!(!json_equal(&json!({"a": 1}), &json!({"a": 1, "b": 2})));
    assert!(!json_equal(&json!([1, 2]), &json!([2, 1])));
}

#[cfg(unix)]
mod calls {
    use super::*;
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicUsize;

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct Fake {
        dir: PathBuf,
        hgs: PathBuf,
    }

    impl Fake {
        fn new(config: Value) -> Fake {
            let dir = std::env::temp_dir().join(format!(
                "zerus-fake-hgs-voice-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let hgs = dir.join("hgs");
            let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
            // A symlink, never a copy (see tests/actions.rs).
            std::os::unix::fs::symlink(manifest.join("tests/support/fake_hgs_voice.py"), &hgs)
                .unwrap();
            std::fs::write(dir.join("config.json"), config.to_string()).unwrap();
            Fake { dir, hgs }
        }

        fn log(&self) -> Vec<Value> {
            std::fs::read_to_string(self.dir.join("log.ndjson"))
                .unwrap_or_default()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn preferred_discovery_adapts_to_the_session_cli_before_the_first_call() {
        for marker in ["", "voice-preferred-v1"] {
            let fake = Fake::new(
                json!({"help":format!("usage: hgs voice NAME [--json] {marker}\n"),"reply":{"schema":1}}),
            );
            let mut supported = HashSet::new();
            let call = Call::Voice {
                host: "box".into(),
                session: "claude/p/fix".into(),
                payload: json!({"action":"profiles","preferred_machine_id":MACHINE}),
            };
            for _ in 0..2 {
                run_call(&fake.hgs, &call, &mut supported).unwrap();
            }
            let log = fake.log();
            assert_eq!(log.len(), 3);
            for row in &log[1..] {
                let data: Value = serde_json::from_str(row["stdin"].as_str().unwrap()).unwrap();
                assert_eq!(data["action"], "profiles");
                assert_eq!(
                    data.get("preferred_machine_id").is_some(),
                    !marker.is_empty()
                );
            }
        }
    }

    #[test]
    fn a_voice_call_probes_once_per_computer_and_sends_its_payload() {
        let fake = Fake::new(
            json!({"help": "usage: hgs voice NAME [--json]\n", "reply": {"schema": 1, "ok": true}}),
        );
        let mut supported = HashSet::new();
        let call = Call::Voice {
            host: "box".into(),
            session: "claude/p/fix".into(),
            payload: json!({"action": "status", "message_id": "m"}),
        };
        for _ in 0..2 {
            let reply = run_call(&fake.hgs, &call, &mut supported).unwrap();
            assert_eq!(reply["ok"], true);
        }
        let log = fake.log();
        assert_eq!(log.len(), 3, "one probe, two calls");
        assert_eq!(log[0]["argv"], json!(["@box", "--help"]));
        assert_eq!(
            log[1]["argv"],
            json!(["@box", "voice", "claude/p/fix", "--json"])
        );
        assert_eq!(
            serde_json::from_str::<Value>(log[1]["stdin"].as_str().unwrap()).unwrap(),
            json!({"action": "status", "message_id": "m"})
        );
        // An older CLI is named, and nothing is sent.
        let older = Fake::new(json!({"help": "usage: hgs", "reply": {"schema": 1}}));
        assert_eq!(
            run_call(&older.hgs, &call, &mut HashSet::new()),
            Err("Voice messages need an updated hgs CLI on the conversation computer.".into())
        );
        assert_eq!(older.log().len(), 1);
    }
}

#[test]
fn an_explicit_send_goes_out_after_its_checkpoint_even_if_the_composer_moved_on() {
    let mut driver = preview();
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    let other = Target {
        key: "local\nclaude/p/other".into(),
        session: "claude/p/other".into(),
        ..target()
    };
    let effects = driver.composer.update(other, true, preferences());
    driver.take(effects);
    driver.loads.clear();
    driver.save(true);
    let (_, call) = driver.call();
    let Call::Voice {
        session, payload, ..
    } = call
    else {
        panic!()
    };
    assert_eq!(session, "claude/p/fix");
    assert_eq!(payload["action"], "submit");
}

#[test]
fn a_recording_that_could_not_be_saved_is_never_sent() {
    let mut driver = Driver::new(target(), preferences());
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    let effects = driver.composer.started();
    driver.take(effects);
    let effects = driver.composer.press();
    driver.take(effects);
    let effects = driver.composer.recorded(pcm(1), None);
    driver.take(effects);
    driver.save(false);
    assert!(driver.saves.is_empty() && driver.calls.is_empty());
    assert_eq!(driver.composer.state(), State::Preview);
    assert_eq!(
        driver.composer.notice().1,
        voice_composer::SAVE_RECORDING_FAILED
    );
    let shown = driver.shown();
    assert!(shown.needs_save);
    assert!(driver.composer.save_again("another").is_empty());
    let effects = driver.composer.save_again(&shown.id);
    driver.take(effects);
    assert_eq!(driver.save(true).form_state["submitted"], false);
    assert!(!driver.shown().needs_save);
    assert_eq!(driver.shown().state, State::Preview);
    assert!(driver.calls.is_empty() && driver.saves.is_empty());
}

/// zerus-ucck P2c-2: a session keyed by its durable ID loads its voice draft
/// from the ID key, first moving one left under its name key.
#[test]
fn a_voice_draft_moves_once_from_the_name_key() {
    let id_key = "local\nid:3f2a9c1d-6b7e-4c2a-9d1f-0a1b2c3d4e5f";
    let loads = |current: Target| {
        let next = Arc::new(AtomicU64::new(1));
        let mut composer = VoiceComposer::new(move || id(next.fetch_add(1, Ordering::SeqCst)));
        composer
            .update(current, true, preferences())
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Load {
                    key,
                    legacy,
                    session,
                    ..
                } => Some((key, legacy, session)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let by_id = Target {
        key: id_key.into(),
        legacy_key: "local\nclaude/p/fix".into(),
        session_id: "3f2a9c1d-6b7e-4c2a-9d1f-0a1b2c3d4e5f".into(),
        ..target()
    };
    assert_eq!(
        loads(by_id),
        [(
            format!("voice-message-draft\n{id_key}"),
            "voice-message-draft\nlocal\nclaude/p/fix".to_owned(),
            "claude/p/fix".to_owned()
        )]
    );
    let by_name = loads(target());
    assert_eq!(by_name.len(), 1);
    assert_eq!(by_name[0].1, "", "a name key moves nothing");
}

fn direct_preview(prefs: Preferences, mut reply: Value) -> Driver {
    let mut driver = Driver::new(
        Target {
            session: "codex/p/test".into(),
            ..target()
        },
        Preferences {
            preview_before_send: true,
            ..prefs
        },
    );
    let effects = driver.composer.press();
    driver.take(effects);
    reply["direct"] = json!({"direct":id(11),"account":"native-codex","model":"gpt-6.3-astra"});
    driver.profiles(reply);
    let effects = driver.composer.started();
    driver.take(effects);
    let effects = driver.composer.stop_recording(false);
    driver.take(effects);
    let effects = driver.composer.recorded(pcm(1), None);
    driver.take(effects);
    driver.save(true);
    driver
}

#[test]
fn direct_audio_requires_consent_and_cannot_replace_the_preferred_transcriber() {
    let mut reply = providers();
    reply["features"] = json!(["voice_direct_v1"]);
    let mut d = direct_preview(preferences(), reply.clone());
    assert_eq!(d.composer.selected_profile()["profile_id"], "local");
    let effects = d.composer.choose_provider(2);
    d.take(effects);
    d.save(true);
    assert_eq!(d.composer.selected_profile()["direct"], id(11));
    let effects = d.composer.send();
    d.take(effects);
    let Some(Ask::DirectAudio { ticket, .. }) = d.asks.pop_front() else {
        panic!()
    };
    let effects = d.composer.send_confirmed(ticket, false);
    d.take(effects);
    assert!(d.calls.is_empty());
    assert_eq!(d.composer.state(), State::Preview);
    let effects = d.composer.send();
    d.take(effects);
    let Some(Ask::DirectAudio { ticket, model, .. }) = d.asks.pop_front() else {
        panic!()
    };
    assert_eq!(model, "gpt-6.3-astra");
    let effects = d.composer.send_confirmed(ticket, true);
    d.take(effects);
    assert!(d.shown().countdown.is_none());
    d.save(true);
    let (_, Call::Voice { payload, .. }) = d.call() else {
        panic!()
    };
    assert_eq!(payload["speech"]["direct"], id(11));
    assert!(d
        .other
        .iter()
        .all(|effect| !matches!(effect,Effect::RememberProfile(p) if p.contains_key("direct"))));
    assert!(d.composer.send_confirmed(ticket, true).is_empty());
    let mut automatic = direct_preview(
        Preferences::default(),
        json!({"features":["voice_direct_v1"],"computers":[]}),
    );
    assert_eq!(automatic.composer.selected_profile()["direct"], id(11));
    assert!(matches!(
        automatic.composer.send().as_slice(),
        [Effect::Ask(Ask::DirectAudio { .. })]
    ));
    let legacy = direct_preview(Preferences::default(), providers());
    assert_eq!(legacy.shown().providers.len(), 2);
}

#[test]
fn first_recording_requires_exact_session_and_survives_preview_reload() {
    let first = Target {
        key: "local\ncodex/p/new".into(),
        session: "codex/p/new".into(),
        session_id: id(51),
        run: id(52),
        conversation: String::new(),
        first_message: true,
        ..target()
    };
    for unavailable in [
        Target {
            first_message: false,
            ..first.clone()
        },
        Target {
            session_id: String::new(),
            ..first.clone()
        },
        Target {
            run: String::new(),
            ..first.clone()
        },
    ] {
        let mut d = Driver::new(unavailable, preferences());
        assert!(!d.shown().voice_enabled);
        assert!(d.composer.press().is_empty());
    }
    let mut d = Driver::new(first.clone(), preferences());
    assert!(d.shown().voice_enabled);
    let effects = d.composer.press();
    d.take(effects);
    let (token, Call::Voice { payload, .. }) = d.call() else {
        panic!()
    };
    assert_eq!(payload["first_session_id"], first.session_id);
    assert_eq!(payload["expected_conversation_id"], "");
    let mut services = providers();
    services["features"] = json!(["voice_first_v1"]);
    d.answer(token, Ok(services.clone()));
    d.composer.started();
    d.composer.stop_recording(false);
    let effects = d.composer.recorded(pcm(1), None);
    d.take(effects);
    let draft = d.save(true);
    assert_eq!(draft.form_state["first_session_id"], first.session_id);
    for changed in [
        Target {
            session_id: id(53),
            ..first.clone()
        },
        Target {
            run: id(54),
            ..first.clone()
        },
        Target {
            first_message: false,
            conversation: id(55),
            ..first.clone()
        },
    ] {
        let mut d = Driver::with_draft(changed, preferences(), Some(draft.clone()));
        d.profiles(services.clone());
        assert!(!d.shown().send_enabled);
        assert!(d.composer.send().is_empty());
    }
    let mut d = Driver::with_draft(first.clone(), preferences(), Some(draft));
    d.profiles(services);
    d.save(true); // The refreshed provider selection.
    assert!(d.shown().send_enabled);
    let effects = d.composer.send();
    d.take(effects);
    assert!(d.shown().countdown.is_none());
    d.save(true);
    let (token, Call::Voice { payload, .. }) = d.call() else {
        panic!()
    };
    assert_eq!(payload["first_session_id"], first.session_id);
    assert_eq!(payload["expected_run_id"], first.run);
    assert_eq!(payload["expected_conversation_id"], "");
    d.answer(
        token,
        Ok(json!({"schema":1,"message":{"id":payload["request_id"],
        "run_id":first.run,"conversation_id":"","first_session_id":id(53)}})),
    );
    assert_eq!(d.composer.state(), State::Uncertain);
}

fn second_clip(driver: &mut Driver) -> StoredDraft {
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    driver.composer.started();
    assert_eq!(driver.shown().voice_icon, "stop");
    driver.composer.finish_recording();
    let effects = driver.composer.recorded(pcm(1), None);
    driver.take(effects);
    let stored = driver.save(true);
    assert!(driver.shown().countdown.is_none());
    assert_eq!(driver.shown().clips.len(), 2);
    stored
}

#[test]
fn microphone_timeout_keeps_the_preview_and_ignores_late_start_and_pcm() {
    let mut driver = preview();
    let first = driver.shown().id;
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    assert_eq!(driver.shown().state, State::Starting);
    let effects = driver.composer.failed(Failure::Other, "Microphone timeout");
    driver.take(effects);
    assert!(driver.composer.started().is_empty());
    assert!(driver.composer.recorded(pcm(1), None).is_empty());
    let shown = driver.shown();
    assert_eq!(shown.state, State::Preview);
    assert_eq!(shown.notice_detail, "Microphone timeout");
    assert!(!shown.notice_permission);
    assert_eq!(driver.composer.preview(&first).unwrap().pcm, pcm(3));
    assert!(driver.calls.is_empty() && driver.saves.is_empty());
}

#[test]
fn restored_recording_is_editable_and_append_failure_preserves_the_original() {
    let mut driver = preview();
    let first = driver.shown().id;
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    driver.composer.failed(Failure::PermissionDenied, "no mic");
    assert_eq!(driver.shown().state, State::Preview);
    assert_eq!(driver.composer.preview(&first).unwrap().pcm, pcm(3));
    let stored = second_clip(&mut driver);
    let second = driver.shown().id;
    let mut loaded = Driver::with_draft(target(), preferences(), Some(stored));
    loaded.profiles(providers());
    loaded.save(true);
    assert_eq!(loaded.composer.preview(&first).unwrap().pcm, pcm(3));
    assert_eq!(loaded.composer.preview(&second).unwrap().pcm, pcm(1));
    let effects = loaded.composer.discard_clip(first.clone());
    loaded.take(effects);
    let Ask::Discard { ticket, .. } = loaded.asks.pop_front().unwrap() else {
        panic!()
    };
    let effects = loaded.composer.discard_confirmed(ticket, true);
    loaded.take(effects);
    let saved = loaded.save(true);
    assert_eq!(saved.draft.attachments.len(), 1);
    assert!(loaded.composer.preview(&first).is_none());
    assert_eq!(loaded.shown().clips[0].id, second);
}

#[test]
fn edits_cancel_countdown_and_only_one_complete_request_can_follow_both_transcripts() {
    let mut driver = automatic();
    let ticket = driver.shown().countdown.unwrap();
    let current = Target {
        draft_revision: Some(4),
        ..target()
    };
    driver.composer.update(current.clone(), true, preferences());
    assert!(driver.shown().countdown.is_none());
    assert!(driver
        .composer
        .countdown_elapsed(ticket, elapsed())
        .is_empty());
    assert!(driver.calls.is_empty());
    second_clip(&mut driver);
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    for (index, transcript) in ["First", "Second"].iter().enumerate() {
        let stored = driver.save(true);
        assert_eq!(stored.form_state["submitted"], false);
        let (token, Call::Clip { payload, .. }) = driver.call() else {
            panic!()
        };
        assert_eq!(payload["action"], "draft_submit");
        assert_eq!(payload["profile_revision"], 3);
        assert_eq!(
            payload["audio"],
            voice::audio(&pcm(if index == 0 { 3 } else { 1 }))
        );
        assert!(driver.calls.is_empty());
        driver.answer(token,Ok(json!({"schema":1,"state":"completed","text":transcript,"job_id":payload["request_id"]})));
        driver.save(true);
    }
    assert!(driver.calls.is_empty());
    let saved = driver.save(true);
    assert_eq!(saved.form_state["combined_handoff"], true);
    let (token, Call::Compose(message)) = driver.call() else {
        panic!()
    };
    assert_eq!(message.target, current);
    assert_eq!(message.recordings.len(), 2);
    assert_eq!(message.recordings[0].1, "First");
    assert_eq!(message.recordings[1].1, "Second");
    assert_eq!(&*message.recordings[1].0.bytes, voice::wav(&pcm(1)));
    assert!(driver.composer.send().is_empty());
    let mut restored = Driver::with_draft(target(), preferences(), Some(saved));
    assert_eq!(restored.shown().state, State::Uncertain);
    assert!(restored.composer.send().is_empty());
    driver.answer(token, Ok(json!({"accepted":true})));
    assert!(driver.save(true).draft.attachments.is_empty());
    assert!(driver.shown().clips.is_empty());
    assert!(driver.calls.is_empty());
}

#[test]
fn ambiguous_speech_job_recovers_by_status_without_reupload_or_partial_delivery() {
    let mut driver = preview();
    second_clip(&mut driver);
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    let checkpoint = driver.save(true);
    let (token, Call::Clip { payload, .. }) = driver.call() else {
        panic!()
    };
    driver.answer(token, Err("no receipt".into()));
    assert_eq!(driver.shown().state, State::Preview);
    assert!(driver.calls.is_empty());
    let mut restored = Driver::with_draft(target(), preferences(), Some(checkpoint));
    restored.profiles(providers());
    restored.save(true);
    let id = restored.shown().clips[0].id.clone();
    let effects = restored.composer.transcribe(id);
    restored.take(effects);
    let (
        token,
        Call::Clip {
            payload: status, ..
        },
    ) = restored.call()
    else {
        panic!()
    };
    assert_eq!(status["action"], "draft_status");
    assert_eq!(status["job_id"], payload["request_id"]);
    assert!(status.get("audio").is_none());
    restored.answer(
        token,
        Ok(json!({"schema":1,"state":"completed","job_id":status["job_id"],"text":"first"})),
    );
    restored.save(true);
    assert!(restored.calls.is_empty());
    assert_eq!(restored.shown().clips[0].transcript, "first");
    let effects = restored.composer.send();
    restored.take(effects);
    assert!(restored.shown().countdown.is_none());
    restored.save(true);
    let (token, Call::Clip { payload, .. }) = restored.call() else {
        panic!()
    };
    assert_eq!(payload["audio"], voice::audio(&pcm(1)));
    restored.answer(
        token,
        Ok(json!({"schema":1,"state":"failed","job_id":payload["request_id"]})),
    );
    let kept = restored.save(true);
    assert_eq!(kept.draft.attachments.len(), 2);
    assert_eq!(restored.shown().clips[0].transcript, "first");
    assert!(restored.calls.is_empty());
    assert!(restored.shown().notice_visible);
}

#[test]
fn voice_with_existing_files_or_text_never_auto_sends() {
    let mut driver = Driver::new(
        Target {
            draft_revision: Some(1),
            ..target()
        },
        preferences(),
    );
    let effects = driver.composer.press();
    driver.take(effects);
    driver.profiles(providers());
    driver.composer.started();
    assert_eq!(driver.shown().voice_icon, "stop");
    driver.composer.finish_recording();
    let effects = driver.composer.recorded(pcm(2), None);
    driver.take(effects);
    driver.save(true);
    assert!(driver.shown().combined && driver.shown().countdown.is_none());
    let effects = driver.composer.send();
    driver.take(effects);
    assert!(driver.shown().countdown.is_none());
    driver.save(true);
    let (token, Call::Clip { payload, .. }) = driver.call() else {
        panic!()
    };
    driver.composer.update(
        Target {
            draft_revision: Some(2),
            ..target()
        },
        true,
        preferences(),
    );
    driver.answer(
        token,
        Ok(json!({"schema":1,"state":"completed","text":"words","job_id":payload["request_id"]})),
    );
    driver.save(true);
    assert_eq!(driver.shown().state, State::Preview);
    assert!(driver.calls.is_empty() && driver.saves.is_empty());
}

#[test]
fn explicit_session_departure_expires_only_a_live_countdown_once() {
    for expire_first in [false, true] {
        assert!(preview().composer.leaving_session(&target()).is_empty());
        let mut d = automatic();
        let ticket = d.shown().countdown.unwrap();
        if expire_first {
            let effects = d.composer.countdown_elapsed(ticket, elapsed());
            d.take(effects);
        }
        let effects = d.composer.leaving_session(&target());
        d.take(effects);
        assert!(d.composer.countdown_elapsed(ticket, elapsed()).is_empty());
        assert!(d.composer.leaving_session(&target()).is_empty());
        let next = Target {
            key: "next".into(),
            run: "run-2".into(),
            ..target()
        };
        d.composer.update(next, true, preferences());
        d.save(true);
        assert_eq!(d.calls.len(), 1);
        let (_, Call::Voice { payload, .. }) = d.call() else {
            panic!()
        };
        assert_eq!(payload["expected_run_id"], "run-1");
        assert_eq!(payload["expected_conversation_id"], "conv-1");
    }
    for cancel in [false, true] {
        let mut d = automatic();
        if cancel {
            d.composer.cancel_countdown();
        }
        let changed = Target {
            draft_revision: (!cancel).then_some(99),
            ..target()
        };
        let effects = d.composer.leaving_session(&changed);
        assert_eq!(effects.is_empty(), cancel);
        assert!(effects
            .iter()
            .all(|effect| matches!(effect, Effect::BackgroundFailure { .. })));
        assert!(d.shown().countdown.is_none());
        assert!(d.saves.is_empty() && d.calls.is_empty());
    }
}

#[test]
fn composed_departure_finishes_in_the_original_editor_even_across_a_quick_return() {
    for come_back in [false, true] {
        let mut d = preview();
        let original = Target {
            draft_revision: Some(5),
            ..target()
        };
        d.composer.update(original.clone(), true, preferences());
        second_clip(&mut d);
        let effects = d.composer.send();
        d.take(effects);
        assert!(d.shown().countdown.is_none());
        let effects = d.composer.leaving_session(&original);
        d.take(effects);
        let next = Target {
            key: "next".into(),
            run: "run-2".into(),
            ..target()
        };
        let effects = d.composer.update(next.clone(), true, preferences());
        d.take(effects);
        let (load, _) = d.loads.pop_front().unwrap();
        d.composer.loaded(load, None);
        for i in 0..2 {
            d.save(true);
            let (token, Call::Clip { payload, .. }) = d.call() else {
                panic!()
            };
            if come_back && i == 1 {
                let restored = d.composer.update(original.clone(), true, preferences());
                assert!(!restored.iter().any(|e| matches!(e, Effect::Load { .. })));
                assert_eq!(d.shown().state, State::Submitting);
                d.composer.update(next.clone(), true, preferences());
            }
            d.answer(token,Ok(json!({"schema":1,"state":"completed","text":"recording","job_id":payload["request_id"]})));
            d.save(true);
        }
        d.save(true);
        let (token, Call::Compose(message)) = d.call() else {
            panic!()
        };
        assert_eq!(message.target, original);
        assert_eq!(message.recordings.len(), 2);
        d.answer(token, Ok(json!({"accepted":true})));
        assert!(d.save(true).draft.attachments.is_empty());
        assert_eq!(d.shown().key, "next");
        assert!(d.calls.is_empty());
    }
}

#[test]
fn failed_send_checkpoint_reports_the_original_session_after_switching() {
    for composed in [false, true] {
        let mut d = preview();
        if composed {
            second_clip(&mut d);
        }
        let effects = d.composer.send();
        d.take(effects);
        let effects = d.composer.leaving_session(&target());
        d.take(effects);
        d.composer.update(
            Target {
                key: "other".into(),
                ..target()
            },
            true,
            preferences(),
        );
        let (token, _, _) = d.saves.pop_front().unwrap();
        let effects = d.composer.saved(token, false);
        assert!(effects.iter().any(|effect| matches!(effect,
            Effect::BackgroundFailure {session, detail} if session == &target().session && !detail.is_empty())));
        assert!(d.calls.is_empty());
        assert_eq!(d.shown().key, "other");
    }
}

#[test]
fn simultaneous_departures_are_bounded_and_late_errors_follow_each_recipient() {
    let mut d = preview();
    let mut original = target();
    let mut replies = Vec::new();
    for index in 1..=4 {
        let effects = d.composer.send();
        d.take(effects);
        let effects = d.composer.leaving_session(&original);
        d.take(effects);
        d.save(true);
        let (token, Call::Voice { session, .. }) = d.call() else {
            panic!()
        };
        assert_eq!(session, original.session);
        replies.push((token, session));
        original = Target {
            key: format!("local\nclaude/p/other-{index}"),
            session: format!("claude/p/other-{index}"),
            run: format!("other-{index}"),
            ..target()
        };
        let effects = d.composer.update(original.clone(), true, preferences());
        d.take(effects);
        let (load, _) = d.loads.pop_front().unwrap();
        d.composer.loaded(load, None);
        let effects = d.composer.press();
        d.take(effects);
        d.profiles(providers());
        d.composer.started();
        d.composer.stop_recording(false);
        let effects = d.composer.recorded(pcm(1), None);
        d.take(effects);
        d.save(true);
    }
    let id = d.shown().id;
    let effects = d.composer.send();
    d.take(effects);
    assert!(d.shown().countdown.is_none());
    assert!(d
        .composer
        .notice()
        .1
        .contains("Other recordings are still sending"));
    assert!(d.composer.leaving_session(&original).is_empty());
    assert!(d.saves.is_empty() && d.calls.is_empty());
    for (token, expected) in replies.into_iter().rev() {
        let effects = d.composer.answered(token, Err("offline".into()));
        assert!(
            matches!(effects.as_slice(), [Effect::BackgroundFailure {session, ..}] if session == &expected)
        );
        assert_eq!(d.shown().id, id);
    }
    let effects = d.composer.send();
    d.take(effects);
    assert!(d.shown().countdown.is_none());
    d.save(true);
    let (_, Call::Voice { session, .. }) = d.call() else {
        panic!()
    };
    assert_eq!(session, original.session);
}
