//! Exercise the real ordering and persistence boundary with no network,
//! keychain, hgs subprocess, renderer or live agent.
mod collection;
mod inline;
mod private_topics;
mod progress_menu;
mod trusted;
use super::*;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use telegram::Telegram;
use zerus_client_core::settings::Settings;

#[derive(Default)]
struct FakeAdapter {
    cards: RefCell<Vec<(Address, i64, collect::Card)>>,
    deleted: RefCell<Vec<i64>>,
    answers: RefCell<Vec<String>>,
    incoming: RefCell<Vec<Incoming>>,
    poll_offset: Cell<i64>,
    menus: RefCell<Vec<(i64, profile::Role)>>,
    disable_on_poll: Option<Arc<AtomicU64>>,
    pending_failed: Cell<bool>,
    sent: RefCell<Vec<(i64, String)>>,
    visits: RefCell<Vec<Option<String>>>,
    drafts: RefCell<Vec<(Address, u32, String)>>,
    previews: RefCell<Vec<(Address, i64, Option<String>)>>,
    topics: RefCell<Vec<(i64, String)>>,
    edits: RefCell<Vec<(i64, i64, String)>>,
    no_network: Cell<bool>,
    lost_ack: Cell<bool>,
    rate_limit: Cell<bool>,
    split: Cell<bool>,
    downloads: RefCell<Vec<String>>,
    uploads: RefCell<Vec<String>>,
    download_failed: Cell<bool>,
}
impl Adapter for FakeAdapter {
    const ID: &'static str = "fixture";
    const OFFSET_TTL: Option<i64> = Telegram::OFFSET_TTL;

    fn profile_step(&self, _: profile::Step, _: profile::Avatar) -> Result<profile::Step> {
        if self.no_network.get() {
            Err(UNAVAILABLE)
        } else {
            Ok(profile::Step::Synced)
        }
    }
    fn menu(&self, req: &profile::Request, role: profile::Role, _: &[Binding]) -> Result<()> {
        self.menus.borrow_mut().push((req.actor, role));
        Ok(())
    }
    fn inbox_key(&self, link: &Binding) -> Result<inbox::Key> {
        inbox::Key::derive(b"test credential", link)
    }

    fn poll(&self, offset: i64) -> Result<Vec<Incoming>> {
        self.poll_offset.set(offset);
        if let Some(revision) = &self.disable_on_poll {
            revision.fetch_add(1, Ordering::AcqRel);
        }
        if self.no_network.get() {
            return Err(UNAVAILABLE);
        }
        Ok(self.incoming.take())
    }
    fn pending_updates(&self) -> Result<Vec<Incoming>> {
        if self.pending_failed.get() {
            return Err(UNAVAILABLE);
        }
        Ok(self.incoming.borrow().clone())
    }
    fn card(
        &self,
        chat: Address,
        id: Option<i64>,
        card: &collect::Card,
    ) -> std::result::Result<i64, PostFailure> {
        let id = id.unwrap_or(1000 + self.cards.borrow().len() as i64);
        self.cards.borrow_mut().push((chat, id, card.clone()));
        Ok(id)
    }
    fn delete_card(&self, _: Address, id: i64) -> Result<()> {
        self.deleted.borrow_mut().push(id);
        Ok(())
    }
    fn answer_button(&self, _: &str, text: &str) -> Result<()> {
        self.answers.borrow_mut().push(text.into());
        Ok(())
    }
    fn deferred_download(&self, file: RemoteFile) -> voice::Download {
        self.downloads.borrow_mut().push(file.id.clone());
        let failed = self.download_failed.get();
        Box::new(move || {
            if failed {
                Err("File unavailable")
            } else {
                Ok(sample_file(&file.name))
            }
        })
    }
    fn download(&self, file: &RemoteFile) -> Result<Attachment> {
        self.downloads.borrow_mut().push(file.id.clone());
        if self.download_failed.get() {
            return Err("File unavailable");
        }
        Ok(sample_file(&file.name))
    }
    fn album_limit(file: &Attachment) -> usize {
        Telegram::album_limit(file)
    }
    fn post_files(
        &self,
        chat: Address,
        files: &[Attachment],
        caption: Part<'_>,
    ) -> std::result::Result<Option<Prompt>, PostFailure> {
        self.uploads
            .borrow_mut()
            .extend(files.iter().map(|file| file.name.clone()));
        self.post_prompt(chat, caption).map(|(_, prompt)| prompt)
    }
    fn post_prompt(
        &self,
        chat: Address,
        part: Part<'_>,
    ) -> std::result::Result<(usize, Option<Prompt>), PostFailure> {
        let bytes = self.post(chat, part)?;
        Ok((
            bytes,
            Some(Prompt {
                chat,
                message: self.sent.borrow().len() as i64,
                original: json!(part.text),
            }),
        ))
    }
    fn edit_prompt(&self, p: &Prompt, text: Option<&str>) -> std::result::Result<(), PostFailure> {
        self.previews
            .borrow_mut()
            .push((p.chat, p.message, text.map(str::to_string)));
        if self.lost_ack.get() {
            Err(PostFailure::Unknown(UNAVAILABLE))
        } else if self.rate_limit.get() {
            Err(PostFailure::Rejected("limited", 30))
        } else {
            Ok(())
        }
    }
    fn caption<'a>(&self, text: &'a str) -> &'a str {
        Telegram::new(format!("1:{}", "a".repeat(32)))
            .unwrap()
            .caption(text)
    }
    fn draft(
        &self,
        chat: Address,
        id: u32,
        text: &str,
        _link: Option<&crate::session_link::SessionLink>,
    ) -> std::result::Result<(), PostFailure> {
        self.drafts.borrow_mut().push((chat, id, text.into()));
        if self.lost_ack.get() {
            Err(PostFailure::Unknown(UNAVAILABLE))
        } else if self.rate_limit.get() {
            Err(PostFailure::Rejected("limited", 30))
        } else {
            Ok(())
        }
    }
    fn post(&self, id: Address, part: Part<'_>) -> std::result::Result<usize, PostFailure> {
        let text = part.text;
        if self.rate_limit.get() {
            return Err(PostFailure::Rejected("limited", 30));
        }
        self.visits.borrow_mut().push(part.link.map(|l| l.url()));
        self.sent.borrow_mut().push((id.group(), text.into()));
        if self.lost_ack.get() {
            return Err(PostFailure::Unknown(UNAVAILABLE));
        }
        Ok(text.len())
    }
    fn parts<'a>(&self, text: &'a str) -> Vec<&'a str> {
        if self.split.get() && text.len() > 4 {
            vec![&text[..4], &text[4..]]
        } else {
            Telegram::new(format!("1:{}", "a".repeat(32)))
                .unwrap()
                .parts(text)
        }
    }
    fn request_user(&self, _: i64, _: i32) -> Result<()> {
        Ok(())
    }
    fn check_admin(&self, _: i64, _: i64) -> Result<()> {
        if self.no_network.get() {
            Err(UNAVAILABLE)
        } else {
            Ok(())
        }
    }
    fn check_forum(&self, _: i64) -> topics::TopicResult {
        if self.no_network.get() {
            return Err(topics::TopicError::Retry(UNAVAILABLE, Duration::ZERO));
        }
        Ok(())
    }
    fn create_topic(&self, group: i64, title: &str) -> Result<i64> {
        let mut topics = self.topics.borrow_mut();
        topics.push((group, title.to_owned()));
        if self.lost_ack.get() {
            return Err(UNAVAILABLE);
        }
        Ok(41 + topics.len() as i64)
    }
    fn edit_topic(&self, group: i64, thread: i64, title: &str) -> TopicEdit {
        self.edits.borrow_mut().push((group, thread, title.into()));
        if self.rate_limit.get() {
            TopicEdit::RetryAfter(30)
        } else if self.lost_ack.get() {
            TopicEdit::Unconfirmed
        } else {
            TopicEdit::Confirmed
        }
    }
    fn leave(&self, _: i64) -> Result<()> {
        unreachable!()
    }
}

#[derive(Default)]
struct FakeHost {
    file: PathBuf,
    deliveries: RefCell<Vec<String>>,
    attachments: RefCell<Vec<Attachment>>,
    reply_reads: RefCell<Vec<String>>,
    photos: Cell<bool>,
    reply_version: Cell<u8>,
    changed: Cell<bool>,
    moved: Cell<bool>,
    refuse: Cell<bool>,
    pending_input: Cell<bool>,
    gate_race: Cell<bool>,
    probes: Cell<usize>,
    denied: Cell<bool>,
    uncertain_send: Cell<bool>,
    before_send: Cell<bool>,
    stamps: Cell<u32>,
    title: RefCell<String>,
    speech: Arc<std::sync::Mutex<Vec<(String, bool)>>>,
    transcript: String,
    speech_hold: Arc<std::sync::atomic::AtomicBool>,
    working: Cell<bool>,
    reply: Cell<bool>,
    page: RefCell<Option<serde_json::Value>>,
}
impl Sessions for FakeHost {
    fn recognizer(&self, _: &Identity, _: &str) -> voice::Recognize {
        let calls = self.speech.clone();
        let transcript = self.transcript.clone();
        let hold = self.speech_hold.clone();
        Box::new(move |_, request, download, active| {
            calls
                .lock()
                .unwrap()
                .push((request.to_owned(), download.is_some()));
            if let Some(fetch) = download {
                fetch()?;
            }
            while active() && hold.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(transcript)
        })
    }
    fn stamp(&self, _: &Identity) -> Result<Stamp> {
        self.stamps.set(self.stamps.get() + 1);
        if self.changed.get() || self.before_send.get() && self.stamps.get() == 3 {
            return Err(STALE);
        }
        Ok(Stamp {
            current_run: true,
            needs_action: false,
            updated_at: Some(if self.reply.get() { 2. } else { 1. }),
            working: self.working.get(),
            title: self.title.borrow().clone(),
        })
    }
    fn project(&self, _: &Identity) -> Option<(String, String)> {
        Some((
            if self.moved.get() { "new" } else { "design" }.into(),
            "Design".into(),
        ))
    }
    fn read(&self, id: &Identity, _: i64, updates: bool) -> Result<activity::Page> {
        self.stamp(id)?;
        if let Some(page) = self.page.borrow().as_ref() {
            return activity::Page::inspect(page, "run", "conversation", updates);
        }
        let mut d = json!({"cursor":2,"events":[]});
        if self.reply.get() {
            d = json!({"cursor":3,"events":[{"run_id":"run","type":"Stop","seq":3,"detail":"new answer"}]});
        }
        activity::Page::inspect(&d, "run", "conversation", updates)
    }
    fn previous_pending(&self, _: &Identity, _: &str, _: bool) -> Result<bool> {
        self.probes.set(self.probes.get() + 1);
        Ok(self.pending_input.get())
    }
    fn prepare(&self, id: &Identity) -> Result<String> {
        self.stamp(id)?;
        Ok("run".into())
    }
    fn attachment(
        &self,
        _: &Identity,
        run: &str,
        request: &str,
        index: usize,
    ) -> Result<Attachment> {
        assert_eq!(run, "run");
        assert_eq!(request, "attachment-input");
        if self.photos.get() {
            let mut file = sample_file(&format!("item-{index}.png"));
            file.mime = "image/png".into();
            return Ok(file);
        }
        Ok(sample_file(&format!("item-{index}.txt")))
    }
    fn reply_file(
        &self,
        _: &Identity,
        run: &str,
        file: &reply_files::Reference,
    ) -> Result<Attachment> {
        assert_eq!(run, "run");
        self.reply_reads.borrow_mut().push(file.path.clone());
        if file.path == "missing.png" {
            return Err(FILE_READ);
        }
        let mut attachment = sample_file(file.path.rsplit('/').next().unwrap());
        attachment.bytes = vec![self.reply_version.get()].into();
        if attachment.name.ends_with(".png") {
            attachment.mime = "image/png".into();
        }
        Ok(attachment)
    }
    fn deliver(
        &self,
        _: &'static str,
        id: &Identity,
        run: &str,
        text: &str,
        attachments: Vec<Attachment>,
        request: String,
    ) -> std::result::Result<Option<String>, InputFailure> {
        self.stamp(id).map_err(InputFailure::NotStarted)?;
        if self.refuse.get() {
            return Err(InputFailure::NotStarted(STALE));
        }
        if self.denied.get() {
            return Err(InputFailure::Refused(super::collect::Refusal::Attention));
        }
        assert_eq!(run, "run");
        let s = load(&self.file);
        let sending = s.links.iter().find(|l| l.sending).unwrap();
        assert_eq!(sending.id.selection.session, id.selection.session);
        assert!(sending.cursor.requests.contains(&request));
        assert_eq!(s.offset, 11);
        if self.gate_race.replace(false) {
            return Err(InputFailure::Pending);
        }
        self.attachments.borrow_mut().extend(attachments);
        self.deliveries.borrow_mut().push(text.to_owned());
        if self.uncertain_send.get() {
            return Err(InputFailure::Unknown(UNAVAILABLE));
        }
        Ok(None)
    }
}
fn load(path: &std::path::Path) -> Store {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}
fn fresh_launch() -> topics::Launch {
    topics::Launch {
        private_account: None,
        changed: Arc::new(|| {}),
        computer: String::new(),
        launch: "launch".into(),
        project: "design".into(),
        created: 100,
        retry: None,
        expires: Instant::now() + Duration::from_secs(120),
    }
}

#[test]
fn temporary_reads_can_retry_but_topic_creation_and_changed_projects_never_do() {
    use topics::TopicError::{Retry, Stop};
    let (_temp, mut w) = fixture();
    let mut id = w.store.links.remove(0).id;
    let launch = fresh_launch();
    id.launch = Some(launch.launch.clone());
    let group = forum(-21, Some("design"));
    let attempt = |w: &mut Worker<FakeAdapter, FakeHost>| {
        w.attach_topic(
            id.clone(),
            &group,
            TopicTitle::new(None, "Review"),
            Some(&launch),
            None,
        )
    };
    w.api.as_ref().unwrap().no_network.set(true);
    assert!(matches!(attempt(&mut w), Err(Retry(UNAVAILABLE, _))));
    w.api.as_ref().unwrap().no_network.set(false);
    w.host.page.replace(Some(json!({"cursor":2})));
    assert!(matches!(attempt(&mut w), Err(Retry(activity::OFFLINE, _))));
    w.host.page.replace(None);
    w.host.moved.set(true);
    assert_eq!(attempt(&mut w), Err(Stop(STALE)));
    assert!(w.api.as_ref().unwrap().topics.borrow().is_empty());
    w.host.moved.set(false);
    w.api.as_ref().unwrap().lost_ack.set(true);
    assert_eq!(attempt(&mut w), Err(Stop(UNAVAILABLE)));
    assert_eq!(w.api.as_ref().unwrap().topics.borrow().len(), 1);
    assert!(w.store.links.is_empty());
}

#[test]
fn automatic_export_recovers_on_a_later_read_with_a_single_topic() {
    let (_temp, mut w) = fixture();
    let mut id = w.store.links.remove(0).id;
    let launch = fresh_launch();
    id.launch = Some(launch.launch.clone());
    let group = forum(-21, Some("design"));
    let title = TopicTitle::new(None, "Review");
    w.api.as_ref().unwrap().no_network.set(true);
    assert!(matches!(
        w.attach_topic(id.clone(), &group, title.clone(), Some(&launch), None),
        Err(topics::TopicError::Retry(_, _))
    ));
    w.api.as_ref().unwrap().no_network.set(false);
    w.attach_topic(id, &group, title, Some(&launch), None)
        .unwrap();
    assert_eq!(w.api.as_ref().unwrap().topics.borrow().len(), 1);
    assert_eq!(load(&w.file).links.len(), 1);
}
fn fixture() -> (tempfile::TempDir, Worker<FakeAdapter, FakeHost>) {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("store.json");
    let selection = Selection {
        computer: String::new(),
        session: "durable".into(),
        run: "run".into(),
        conversation: "conversation".into(),
    };
    let binding = Binding {
        draft: Draft::default(),
        update_override: None,
        batches: Vec::new(),
        access: Default::default(),
        id: Identity {
            selection,
            machine: "computer".into(),
            launch: None,
        },
        key: "binding".into(),
        input_after: 0,
        paused: false,
        uncertain: false,
        missed_notice: None,
        sending: false,
        cursor: Cursor::default(),
        inbox: VecDeque::new(),
        progress: None,
        posting: false,
        problem: None,
        polled: None,
        chat: Chat {
            topic: None,
            scope: Scope::Session,
            id: Address::Group(-17),
            title: "Example".into(),
            message: 5,
            large: false,
        },
    };
    let store = Store {
        account: Some(Account {
            voice: None,
            key: "fixture".into(),
            bot: Person {
                id: 3,
                name: "test_bot".into(),
            },
            owner: Person {
                id: 7,
                name: "person".into(),
            },
        }),
        links: vec![binding],
        offset: 0,
        last_update: 0,
        ..Store::default()
    };
    (
        temp,
        Worker {
            downloads: Arc::new(tokio::sync::Semaphore::new(3)),
            transfers: None,
            picker: None,
            voice_job: None,
            voice_options: Vec::new(),
            activation: Default::default(),
            typing: None,
            store,
            host: FakeHost {
                file: file.clone(),
                ..Default::default()
            },
            file,
            api: Some(FakeAdapter::default()),
            pending: None,
            fault: None,
            poll_error: None,
            stopped: false,
            next: 0,
            input_next: 0,
            auto_error: None,
            profile_step: None,
            settings_changed: None,
            launches: VecDeque::new(),
        },
    )
}
fn sample_file(name: &str) -> Attachment {
    Attachment {
        name: name.into(),
        mime: "text/plain".into(),
        bytes: Arc::from(b"example".as_slice()),
        reference: String::new(),
    }
}

fn msg(id: i64, actor: i64, chat: i64) -> Incoming {
    Incoming {
        id,
        event: Some(Event::Message {
            russian: false,
            album: None,
            photo: false,
            date: chrono::Utc::now().timestamp() + 1,
            forward: None,
            chat: Address::Group(chat),
            actor,
            message: id,
            text: "private prompt".into(),
            file: None,
        }),
    }
}

fn registry(dir: &Path, settings: &Settings, replay: bool) -> Messaging {
    start(
        || {},
        dir,
        crate::pump::Pump::default(),
        crate::actions::Actions::new(dir.join("marks")),
        settings.clone(),
        replay,
    )
}

fn status(registry: &Messaging, id: &str) -> Result<View> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    registry.request(id, (Command::Status, None, tx))?;
    rx.blocking_recv().unwrap()
}

#[test]
fn extension_owns_the_existing_store_only_while_enabled() {
    const KEY: &str = "extensions/messaging.telegram";
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("external-chat-v1.json");
    let settings = Settings::open(dir.join("settings.json"), None);
    assert!(settings.flag(KEY));
    settings.set(KEY, json!(false)).unwrap();
    let registry = registry(dir, &settings, false);
    assert_eq!(status(&registry, Telegram::ID).err(), Some(UNAVAILABLE));
    assert!(!path.with_extension("lock").exists());
    let saved = serde_json::to_vec(&Store {
        offset: 123,
        ..Store::default()
    })
    .unwrap();
    fsx::write_private_durable(&path, &saved).unwrap();
    for _ in 0..2 {
        settings.set(KEY, json!(true)).unwrap();
        assert_eq!(
            status(&registry, "messaging.unknown").err(),
            Some(UNAVAILABLE)
        );
        assert!(status(&registry, Telegram::ID).unwrap().account.is_none());
        assert!(claim(&path).is_err());
        settings.set(KEY, json!(false)).unwrap();
        assert_eq!(status(&registry, Telegram::ID).err(), Some(UNAVAILABLE));
        assert!(claim(&path).is_ok());
        assert_eq!(std::fs::read(&path).unwrap(), saved);
    }
}

#[test]
fn replay_and_unreadable_preferences_never_activate_a_messenger() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let settings = Settings::open(dir.join("settings.json"), None);
    assert!(settings.readable());
    assert_eq!(
        status(&registry(dir, &settings, true), Telegram::ID).err(),
        Some(UNAVAILABLE)
    );
    let broken = dir.join("broken.json");
    std::fs::write(&broken, b"{").unwrap();
    let settings = Settings::open(broken, None);
    assert!(!settings.readable());
    assert_eq!(
        status(&registry(dir, &settings, false), Telegram::ID).err(),
        Some(UNAVAILABLE)
    );
    assert!(!dir.join(Telegram::FILE).with_extension("lock").exists());
}

#[test]
fn disabling_during_a_poll_stops_both_directions_without_advancing_the_binding() {
    let (_temp, mut w) = fixture();
    let revision = Arc::<AtomicU64>::default();
    w.activation = runtime::Activation::capture(&revision);
    let api = w.api.as_mut().unwrap();
    api.disable_on_poll = Some(revision);
    api.incoming.replace(vec![msg(10, 7, -17)]);
    w.host.reply.set(true);
    w.persist().unwrap();
    let before = std::fs::read(&w.file).unwrap();
    assert_eq!(w.tick(), Err(UNAVAILABLE));
    assert!(w.host.deliveries.borrow().is_empty());
    assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());
    assert_eq!(w.store.offset, 0);
    assert_eq!(std::fs::read(&w.file).unwrap(), before);
}

#[test]
fn same_update_after_restart_never_reaches_a_second_session() {
    let (_temp, mut w) = fixture();
    w.api.as_ref().unwrap().incoming.replace(vec![
        msg(4, 7, -17),
        msg(6, 8, -17),
        msg(7, 7, -18),
        msg(10, 7, -17),
    ]);
    w.tick().unwrap();
    assert_eq!(&*w.host.deliveries.borrow(), &["private prompt"]);
    w.store = load(&w.file);
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(10, 7, -17)]);
    w.tick().unwrap();
    assert_eq!(w.host.deliveries.borrow().len(), 1);
    assert!(!std::fs::read_to_string(&w.file)
        .unwrap()
        .contains("private prompt"));
}

#[test]
fn retry_poll_but_never_retry_uncertain_output() {
    let (_temp, mut w) = fixture();
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(10, 7, -17)]);
    w.api.as_ref().unwrap().no_network.set(true);
    assert_eq!(w.tick(), Err(UNAVAILABLE));
    assert_eq!(w.store.offset, 0);
    assert!(w.host.deliveries.borrow().is_empty());
    let a = w.api.as_ref().unwrap();
    a.no_network.set(false);
    a.lost_ack.set(true);
    w.host.reply.set(true);
    w.tick().unwrap();
    w.store = load(&w.file);
    assert!(w.store.links[0].uncertain);
    w.tick().unwrap();
    assert_eq!(
        &*w.api.as_ref().unwrap().sent.borrow(),
        &[(-17, "new answer".into())]
    );
    assert!(!std::fs::read_to_string(&w.file)
        .unwrap()
        .contains("new answer"));
}

#[test]
fn other_members_cannot_send_input_or_interrupt_owner_delivery() {
    let (_temp, mut w) = fixture();
    w.host.reply.set(true);
    w.api.as_ref().unwrap().incoming.replace(vec![
        msg(7, 8, -17),
        Incoming { id: 8, event: None },
        msg(9, 7, -18),
    ]);
    w.tick().unwrap();
    assert!(w.host.deliveries.borrow().is_empty());
    assert_eq!(
        &*w.api.as_ref().unwrap().sent.borrow(),
        &[(-17, "new answer".into())]
    );
    w.store = load(&w.file);
    w.store.recover();
    assert!(!w.store.links[0].paused);
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(10, 7, -17)]);
    w.tick().unwrap();
    assert_eq!(&*w.host.deliveries.borrow(), &["private prompt"]);
}

#[test]
fn changed_source_cannot_export_another_conversation() {
    let (_temp, mut w) = fixture();
    w.host.reply.set(true);
    w.host.changed.set(true);
    w.tick().unwrap();
    assert_eq!(w.store.links[0].problem, Some(STALE));
    assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());
}

#[test]
fn disk_failure_cannot_admit_input() {
    let (temp, mut w) = fixture();
    w.file = temp.path().to_owned();
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(10, 7, -17)]);
    assert_eq!(w.tick(), Err(STATE));
    assert!(w.stopped);
    assert!(w.host.deliveries.borrow().is_empty());
}

#[test]
fn pairing_fences_only_its_own_backlog_and_keeps_the_open_chat_link() {
    let (_temp, mut w) = fixture();
    let mut second = w.store.links[0].clone();
    second.chat.id = Address::Group(-18);
    second.id.selection.session = "second".into();
    w.store.offset = 10;
    let api = w.api.as_ref().unwrap();
    let mut sibling = msg(10, 7, -17);
    if let Some(Event::Message { message, .. }) = &mut sibling.event {
        *message = 200;
    }
    api.incoming
        .replace(vec![sibling, msg(11, 7, -18), msg(50, 8, -18)]);
    api.pending_failed.set(true);
    assert_eq!(
        w.attach(second.id.clone(), second.chat.clone(), None),
        Err(UNAVAILABLE)
    );
    assert_eq!(w.store.links.len(), 1);
    w.api.as_ref().unwrap().pending_failed.set(false);
    w.attach(second.id, second.chat, None).unwrap();
    w.store = load(&w.file);
    assert_eq!(w.store.offset, 10);
    assert_eq!(w.store.links[1].chat.message, 5);
    assert_eq!(w.store.links[1].input_after, 11);
    w.tick().unwrap();
    assert_eq!(w.store.offset, 11);
    assert_eq!(w.host.deliveries.borrow().len(), 1);
    // Telegram repeats the unacknowledged tail on the next poll.
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(11, 7, -18), msg(12, 7, -18)]);
    w.host.changed.set(true);
    w.tick().unwrap();
    let store = load(&w.file);
    assert_eq!(store.offset, 13);
    assert_eq!(store.links[1].inbox.len(), 1);
    assert_eq!(w.host.deliveries.borrow().len(), 1);
}

#[test]
fn cancelling_the_last_selector_keeps_a_connected_bot_listening_for_private_commands() {
    let (_temp, mut w) = fixture();
    let id = w.store.links[0].id.clone();
    let selector = || {
        Pending::new(Pairing::Group {
            id: id.clone(),
            candidate: None,
        })
    };
    w.pending = Some(selector());
    w.poll_error = Some(UNAVAILABLE);
    w.cancel();
    assert_eq!(w.poll_error, Some(UNAVAILABLE));
    w.store.links[0].pause();
    w.pending = Some(selector());
    w.cancel();
    assert_eq!(w.poll_error, Some(UNAVAILABLE));
    assert!(w.api.is_some());
    assert!(w.polling());
    w.pending = Some(selector());
    assert!(w.polling());
    assert_eq!(w.poll_error, Some(UNAVAILABLE));
    w.api = None;
    w.fault = Some(LOCKED);
    w.cancel();
    assert_eq!(w.fault, Some(LOCKED));
}

#[test]
fn pairing_skips_history_and_never_steals_a_chat_or_session() {
    let (_temp, mut w) = fixture();
    let original = w.store.links.remove(0);
    w.host.reply.set(true);
    w.attach(original.id.clone(), original.chat.clone(), None)
        .unwrap();
    assert_eq!(load(&w.file).links[0].cursor.seq, 3);
    w.tick().unwrap();
    assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());
    let mut another = original.id.clone();
    another.selection.session = "elsewhere".into();
    assert_eq!(w.attach(another, original.chat.clone(), None), Err(LINKED));
    let mut chat = original.chat;
    chat.id = Address::Group(-100);
    assert_eq!(w.attach(original.id, chat, None), Err(LINKED));
    assert_eq!(w.store.links.len(), 1);
}

#[test]
fn only_the_verified_owner_can_select_a_group_with_the_current_ticket() {
    let (_temp, mut w) = fixture();
    let link = w.store.links.remove(0);
    let p = Pending::new(Pairing::Group {
        id: link.id,
        candidate: None,
    });
    let key = p.nonce.clone();
    w.pending = Some(p);
    for (id, actor, nonce) in [(1, 8, key.clone()), (2, 7, "old".into()), (3, 7, key)] {
        let event = Event::PairChat(nonce, actor, link.chat.clone(), false);
        w.api.as_ref().unwrap().incoming.replace(vec![Incoming {
            id,
            event: Some(event),
        }]);
        w.tick().unwrap();
        assert_eq!(
            matches!(
                &w.pending.as_ref().unwrap().pairing,
                Pairing::Group {
                    candidate: Some(_),
                    ..
                }
            ),
            id == 3
        );
        assert!(w.store.links.is_empty());
    }
}

#[test]
fn old_poll_cursor_accepts_new_telegram_sequence_after_inactivity() {
    // The local timestamp can lag the last Telegram update by up to a day.
    for (age, reset) in [
        (86400 - 1, false),
        (7 * 86400 - 19 * 3600, true),
        (8 * 86400, true),
    ] {
        let (_temp, mut w) = fixture();
        w.store.last_update = chrono::Utc::now().timestamp() - age;
        w.store.offset = 900;
        w.api
            .as_ref()
            .unwrap()
            .incoming
            .replace(vec![msg(10, 7, -17)]);
        w.tick().unwrap();
        assert_eq!(
            w.api.as_ref().unwrap().poll_offset.get(),
            if reset { 0 } else { 900 }
        );
        assert_eq!(w.host.deliveries.borrow().len(), usize::from(reset));
    }
}

#[test]
fn other_members_do_not_discard_queued_owner_input() {
    let (_temp, mut w) = fixture();
    w.host.changed.set(true);
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(9, 7, -17)]);
    w.tick().unwrap();
    assert_eq!(load(&w.file).links[0].inbox.len(), 1);
    w.host.changed.set(false);
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(10, 8, -17)]);
    w.tick().unwrap();
    assert_eq!(&*w.host.deliveries.borrow(), &["private prompt"]);
    assert!(load(&w.file).links[0].inbox.is_empty());
}

#[test]
fn refusal_alert_survives_restart_and_normal_traffic_only_if_the_notice_failed() {
    for failed in [false, true] {
        let (_temp, mut w) = fixture();
        w.host.denied.set(true);
        let api = w.api.as_ref().unwrap();
        api.rate_limit.set(failed);
        api.incoming.replace(vec![msg(10, 7, -17)]);
        w.tick().unwrap();
        assert_eq!(
            w.api.as_ref().unwrap().sent.borrow().len(),
            usize::from(!failed)
        );
        assert!(!std::fs::read_to_string(&w.file)
            .unwrap()
            .contains("private prompt"));
        w.store = load(&w.file);
        w.store.recover();
        let alert = w.store.links[0].missed_notice.clone();
        assert_eq!(alert.is_some(), failed);
        assert!(w.store.links[0].inbox.is_empty());
        assert!(!w.store.links[0].uncertain);
        w.api.as_ref().unwrap().rate_limit.set(false);
        w.host.denied.set(false);
        w.host.reply.set(true);
        w.tick().unwrap();
        assert_eq!(load(&w.file).links[0].missed_notice, alert);
        assert!(w.host.deliveries.borrow().is_empty());
    }
}

#[test]
fn a_stale_dismissal_cannot_clear_a_newer_refusal_or_a_different_binding() {
    let (_temp, mut w) = fixture();
    w.host.denied.set(true);
    for (id, failed) in [(10, true), (11, false), (12, true)] {
        let api = w.api.as_ref().unwrap();
        api.rate_limit.set(failed);
        api.incoming.replace(vec![msg(id, 7, -17)]);
        let prior = w.store.links[0].missed_notice.clone();
        w.tick().unwrap();
        let link = &mut w.store.links[0];
        let alert = link.missed_notice.clone().unwrap();
        assert_eq!(prior.as_ref() != Some(&alert), failed);
        assert_eq!(link.dismiss("old-binding", &alert), Err(STALE));
        if id == 12 {
            assert_eq!(
                link.dismiss("binding", prior.as_deref().unwrap()),
                Err(STALE)
            );
            link.dismiss("binding", &alert).unwrap();
            assert!(link.missed_notice.is_none());
        }
    }
}

#[test]
fn partial_send_stays_stopped_if_the_original_message_is_unavailable() {
    let (_temp, mut w) = fixture();
    w.host.reply.set(true);
    w.api.as_ref().unwrap().split.set(true);
    w.tick().unwrap();
    w.host.reply.set(false);
    w.tick().unwrap();
    let link = &w.store.links[0];
    assert!(link.problem.unwrap().starts_with("Sending stopped"));
    assert_eq!(link.progress.as_ref().unwrap().sent, 4);
    assert_eq!(w.api.as_ref().unwrap().sent.borrow().len(), 1);
}

#[test]
fn offline_input_survives_restart_and_a_second_preflight_refusal() {
    let (_temp, mut w) = fixture();
    w.host.changed.set(true);
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(10, 7, -17)]);
    w.tick().unwrap();
    w.store = load(&w.file);
    w.store.recover();
    assert_eq!(w.store.links[0].inbox.len(), 1);
    let bytes = std::fs::read_to_string(&w.file).unwrap();
    assert!(!bytes.contains("private prompt") && !bytes.contains("test credential"));
    w.host.changed.set(false);
    w.host.refuse.set(true);
    w.tick().unwrap();
    w.store = load(&w.file);
    assert!(!w.store.links[0].uncertain);
    assert_eq!(w.store.links[0].inbox.len(), 1);
    w.host.refuse.set(false);
    w.store.links[0].id.selection.run = "old".into();
    w.tick().unwrap();
    w.tick().unwrap();
    assert_eq!(&*w.host.deliveries.borrow(), &["private prompt"]);
    assert!(!std::fs::read_to_string(&w.file)
        .unwrap()
        .contains("private prompt"));
    assert_eq!(load(&w.file).links[0].id.selection.run, "run");
}

#[test]
fn final_preflight_failure_and_confirmed_rate_limit_keep_the_unsent_answer() {
    let (_temp, mut w) = fixture();
    w.host.reply.set(true);
    w.host.before_send.set(true);
    w.tick().unwrap();
    assert_eq!(w.store.links[0].problem, Some(STALE));
    assert_eq!(w.store.links[0].cursor.seq, 0);
    w.api.as_ref().unwrap().rate_limit.set(true);
    w.tick().unwrap();
    w.store = load(&w.file);
    w.store.recover();
    assert!(!w.store.links[0].uncertain);
    assert_eq!(w.store.links[0].cursor.seq, 0);
    w.api.as_ref().unwrap().rate_limit.set(false);
    w.tick().unwrap();
    assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());
    w.store.links[0].progress.as_mut().unwrap().retry_at = 0;
    w.tick().unwrap();
    w.tick().unwrap();
    assert_eq!(
        &*w.api.as_ref().unwrap().sent.borrow(),
        &[(-17, "new answer".into())]
    );
}

#[test]
fn blank_telegram_parts_do_not_block_the_next_row_or_shift_resume_offsets() {
    for (kind, prefix) in [("Stop", ""), ("UserPromptSubmit", "👤 You via Zerus\n")] {
        let (_temp, mut w) = fixture();
        let body = "x".repeat(4096 - prefix.encode_utf16().count());
        w.host.page.replace(Some(json!({"cursor":2,"events":[
            {"run_id":"run","type":kind,"seq":1,"detail":format!("{body}\n")},
            {"run_id":"run","type":"Stop","seq":2,"detail":"next"}
        ]})));
        w.tick().unwrap();
        assert!(load(&w.file).links[0].progress.is_none());
        w.tick().unwrap();
        assert_eq!(
            &*w.api.as_ref().unwrap().sent.borrow(),
            &[(-17, format!("{prefix}{body}")), (-17, "next".into())]
        );
    }

    let (_temp, mut w) = fixture();
    let first = "🚀".repeat(2048);
    let blank = " ".repeat(4096);
    let second = "中".repeat(4096);
    let text = format!("{first}{blank}{second}done");
    w.host.page.replace(Some(json!({"cursor":1,"events":[
        {"run_id":"run","type":"Stop","seq":1,"detail":text}
    ]})));
    w.tick().unwrap();
    w.store = load(&w.file);
    assert_eq!(
        w.store.links[0].progress.as_ref().unwrap().sent,
        first.len()
    );
    w.api.as_ref().unwrap().rate_limit.set(true);
    w.tick().unwrap();
    w.store = load(&w.file);
    let progress = w.store.links[0].progress.as_mut().unwrap();
    assert_eq!(progress.sent, first.len());
    progress.retry_at = 0;
    w.api.as_ref().unwrap().rate_limit.set(false);
    w.tick().unwrap();
    w.store = load(&w.file);
    assert_eq!(
        w.store.links[0].progress.as_ref().unwrap().sent,
        text.len() - 4
    );
    w.tick().unwrap();
    assert_eq!(
        &*w.api.as_ref().unwrap().sent.borrow(),
        &[(-17, first), (-17, second), (-17, "done".into())]
    );
}

#[test]
fn opencode_resumes_the_original_input_without_consuming_an_interleaved_answer() {
    let anchor = json!({"type":"AgentMessage","message_id":"old","at":1,"detail":"old"});
    let answer =
        json!({"type":"AgentMessage","message_id":"answer","at":3,"detail":"first answer"});
    let last = json!({"type":"AgentMessage","message_id":"last","at":5,"detail":"last answer"});
    let page = |events| json!({"agent":"opencode","history_truncated":true,"events":events});
    for (reject, promote) in [(false, true), (true, true), (false, false)] {
        let (_temp, mut w) = fixture();
        let initial = page(json!([anchor]));
        w.store.links[0].cursor = activity::Page::parse(&initial, "run", "conversation")
            .unwrap()
            .baseline();
        let body = "x".repeat(if reject { 12 } else { 4090 });
        let mut input = json!({"type":"UserPromptSubmit","message_id":"input","at":2,
            "detail":body,"delivery_state":"queued"});
        w.host.page.replace(Some(page(json!([anchor, input]))));
        w.api.as_ref().unwrap().rate_limit.set(reject);
        w.tick().unwrap();
        w.store = load(&w.file);
        w.store.recover();
        let progress = w.store.links[0].progress.as_mut().unwrap();
        assert_eq!(progress.sent == 0, reject);
        progress.retry_at = 0;
        w.api.as_ref().unwrap().rate_limit.set(false);
        if promote {
            input.as_object_mut().unwrap().remove("delivery_state");
            input["at"] = json!(4);
        }
        w.host
            .page
            .replace(Some(page(json!([anchor, answer, input, last]))));
        w.tick().unwrap();
        w.store = load(&w.file);
        w.store.recover();
        assert!(w.store.links[0].progress.is_none());
        for _ in 0..3 {
            w.tick().unwrap();
        }
        let sent = w.api.as_ref().unwrap().sent.borrow();
        let parts = if reject { 1 } else { 2 };
        assert_eq!(sent.len(), parts + 2);
        assert_eq!(
            sent[..parts]
                .iter()
                .map(|(_, text)| text.as_str())
                .collect::<String>(),
            format!("👤 You via Zerus\n{body}")
        );
        assert_eq!(sent[parts].1, "first answer");
        assert_eq!(sent[parts + 1].1, "last answer");
    }
}

#[test]
fn opencode_cannot_resume_with_a_changed_source_or_an_identical_copy() {
    let (_temp, mut w) = fixture();
    let mut input = json!({"type":"UserPromptSubmit","message_id":"q","at":2,
        "detail":"body","delivery_state":"queued"});
    let copy = json!({"type":"UserPromptSubmit","message_id":"copy","at":4,"detail":"body"});
    w.host
        .page
        .replace(Some(json!({"agent":"opencode","events":[input]})));
    w.api.as_ref().unwrap().rate_limit.set(true);
    w.tick().unwrap();
    w.api.as_ref().unwrap().rate_limit.set(false);
    w.store.links[0].progress.as_mut().unwrap().retry_at = 0;
    input["detail"] = json!("edited");
    w.host
        .page
        .replace(Some(json!({"agent":"opencode","events":[copy,input]})));
    w.tick().unwrap();
    assert!(w.store.links[0]
        .problem
        .unwrap()
        .starts_with("Sending stopped"));
    assert!(w.store.links[0].progress.is_some());
    assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());
}

#[test]
fn previously_rejected_blank_tail_finishes_without_another_post() {
    let (_temp, mut w) = fixture();
    w.host.page.replace(Some(json!({"cursor":1,"events":[
        {"run_id":"run","type":"Stop","seq":1,"detail":"sent\n"}
    ]})));
    w.api.as_ref().unwrap().rate_limit.set(true);
    w.tick().unwrap();
    let old = w.store.links[0].progress.as_mut().unwrap();
    old.sent = 4;
    old.retry_at = 0;
    w.api.as_ref().unwrap().rate_limit.set(false);
    w.tick().unwrap();
    let link = &load(&w.file).links[0];
    assert_eq!(link.cursor.seq, 1);
    assert!(link.progress.is_none());
    assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());
}

#[test]
fn multipart_progress_survives_inbound_delivery_and_restarts_without_storing_output() {
    let (_temp, mut w) = fixture();
    w.host.reply.set(true);
    w.api.as_ref().unwrap().split.set(true);
    w.tick().unwrap();
    assert_eq!(load(&w.file).links[0].progress.as_ref().unwrap().sent, 4);
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(10, 7, -17)]);
    w.tick().unwrap();
    w.store = load(&w.file);
    w.store.recover();
    assert_eq!(w.store.links[0].progress.as_ref().unwrap().sent, 8);
    assert!(!std::fs::read_to_string(&w.file).unwrap().contains("answer"));
    w.tick().unwrap();
    assert_eq!(
        &*w.api.as_ref().unwrap().sent.borrow(),
        &[
            (-17, "new ".into()),
            (-17, "answ".into()),
            (-17, "er".into())
        ]
    );
    assert!(load(&w.file).links[0].progress.is_none());
}

#[test]
fn incoming_and_outgoing_crash_reservations_are_never_replayed() {
    let (_temp, mut w) = fixture();
    for incoming in [true, false] {
        let l = &mut w.store.links[0];
        l.sending = incoming;
        l.posting = !incoming;
        l.uncertain = false;
        w.persist().unwrap();
        w.store = load(&w.file);
        w.store.recover();
        assert!(w.store.links[0].uncertain);
        w.tick().unwrap();
        assert!(w.host.deliveries.borrow().is_empty());
        assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());
    }
}

#[test]
fn aliases_share_one_binding_and_legacy_duplicates_are_paused() {
    let (_temp, mut w) = fixture();
    let mut other = w.store.links[0].clone();
    other.id.selection.computer = "second".into();
    other.chat.id = Address::Group(-18);
    assert_eq!(
        w.store.index(&other.id.selection, Some("computer")),
        Some(0)
    );
    assert_eq!(w.store.index(&other.id.selection, Some("another")), None);
    assert_eq!(
        w.attach(other.id.clone(), other.chat.clone(), None),
        Err(LINKED)
    );
    w.store.links.push(other);
    w.store.recover();
    assert!(w.store.links.iter().all(|l| l.paused));
    assert_eq!(
        w.store
            .index(&w.store.links[1].id.selection, Some("computer")),
        Some(1)
    );
}

#[test]
fn another_worker_cannot_claim_a_store_until_the_first_exits() {
    let (_temp, mut w) = fixture();
    let lock = claim(&w.file).unwrap();
    w.persist().unwrap();
    w.persist().unwrap();
    assert!(claim(&w.file).is_err());
    drop(lock);
    assert!(claim(&w.file).is_ok());
}

#[test]
fn credential_cleanup_survives_a_locked_vault_with_no_live_account() {
    let (_temp, mut w) = fixture();
    w.store = Store {
        cleanup: Some("opaque".into()),
        ..Store::default()
    };
    w.persist().unwrap();
    assert_eq!(w.finish_cleanup(|_| Err(LOCKED)), Err(LOCKED));
    w.store = load(&w.file);
    assert!(w.store.account.is_none() && w.store.links.is_empty());
    assert_eq!(w.store.cleanup.as_deref(), Some("opaque"));
    w.finish_cleanup(|key| {
        assert_eq!(key, "opaque");
        Ok(())
    })
    .unwrap();
    assert!(load(&w.file).cleanup.is_none());
    w.finish_cleanup(|_| panic!("already deleted")).unwrap();
}

#[test]
fn a_full_inbox_does_not_acknowledge_new_messages() {
    use std::os::unix::fs::MetadataExt;
    let (_temp, mut w) = fixture();
    let key = w
        .api
        .as_ref()
        .unwrap()
        .inbox_key(&w.store.links[0])
        .unwrap();
    w.store.links[0].inbox =
        VecDeque::from(vec![key.seal("waiting".to_owned()).unwrap(); MAX_INBOX]);
    w.host.changed.set(true);
    w.persist().unwrap();
    // A durable save would atomically replace this file.
    let original = std::fs::File::open(&w.file).unwrap();
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(10, 7, -17)]);
    w.tick().unwrap();
    let store = load(&w.file);
    assert_eq!(store.offset, 0);
    assert_eq!(store.last_update, 0);
    assert_eq!(
        original.metadata().unwrap().ino(),
        std::fs::metadata(&w.file).unwrap().ino()
    );
    assert_eq!(store.links[0].inbox.len(), MAX_INBOX);
    assert!(w.host.deliveries.borrow().is_empty());

    // Ignored updates before the blocked message still advance the offset.
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![msg(9, 8, -17), msg(10, 7, -17)]);
    w.tick().unwrap();
    let store = load(&w.file);
    assert_eq!(store.offset, 10);
    assert!(store.last_update > 0);
    assert_eq!(store.links[0].inbox.len(), MAX_INBOX);
}

#[test]
fn queued_text_opens_only_for_the_original_binding_and_conversation() {
    let (_temp, w) = fixture();
    let adapter = w.api.as_ref().unwrap();
    let mut link = w.store.links[0].clone();
    let pending = adapter
        .inbox_key(&link)
        .unwrap()
        .seal("prompt".into())
        .unwrap();
    link.id.selection.run = "new run".into();
    assert_eq!(
        adapter.inbox_key(&link).unwrap().open(&pending).unwrap(),
        "prompt"
    );
    link.id.selection.conversation = "other".into();
    assert!(adapter.inbox_key(&link).unwrap().open(&pending).is_err());
}

fn file_message(actor: i64, chat: i64, caption: &str) -> Incoming {
    Incoming {
        id: 10,
        event: Some(Event::Message {
            russian: false,
            album: None,
            photo: false,
            date: chrono::Utc::now().timestamp() + 1,
            forward: None,
            actor,
            chat: Address::Group(chat),
            message: 10,
            text: caption.into(),
            file: Some(RemoteFile {
                voice_seconds: None,
                id: "private-token-for-file".into(),
                name: "private-document.md".into(),
                size: Some(7),
            }),
        }),
    }
}

#[test]
fn encrypted_file_and_optional_caption_survive_restart_as_one_input() {
    for caption in ["", "look at this 📸"] {
        let (_temp, mut w) = fixture();
        w.host.changed.set(true);
        w.api
            .as_ref()
            .unwrap()
            .incoming
            .replace(vec![file_message(7, -17, caption)]);
        w.tick().unwrap();
        assert!(w.api.as_ref().unwrap().downloads.borrow().is_empty());
        let serialized = std::fs::read_to_string(&w.file).unwrap();
        assert!(!serialized.contains("private-") && !serialized.contains("look at"));
        w.store = load(&w.file);
        w.store.recover();
        w.host.changed.set(false);
        w.tick().unwrap();
        w.store = load(&w.file);
        w.store.recover();
        w.tick().unwrap();
        assert_eq!(&*w.host.deliveries.borrow(), &[caption]);
        assert_eq!(
            &*w.host.attachments.borrow(),
            &[sample_file("private-document.md")]
        );
        assert_eq!(
            &*w.api.as_ref().unwrap().downloads.borrow(),
            &["private-token-for-file"]
        );
    }
}

#[test]
fn never_fetch_unpaired_files_or_submit_a_caption_for_a_failed_file() {
    for (actor, chat, after) in [(8, -17, 0), (7, -18, 0), (7, -17, 10), (7, -17, 0)] {
        let (_temp, mut w) = fixture();
        w.store.links[0].input_after = after;
        let api = w.api.as_ref().unwrap();
        api.incoming
            .replace(vec![file_message(actor, chat, "read the file")]);
        api.download_failed.set(true);
        w.tick().unwrap();
        w.tick().unwrap();
        let api = w.api.as_ref().unwrap();
        assert!(w.host.deliveries.borrow().is_empty());
        let accepted = actor == 7 && chat == -17 && after == 0;
        assert_eq!(api.downloads.borrow().len(), usize::from(accepted));
        assert_eq!(api.sent.borrow().len(), usize::from(accepted));
        if accepted {
            assert_eq!(api.sent.borrow()[0].1, "File unavailable");
        }
        assert!(w.store.links[0].inbox.is_empty());
    }
}

fn file_page(caption: &str) -> serde_json::Value {
    json!({"agent":"codex","cursor":1,"events":[
        {"run_id":"run","type":"UserPromptSubmit","seq":1,"codex_terminal_request_id":"attachment-input",
            "message_text":"Read the attached file at \"/private/example\""}],
        "attachment_messages":[{"source":"hgs_delivery","run_id":"run","conversation_id":"conversation",
            "message_id":"attachment-input","detail":format!("[File #1] [File #2] {caption}"),
            "attachments":[{"request_id":"attachment-input","index":0,"reference":"[File #1]"},
                {"request_id":"attachment-input","index":1,"reference":"[File #2]"}]}]})
}

#[test]
fn picture_batches_use_one_caption_and_resume_after_confirmed_albums() {
    for count in [2, 10, 11, 21] {
        let (_temp, mut w) = fixture();
        let caption = if count == 2 {
            "short".into()
        } else {
            "🚀".repeat(900)
        };
        let mut page = file_page(&caption);
        page["attachment_messages"][0]["attachments"] = json!((0..count)
            .map(|i| json!({
                "request_id":"attachment-input","index":i,"reference":format!("[File #{}]",i+1)
            }))
            .collect::<Vec<_>>());
        w.host.photos.set(true);
        w.host.page.replace(Some(page));
        w.tick().unwrap();
        assert_eq!(
            w.api.as_ref().unwrap().uploads.borrow().len(),
            count.min(10)
        );
        w.store = load(&w.file);
        w.store.recover();
        for _ in 0..5 {
            w.tick().unwrap();
        }
        let api = w.api.as_ref().unwrap();
        assert_eq!(
            *api.uploads.borrow(),
            (0..count)
                .map(|i| format!("item-{i}.png"))
                .collect::<Vec<_>>()
        );
        let sent = api.sent.borrow();
        assert_eq!(sent.len(), count.div_ceil(10) + usize::from(count > 2));
        assert_eq!(
            sent.iter().map(|(_, t)| t.as_str()).collect::<String>(),
            format!("👤 You via Zerus\n{caption}")
        );
        assert!(w.store.links[0].progress.is_none());
    }
}

#[test]
fn refused_album_rechecks_each_reply_image_and_a_lost_receipt_freezes_the_whole_batch() {
    for unknown in [false, true] {
        let (_temp, mut w) = fixture();
        w.host
            .page
            .replace(Some(reply_page("Photos\n![A](a.png)\n![B](b.png)")));
        let api = w.api.as_ref().unwrap();
        api.rate_limit.set(!unknown);
        api.lost_ack.set(unknown);
        w.tick().unwrap();
        w.store = load(&w.file);
        w.store.recover();
        let link = &mut w.store.links[0];
        assert_eq!(link.uncertain, unknown);
        if !unknown {
            let progress = link.progress.as_mut().unwrap();
            assert_eq!(progress.file_index, 0);
            assert!(progress.retry_at > 0);
            progress.retry_at = 0;
        }
        w.api.as_ref().unwrap().rate_limit.set(false);
        w.host.reply_version.set(42);
        for _ in 0..4 {
            w.tick().unwrap();
        }
        let api = w.api.as_ref().unwrap();
        assert_eq!(&*api.uploads.borrow(), &["a.png", "b.png"]);
        assert_eq!(api.sent.borrow().len(), if unknown { 1 } else { 3 });
    }
}

#[test]
fn file_progress_survives_restart_and_long_caption_is_lossless() {
    let long_markdown = format!("{}[report](https://example.test/report)", "a".repeat(1000));
    for caption in ["", "read this", &"🚀".repeat(900), &long_markdown] {
        let (_temp, mut w) = fixture();
        w.host.page.replace(Some(file_page(caption)));
        w.tick().unwrap();
        w.store = load(&w.file);
        w.store.recover();
        assert_eq!(w.store.links[0].progress.as_ref().unwrap().file_index, 1);
        for _ in 0..4 {
            w.tick().unwrap();
        }
        let api = w.api.as_ref().unwrap();
        let sent = api.sent.borrow();
        assert_eq!(&*api.uploads.borrow(), &["item-0.txt", "item-1.txt"]);
        assert!(sent[0].1.encode_utf16().count() <= 1024);
        assert!(sent[1].1.is_empty());
        if caption == long_markdown {
            assert_eq!(sent[2].1, "[report](https://example.test/report)");
        }
        let text = sent
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<String>();
        assert_eq!(
            text,
            if caption.is_empty() {
                "👤 You via Zerus".to_owned()
            } else {
                format!("👤 You via Zerus\n{caption}")
            }
        );
        assert!(load(&w.file).links[0].progress.is_none());
    }
}

#[test]
fn file_upload_respects_echo_suppression_and_uncertain_delivery() {
    for echo in [false, true] {
        let (_temp, mut w) = fixture();
        w.host.page.replace(Some(file_page("caption")));
        if echo {
            w.store.links[0]
                .cursor
                .remember("attachment-input".to_owned());
        }
        w.api.as_ref().unwrap().lost_ack.set(true);
        w.tick().unwrap();
        w.store = load(&w.file);
        w.store.recover();
        w.tick().unwrap();
        assert_eq!(w.store.links[0].uncertain, !echo);
        assert_eq!(
            w.api.as_ref().unwrap().uploads.borrow().len(),
            usize::from(!echo)
        );
    }
}

#[test]
fn list_badges_exposes_only_bound_session_identity_and_chat_label() {
    let (temp, fixture) = fixture();
    let host = Host {
        pump: crate::pump::Pump::default(),
        actions: crate::actions::Actions::new(temp.path().join("marks")),
    };
    let mut worker = Worker::<Telegram>::new(fixture.file, host, Default::default()).unwrap();
    worker.store = fixture.store;
    worker.pending = Some(Pending::new(Pairing::Group {
        id: worker.store.links[0].id.clone(),
        candidate: Some(Chat {
            topic: None,
            scope: Scope::Session,
            id: Address::Group(-20),
            title: "Not confirmed".into(),
            message: 100,
            large: false,
        }),
    }));
    let list = worker.handle(Command::Bindings, None).unwrap();
    assert!(list.bot.is_none() && list.pending.is_none() && list.account.is_none());
    assert_eq!(
        serde_json::to_value(list.bindings).unwrap(),
        json!([{
            "computer":"", "machine":"computer", "session":"durable", "conversation":"conversation",
            "chat":"Example","scope":"session"
        }])
    );
    assert!(worker.pending.is_some());
    assert!(worker
        .handle(Command::Status, None)
        .unwrap()
        .bindings
        .is_empty());
    assert!(!worker.file.exists());
}

fn reply_page(text: &str) -> serde_json::Value {
    json!({"agent":"codex","cursor":1,"events":[
        {"run_id":"run","type":"Stop","seq":1,"message_text":text}]})
}

#[test]
fn a_split_reply_uses_the_same_exact_visible_journal_address_on_every_part() {
    let (_temp, mut w) = fixture();
    let id = &mut w.store.links[0].id;
    id.machine = "22222222-2222-4333-8444-555555555555".into();
    id.selection.session = "11111111-2222-4333-8444-555555555555".into();
    let expected = id.link(Some(("run", 42))).unwrap().url();
    w.api.as_ref().unwrap().split.set(true);
    w.host
        .page
        .replace(Some(json!({"agent":"codex","cursor":57,"events":[
        {"run_id":"run","type":"Stop","seq":42,"message_text":"12345678"}]})));
    w.tick().unwrap();
    w.tick().unwrap();
    let api = w.api.as_ref().unwrap();
    assert_eq!(
        *api.visits.borrow(),
        vec![Some(expected.clone()), Some(expected)]
    );
}

#[test]
fn agent_files_resume_in_order_without_replaying_or_persisting_paths() {
    let (_temp, mut w) = fixture();
    let caption = "📸".repeat(900);
    w.host.page.replace(Some(reply_page(&format!(
        "{caption}\n\n![photo](/tmp/private-screen.png)\n[image](/tmp/private-screen.png)\n[Archive](artifacts/export.zip \"attachment\")"
    ))));
    w.tick().unwrap();
    let journal = std::fs::read_to_string(&w.file).unwrap();
    assert!(!journal.contains("private-screen") && !journal.contains("export.zip"));
    w.store = load(&w.file);
    w.store.recover();
    for _ in 0..4 {
        w.tick().unwrap();
    }
    let api = w.api.as_ref().unwrap();
    assert_eq!(
        &*api.uploads.borrow(),
        &["private-screen.png", "export.zip"]
    );
    let sent = api.sent.borrow();
    assert!(sent[1].1.is_empty());
    assert_eq!(
        sent.iter()
            .map(|(_, text)| text.as_str())
            .collect::<String>(),
        caption
    );
    assert!(w.store.links[0].progress.is_none());
}

#[test]
fn reply_files_do_not_leak_from_input_tools_or_partial_rows() {
    let (_temp, mut w) = fixture();
    let image = "[screenshot](private.png)";
    w.host.page.replace(Some(json!({"agent":"codex","cursor":6,"events":[
        {"run_id":"run","type":"UserPromptSubmit","seq":1,"message_text":image},
        {"run_id":"run","type":"PostToolUse","seq":2,"detail":image},
        {"run_id":"run","type":"Stop","seq":3,"agent_id":"child","detail":image},
        {"run_id":"run","type":"Stop","seq":4,"message_phase":"commentary","detail":image},
        {"run_id":"run","type":"Stop","seq":5,"message_text":image,"message_text_truncated":true},
        {"run_id":"run","type":"Stop","seq":6,"message_text":"ordinary answer"}
    ]})));
    for _ in 0..5 {
        w.tick().unwrap();
    }
    assert!(w.host.reply_reads.borrow().is_empty());
    let api = w.api.as_ref().unwrap();
    assert!(api.uploads.borrow().is_empty());
    assert_eq!(api.sent.borrow().last().unwrap().1, "ordinary answer");
}

#[test]
fn missing_reply_picture_does_not_eat_the_caption_or_block_the_next_picture() {
    let (_temp, mut w) = fixture();
    w.host
        .page
        .replace(Some(reply_page("Caption\n![](missing.png)\n![](good.png)")));
    for _ in 0..4 {
        w.tick().unwrap();
    }
    let api = w.api.as_ref().unwrap();
    assert_eq!(&*api.uploads.borrow(), &["good.png"]);
    assert_eq!(api.sent.borrow().len(), 2);
    assert_eq!(api.sent.borrow()[1].1, "Caption");
    assert_eq!(w.store.links[0].cursor.seq, 1);
}

#[test]
fn changed_reply_file_is_not_substituted_on_retry_and_unknown_is_not_replayed() {
    for unknown in [false, true] {
        let (_temp, mut w) = fixture();
        w.host.page.replace(Some(reply_page("![](reply.png)")));
        let api = w.api.as_ref().unwrap();
        api.rate_limit.set(!unknown);
        api.lost_ack.set(unknown);
        w.tick().unwrap();
        w.store = load(&w.file);
        w.store.recover();
        if let Some(p) = &mut w.store.links[0].progress {
            p.retry_at = 0;
        }
        w.host.reply_version.set(1);
        let api = w.api.as_ref().unwrap();
        api.rate_limit.set(false);
        api.lost_ack.set(false);
        w.tick().unwrap();
        w.tick().unwrap();
        assert_eq!(&*w.api.as_ref().unwrap().uploads.borrow(), &["reply.png"]);
        assert_eq!(w.store.links[0].uncertain, unknown);
    }
}

fn forum(group: i64, project: Option<&str>) -> Forum {
    Forum {
        access: Default::default(),
        automatic_since: None,
        overrides: Default::default(),
        group,
        project: project.map(str::to_owned),
        title: "Forum".into(),
        key: group.to_string(),
    }
}

#[test]
fn old_direct_groups_remain_exclusive_and_new_forum_defaults_are_opt_in() {
    let (_temp, mut w) = fixture();
    let mut legacy = serde_json::to_value(&w.store).unwrap();
    for field in ["forums", "inactive_topics", "automatic_since"] {
        legacy.as_object_mut().unwrap().remove(field);
    }
    legacy["links"][0]["chat"]
        .as_object_mut()
        .unwrap()
        .remove("scope");
    assert_eq!(legacy["links"][0]["chat"]["id"], -17);
    w.store = serde_json::from_value(legacy).unwrap();
    assert!(w.store.valid_topics());
    assert_eq!(w.store.links[0].chat.scope, Scope::Session);
    assert!(w.store.automatic_since.is_none());
    assert_eq!(
        w.configure_forum(None, w.store.links[0].chat.clone()),
        Err(LINKED)
    );
    w.store.forums = vec![forum(-20, None), forum(-21, Some("p"))];
    assert_eq!(w.store.forum("p").unwrap().group, -21);
    assert_eq!(w.store.forum("other").unwrap().group, -20);
    assert_eq!(
        w.attach_topic(
            w.store.links[0].id.clone(),
            &forum(-21, Some("p")),
            TopicTitle::new(None, "Design"),
            Some(&fresh_launch()),
            None
        ),
        Err(topics::TopicError::Stop(LINKED))
    );
    assert!(w.api.as_ref().unwrap().topics.borrow().is_empty());
    assert_eq!(
        topics::topic_name(Some("Design"), "Review"),
        "Design: Review"
    );
    assert_eq!(topics::topic_name(None, "  Обзор\n  🎉  "), "Обзор 🎉");
    let title = topics::topic_name(Some(&"ю".repeat(160)), &"😀".repeat(160));
    assert_eq!(title.chars().count(), 128);
    assert!(title.contains(": 😀"));
    let long = TopicTitle::new(Some(&"ю".repeat(160)), &"😀".repeat(160));
    assert!(long.renamed(&"😀".repeat(161)).is_none());
    assert_eq!(
        long.renamed("Done").unwrap(),
        topics::topic_name(Some(&"ю".repeat(160)), "Done")
    );
}

#[test]
fn two_sessions_in_one_forum_isolate_input_and_reuse_a_disabled_topic_without_replay() {
    let (_temp, mut w) = fixture();
    let id = w.store.links.remove(0).id;
    let group = forum(-21, Some("design"));
    let mut sibling = id.clone();
    sibling.selection.session = "sibling".into();
    sibling.launch = Some("launch".into());
    w.attach_topic(
        id.clone(),
        &group,
        TopicTitle::new(None, "Review"),
        None,
        Some(true),
    )
    .unwrap();
    w.attach_topic(
        sibling,
        &group,
        TopicTitle::new(None, "Spec"),
        Some(&fresh_launch()),
        None,
    )
    .unwrap();
    let first = Address::Topic {
        group: -21,
        thread: 42,
    };
    let second = Address::Topic {
        group: -21,
        thread: 43,
    };
    w.store = load(&w.file);
    assert!(w.store.valid_topics());
    w.store.recover();
    assert!(w.store.links[0].cursor.updates_enabled());
    assert!(!w.store.links[1].cursor.updates_enabled());
    assert_eq!(w.store.accepts(first, 7), Some(0));
    assert_eq!(w.store.accepts(second, 7), Some(1));
    assert_eq!(w.store.accepts(first, 8), None);
    assert_eq!(w.store.accepts(Address::Group(-21), 7), None);
    assert_eq!(
        w.store.accepts(
            Address::Topic {
                group: -21,
                thread: 44
            },
            7
        ),
        None
    );
    assert_eq!(w.store.links[0].cursor.seq, 2);
    assert_eq!(w.store.links[1].cursor.seq, 0);
    let sealed = w
        .api
        .as_ref()
        .unwrap()
        .inbox_key(&w.store.links[0])
        .unwrap()
        .seal_message("private".into(), None)
        .unwrap();
    let mut crossed = w.store.links[0].clone();
    crossed.chat.id = second;
    assert!(w
        .api
        .as_ref()
        .unwrap()
        .inbox_key(&crossed)
        .unwrap()
        .open(&sealed)
        .is_err());
    let link = w.store.links.remove(0);
    w.store.remember_topic(link);
    w.persist().unwrap();
    assert_eq!(w.store.accepts(first, 7), None);
    assert_eq!(w.store.accepts(second, 7), Some(0));
    let pending = |chat, message| Incoming {
        id: 10,
        event: Some(Event::Message {
            russian: false,
            album: None,
            photo: false,
            date: chrono::Utc::now().timestamp() + 1,
            forward: None,
            chat,
            actor: 7,
            message,
            text: "ignored".into(),
            file: None,
        }),
    };
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![pending(first, 54), pending(second, 93)]);
    w.attach_topic(id, &group, TopicTitle::new(None, "Review"), None, None)
        .unwrap();
    assert_eq!(w.store.links[1].input_after, 54);
    assert_eq!(w.store.links[1].chat.id, first);
    assert!(w.store.inactive_topics.is_empty());
    assert_eq!(w.api.as_ref().unwrap().topics.borrow().len(), 2);
    let duplicate = w.store.links[1].clone();
    w.store.links.push(duplicate);
    w.store.recover();
    assert!(!w.store.links[0].paused);
    assert!(w.store.links[1].paused && w.store.links[2].paused);
}

#[test]
fn session_renames_edit_only_the_verified_thread_without_activity_or_replay() {
    for (project, prefix, expected) in [
        (None, Some("Design: A"), "Design: A: Finish 🎉"),
        (Some("p"), None, "Finish 🎉"),
    ] {
        let (_temp, mut w) = fixture();
        w.host.title.replace("Review".into());
        w.tick().unwrap();
        let id = w.store.links.remove(0).id;
        w.attach_topic(
            id,
            &forum(-21, project),
            TopicTitle::new(prefix, "Review"),
            None,
            None,
        )
        .unwrap();
        w.tick().unwrap();
        let cursor = w.store.links[0].cursor.clone();
        w.host.title.replace("  Finish  🎉  ".into());
        w.host.changed.set(true);
        w.tick().unwrap();
        w.host.changed.set(false);
        w.store.links[0].paused = true;
        w.tick().unwrap();
        assert!(w.api.as_ref().unwrap().edits.borrow().is_empty());
        w.store.links[0].paused = false;
        w.tick().unwrap();
        assert_eq!(w.store.links[0].cursor, cursor);
        assert_eq!(w.store.links[0].chat.title, "Forum");
        assert_eq!(w.store.links[0].input_after, 42);
        w.store = load(&w.file);
        w.store.recover();
        w.host.title.replace("Finish 🎉".into());
        w.tick().unwrap();
        let api = w.api.as_ref().unwrap();
        assert_eq!(*api.edits.borrow(), vec![(-21, 42, expected.to_owned())]);
        assert_eq!(api.topics.borrow().len(), 1);
        assert!(api.sent.borrow().is_empty());
    }
}

#[test]
fn old_topics_learn_a_baseline_and_disconnected_topics_wait_for_reactivation() {
    let (_temp, mut w) = fixture();
    let id = w.store.links.remove(0).id;
    let group = forum(-23, None);
    w.attach_topic(
        id.clone(),
        &group,
        TopicTitle::new(Some("Design"), "Review"),
        None,
        None,
    )
    .unwrap();
    w.store.links[0].chat.topic = None;
    w.persist().unwrap();
    w.store = load(&w.file);
    w.host.title.replace("Existing".into());
    w.tick().unwrap();
    w.store = load(&w.file);
    w.tick().unwrap();
    assert!(w.api.as_ref().unwrap().edits.borrow().is_empty());
    w.host.title.replace("Updated".into());
    w.tick().unwrap();
    let removed = w.store.links.remove(0);
    w.store.remember_topic(removed);
    w.host.title.replace("Offline".into());
    w.tick().unwrap();
    assert_eq!(
        *w.api.as_ref().unwrap().edits.borrow(),
        vec![(-23, 42, "Design: Updated".into())]
    );
    w.attach_topic(
        id,
        &group,
        TopicTitle::new(Some("Design"), "Offline"),
        None,
        None,
    )
    .unwrap();
    w.tick().unwrap();
    let api = w.api.as_ref().unwrap();
    assert_eq!(api.topics.borrow().len(), 1);
    assert_eq!(api.edits.borrow()[1], (-23, 42, "Design: Offline".into()));
}

#[test]
fn uncertain_topic_edits_survive_restart_and_do_not_block_replies_or_repeat() {
    let (_temp, mut w) = fixture();
    let id = w.store.links.remove(0).id;
    w.attach_topic(
        id,
        &forum(-21, Some("p")),
        TopicTitle::new(None, "Review"),
        None,
        None,
    )
    .unwrap();
    w.host.title.replace("Update".into());
    w.api.as_ref().unwrap().lost_ack.set(true);
    w.tick().unwrap();
    w.store = load(&w.file);
    w.store.recover();
    assert!(w.store.links[0]
        .chat
        .topic
        .as_ref()
        .unwrap()
        .problem()
        .is_some());
    w.api.as_ref().unwrap().lost_ack.set(false);
    w.host.reply.set(true);
    w.tick().unwrap();
    assert_eq!(w.api.as_ref().unwrap().edits.borrow().len(), 1);
    assert_eq!(
        *w.api.as_ref().unwrap().sent.borrow(),
        vec![(-21, "new answer".into())]
    );
    w.host.title.replace("Latest".into());
    w.tick().unwrap();
    assert_eq!(w.api.as_ref().unwrap().edits.borrow().len(), 2);
    assert!(load(&w.file).links[0]
        .chat
        .topic
        .as_ref()
        .unwrap()
        .problem()
        .is_none());
}

#[test]
fn provider_backoff_defers_edits_and_uses_only_the_latest_name() {
    let (_temp, mut w) = fixture();
    let id = w.store.links.remove(0).id;
    w.attach_topic(
        id,
        &forum(-21, Some("p")),
        TopicTitle::new(None, "Review"),
        None,
        None,
    )
    .unwrap();
    w.host.title.replace("Update".into());
    w.api.as_ref().unwrap().rate_limit.set(true);
    w.tick().unwrap();
    w.store = load(&w.file);
    w.api.as_ref().unwrap().rate_limit.set(false);
    w.host.title.replace("Latest".into());
    w.tick().unwrap();
    assert_eq!(w.api.as_ref().unwrap().edits.borrow().len(), 1);
    assert!(w.sync_topic_title(0, "Latest", i64::MAX).unwrap());
    assert_eq!(
        w.api.as_ref().unwrap().edits.borrow()[1],
        (-21, 42, "Latest".into())
    );
}

#[test]
fn legacy_automatic_export_migrates_to_existing_destinations_only() {
    let (_temp, mut w) = fixture();
    let mut legacy = serde_json::to_value(&w.store).unwrap();
    legacy["automatic_since"] = json!(99);
    legacy["forums"] = json!([
        {"key":"g", "group":-20, "title":"Shared", "project":null},
        {"key":"p", "group":-21, "title":"Project", "project":"p"}
    ]);
    w.store = serde_json::from_value(legacy).unwrap();
    assert!(w.store.valid_topics());
    w.store.recover();
    assert!(w.store.forums.iter().all(|f| f.automatic_since == Some(99)));
    w.store.forums[1].automatic_since = None;
    w.persist().unwrap();
    w.store = load(&w.file);
    w.store.recover();
    assert!(w.store.automatic_since.is_none());
    assert_eq!(w.store.forum("p").unwrap().automatic_since, None);
    assert_eq!(w.store.forum("q").unwrap().automatic_since, Some(99));
    let mut group = w.store.links[0].chat.clone();
    group.id = Address::Group(-22);
    w.configure_forum(Some("q".into()), group.clone()).unwrap();
    assert_eq!(w.store.forum("q").unwrap().automatic_since, None);
    w.configure_forum(None, group).unwrap();
    assert_eq!(w.store.forum("other").unwrap().automatic_since, Some(99));
}

#[test]
fn opening_a_forum_rejects_stale_keys_and_session_scoped_requests() {
    let (temp, fixture) = fixture();
    let host = Host {
        pump: crate::pump::Pump::default(),
        actions: crate::actions::Actions::new(temp.path().join("marks")),
    };
    let mut w = Worker::<Telegram>::new(fixture.file, host, Default::default()).unwrap();
    w.store = fixture.store;
    let mut dest = forum(-1_001_234_567_890, Some("p"));
    dest.key = "current".into();
    w.store.forums.push(dest);
    let command = |key: &str| Command::OpenForum {
        key: key.to_owned(),
    };
    let selected = w.store.links[0].id.selection.clone();
    assert!(matches!(
        w.handle(command("current"), Some(selected)),
        Err(STALE)
    ));
    for key in ["unlinked", "-1001234567890", "https://example.invalid/"] {
        assert!(matches!(w.handle(command(key), None), Err(STALE)));
    }
    assert!(serde_json::from_value::<Command>(
        json!({"op":"open_forum","key":"current","group": -42})
    )
    .is_err());
}

#[test]
fn automatic_export_isolated_by_project_and_confirmed_group() {
    use zerus_client_core::swarm;
    let (temp, fixture) = fixture();
    let pump = crate::pump::Pump::default();
    let org = json!({"default_project":"ungrouped","projects":[
        {"id":"ungrouped","name":"Inbox","sessions":[]},
        {"id":"p","name":"Project","sessions":[]},
        {"id":"q","name":"Shared A","sessions":[]},
        {"id":"r","name":"Shared B","sessions":[]}
    ]});
    pump.present(&org, Arc::new(swarm::members(&org)), 1, Default::default());
    let host = Host {
        pump,
        actions: crate::actions::Actions::new(temp.path().join("marks")),
    };
    let mut w = Worker::<Telegram>::new(fixture.file, host, Default::default()).unwrap();
    w.store = fixture.store;
    w.store.forums = vec![forum(-20, None), forum(-21, Some("p"))];
    let command = |key: &str, project: Option<&str>, enabled| Command::Automatic {
        key: key.into(),
        project: project.map(str::to_owned),
        enabled,
    };
    let launch = |id: &str| topics::Launch {
        private_account: None,
        changed: Arc::new(|| {}),
        computer: String::new(),
        launch: id.into(),
        project: id.into(),
        created: chrono::Utc::now().timestamp() + 10,
        retry: None,
        expires: Instant::now() + Duration::from_secs(30),
    };
    let s = w.store.links[0].id.selection.clone();
    assert!(matches!(
        w.handle(command("-21", Some("p"), true), Some(s)),
        Err(STALE)
    ));
    assert!(matches!(
        w.handle(command("-20", Some("p"), true), None),
        Err(STALE)
    ));
    assert!(matches!(
        w.handle(command("-21", None, true), None),
        Err(STALE)
    ));
    assert!(matches!(
        w.handle(command("-20", Some("missing"), true), None),
        Err(STALE)
    ));
    assert!(matches!(
        w.handle(command("fixture", None, true), None),
        Err(STALE)
    ));
    w.handle(command("-21", Some("p"), true), None).unwrap();
    w.enqueue(launch("p"));
    w.enqueue(launch("q"));
    assert_eq!(w.launches.len(), 1);
    assert_eq!(w.launches[0].project, "p");
    w.handle(command("-20", None, true), None).unwrap();
    w.enqueue(launch("q"));
    w.enqueue(launch("r"));
    assert_eq!(w.launches.len(), 3);
    w.handle(command("-20", Some("q"), false), None).unwrap();
    assert_eq!(w.launches.len(), 2);
    w.handle(command("-21", Some("p"), false), None).unwrap();
    assert_eq!(w.launches.len(), 1);
    assert_eq!(w.launches[0].project, "r");
    w.store = load(&w.file);
    assert!(w.store.valid_topics());
    let snapshot = serde_json::to_value(w.handle(Command::Bindings, None).unwrap()).unwrap();
    assert_eq!(snapshot["forums"][0]["overrides"]["q"], false);
    assert_eq!(snapshot["forums"][1]["automatic"], false);
    assert_eq!(snapshot["bindings"].as_array().unwrap().len(), 1);
    w.enqueue(launch("q"));
    w.enqueue(launch("p"));
    assert_eq!(w.launches.len(), 1);
    w.handle(command("-20", None, false), None).unwrap();
    assert!(w.launches.is_empty());
    w.handle(command("-20", Some("q"), true), None).unwrap();
    w.enqueue(topics::Launch {
        created: 1,
        ..launch("q")
    });
    assert!(w.launches.is_empty());
    w.enqueue(launch("q"));
    assert_eq!(w.launches.len(), 1);
    w.handle(Command::RemoveForum { key: "-21".into() }, None)
        .unwrap();
    assert_eq!(w.launches.len(), 1);
    w.handle(
        Command::InheritAutomatic {
            key: "-20".into(),
            project: "q".into(),
        },
        None,
    )
    .unwrap();
    assert!(w.launches.is_empty());
    assert!(load(&w.file).forums[0].overrides.is_empty());
}

#[test]
fn only_new_launches_with_the_exact_catalog_project_are_eligible_and_unlink_never_leaves_a_forum() {
    use zerus_client_core::{swarm, Change, ComputerId, ComputerStatus, MachineMeta, ViewRow};
    let (temp, mut fixture) = fixture();
    let original = fixture.store.links.remove(0);
    let s = original.id.selection.clone();
    let pump = crate::pump::Pump::default();
    let host = Host {
        pump: pump.clone(),
        actions: crate::actions::Actions::new(temp.path().join("marks")),
    };
    let mut worker = Worker::<Telegram>::new(fixture.file, host, Default::default()).unwrap();
    worker.store = fixture.store;
    worker.store.forums = vec![forum(-20, None), forum(-21, Some("p"))];
    let launch = topics::Launch {
        private_account: None,
        changed: Arc::new(|| {}),
        computer: String::new(),
        launch: "launch".into(),
        project: "p".into(),
        created: 100,
        retry: None,
        expires: Instant::now() + Duration::from_secs(30),
    };
    worker.enqueue(launch.clone());
    assert!(worker.launches.is_empty());
    worker.store.forums[1].automatic_since = Some(101);
    worker.enqueue(launch.clone());
    assert!(worker.launches.is_empty());
    worker.store.forums[1].automatic_since = Some(99);
    worker.enqueue(launch.clone());
    worker.enqueue(launch.clone());
    worker.advance_launch();
    assert_eq!(worker.launches.len(), 1);
    pump.push(Change::Machine {
        computer: ComputerId::local(),
        machine: MachineMeta {
            ok: Some(true),
            machine_id: Some("computer".into()),
            ..Default::default()
        },
    });
    pump.push(Change::Computer {
        computer: ComputerId::local(),
        status: ComputerStatus::Live,
    });
    pump.push(Change::Upsert {
        computer: ComputerId::local(),
        key: "run:run".into(),
        row: ViewRow {
            name: "codex/repo/review".into(),
            title: "Review".into(),
            machine: "workstation".into(),
            agent: "codex".into(),
            run_id: Some(s.run.clone()),
            session_id: Some(s.session.clone()),
            conversation_id: Some(s.conversation.clone()),
            launch_id: Some("launch".into()),
            ..Default::default()
        },
    });
    let present = |revision, assigned| {
        let org = json!({"default_project":"ungrouped","projects":[{"id":"ungrouped","name":"Inbox","sessions":[]},
            {"id":"p","name":"Design","sessions":assigned}]});
        pump.present(
            &org,
            Arc::new(swarm::members(&org)),
            revision,
            Default::default(),
        );
    };
    present(1, json!([]));
    assert!(worker.launched_session(&launch).is_none());
    present(2, json!(["workstation\ncodex/repo/review"]));
    let active = worker.launched_session(&launch).unwrap();
    let now = Instant::now();
    let mut delayed = launch.clone();
    assert!(!delayed.defer(active.clone(), Duration::from_secs(31), now));
    assert!(delayed.defer(active.clone(), Duration::from_secs(12), now));
    worker.launches.clear();
    worker.enqueue(delayed.clone());
    worker.advance_launch();
    assert_eq!(worker.launches.len(), 1);
    let mut changed = active.clone();
    changed.selection.run = "superseded".into();
    let mut stale = launch.clone();
    assert!(stale.defer(changed, Duration::ZERO, now));
    assert_eq!(
        worker.export(&s, "-21", Some(&stale), None),
        Err(topics::TopicError::Stop(STALE))
    );
    worker.launches[0].expires = now;
    worker.advance_launch();
    assert!(worker.launches.is_empty());
    let reason = "Session setup timed out. Add the session to export manually.";
    assert_eq!(worker.view(None).problem, Some(reason));
    let view = worker.view(Some(&s));
    assert_eq!(view.export_notice, Some(reason));
    assert_eq!(view.problem, None);
    assert!(view.suggested.is_some());
    let mut other = s.clone();
    other.session = "elsewhere".into();
    assert_eq!(worker.view(Some(&other)).export_notice, None);
    worker.enqueue(delayed);
    worker.set_automatic("-21", Some("p"), Some(false)).unwrap();
    assert!(worker.launches.is_empty());
    assert!(
        worker
            .launched_session(&launch)
            .map(|id| id.selection)
            .as_ref()
            == Some(&s)
    );
    assert_eq!(worker.suggestion(&s, None).unwrap().1.name, "Review");
    assert_eq!(
        worker.export(&s, "-20", None, None),
        Err(topics::TopicError::Stop(STALE))
    );
    worker
        .handle(Command::RemoveForum { key: "-21".into() }, None)
        .unwrap();
    assert_eq!(
        worker.suggestion(&s, None).unwrap().1.name,
        "Design: Review"
    );
    assert_eq!(
        worker.export(
            &s,
            "-20",
            Some(&topics::Launch {
                project: "ungrouped".into(),
                ..launch.clone()
            }),
            None
        ),
        Err(topics::TopicError::Stop(STALE))
    );
    // A rename can arrive through the catalog while Activity is closed.
    // The durable session and conversation still identify the export.
    assert_eq!(
        worker.host.project(&original.id).map(|p| p.1).as_deref(),
        Some("Design")
    );
    let mut renamed = worker.host.current(&original.id).unwrap();
    renamed.name = "codex/repo/final".into();
    renamed.title = "Final".into();
    pump.push(Change::Upsert {
        computer: ComputerId::local(),
        key: "run:run".into(),
        row: renamed,
    });
    assert_eq!(worker.host.stamp(&original.id).unwrap().title, "Final");
    let mut link = original;
    link.chat = Chat {
        topic: None,
        scope: Scope::Project,
        id: Address::Topic {
            group: -21,
            thread: 42,
        },
        title: "Forum".into(),
        message: 42,
        large: true,
    };
    worker.store.links.push(link);
    // No API is installed. Any attempted leave would fail the command.
    let result = worker
        .handle(
            Command::Unlink {
                key: "binding".into(),
            },
            Some(s),
        )
        .unwrap();
    assert!(result.binding.is_none());
    assert_eq!(load(&worker.file).inactive_topics.len(), 1);
    worker
        .handle(Command::RemoveForum { key: "-20".into() }, None)
        .unwrap();
    assert_eq!(load(&worker.file).automatic_since, None);
}

#[test]
fn forum_picker_requires_owner_nonce_and_topics() {
    let (_temp, mut w) = fixture();
    let mut group = w.store.links.remove(0).chat;
    group.large = true;
    let pending = Pending::new(Pairing::Forum {
        project: None,
        candidate: None,
    });
    let token = pending.nonce.clone();
    w.pending = Some(pending);
    for (id, actor, nonce, forum) in [
        (1, 8, token.clone(), true),
        (2, 7, "old".into(), true),
        (3, 7, token.clone(), false),
        (4, 7, token, true),
    ] {
        w.api.as_ref().unwrap().incoming.replace(vec![Incoming {
            id,
            event: Some(Event::PairChat(nonce, actor, group.clone(), forum)),
        }]);
        w.tick().unwrap();
        let pending = w.pending.as_ref().unwrap();
        assert_eq!(pending.problem.is_some(), id == 3);
        assert_eq!(
            matches!(
                pending.pairing,
                Pairing::Forum {
                    candidate: Some(_),
                    ..
                }
            ),
            id == 4
        );
        assert!(w.store.forums.is_empty());
    }
}

fn commentary(id: &str, at: i64, body: &str) -> serde_json::Value {
    json!({"type":"AgentMessage","source":"codex_transcript","message_phase":"commentary",
        "message_id":id,"detail":body,"at":at})
}

#[test]
fn progress_starts_at_opt_in_and_preserves_pending_replies_across_restart() {
    let (_temp, mut w) = fixture();
    let old = commentary("old", 2, "Already there");
    let mut page = json!({"agent":"codex","cursor":1,
        "events":[{"run_id":"run","type":"Stop","seq":1,"at":3,"detail":"Pending answer"}],
        "provider_messages":[old]});
    w.host.page.replace(Some(page.clone()));
    assert!(!w.store.links[0].cursor.updates_enabled());
    assert_eq!(w.set_updates(0, "replaced", Some(true)), Err(STALE));
    w.set_updates(0, "binding", Some(true)).unwrap();
    w.store = load(&w.file);
    assert!(w.store.links[0].cursor.updates_enabled());
    let first = commentary("p1", 4, "Checking ![Preview](shots/screen.png)");
    page["provider_messages"] = json!([old, first, first, commentary("p2", 4, "Testing")]);
    page["events"]
        .as_array_mut()
        .unwrap()
        .push(json!({"run_id":"run","type":"Stop","seq":2,"at":6,"detail":"Done"}));
    page["cursor"] = json!(2);
    w.host.page.replace(Some(page));
    for _ in 0..6 {
        w.tick().unwrap();
        w.store = load(&w.file);
    }
    let api = w.api.as_ref().unwrap();
    let sent = api.sent.borrow();
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert_eq!(sent[0].1, "Pending answer");
    assert!(sent[1].1.starts_with("💭 "));
    assert!(sent[1]
        .1
        .ends_with("\nChecking ![Preview](shots/screen.png)"));
    assert!(sent[2].1.ends_with("\nTesting"));
    assert_eq!(sent[3].1, "Done");
    assert!(api.uploads.borrow().is_empty());
    assert!(w.host.reply_reads.borrow().is_empty());
}

#[test]
fn switching_off_progress_cancels_only_its_retry_and_does_not_replay() {
    let (_temp, mut w) = fixture();
    w.set_updates(0, "binding", Some(true)).unwrap();
    w.host.page.replace(Some(json!({"agent":"codex","cursor":1,
        "events":[{"run_id":"run","type":"Stop","seq":1,"at":5,"detail":"Done"}],
        "provider_messages":[commentary("p1", 4, "Working")]})));
    w.api.as_ref().unwrap().rate_limit.set(true);
    w.tick().unwrap();
    assert!(load(&w.file).links[0].progress.as_ref().unwrap().update);
    w.set_updates(0, "binding", Some(false)).unwrap();
    assert!(load(&w.file).links[0].progress.is_none());
    w.api.as_ref().unwrap().rate_limit.set(false);
    w.tick().unwrap();
    w.set_updates(0, "binding", Some(true)).unwrap();
    w.tick().unwrap();
    assert_eq!(
        &*w.api.as_ref().unwrap().sent.borrow(),
        &[(-17, "Done".into())]
    );
}

#[test]
fn a_split_progress_message_resumes_or_expires_without_blocking_the_answer() {
    for expired in [false, true] {
        let (_temp, mut w) = fixture();
        w.set_updates(0, "binding", Some(true)).unwrap();
        let body = "🛠".repeat(2200);
        let mut page = json!({"agent":"codex","cursor":1,
            "events":[{"run_id":"run","type":"Stop","seq":1,"at":5,"detail":"Done"}],
            "provider_messages":[commentary("p1", 4, &body)]});
        w.host.page.replace(Some(page.clone()));
        w.tick().unwrap();
        w.store = load(&w.file);
        assert!(w.store.links[0].progress.as_ref().unwrap().update);
        if expired {
            page["provider_messages"] = json!([]);
            w.host.page.replace(Some(page));
        }
        w.tick().unwrap();
        w.tick().unwrap();
        let sent = w.api.as_ref().unwrap().sent.borrow();
        assert_eq!(sent.last().unwrap().1, "Done");
        assert_eq!(sent.len(), if expired { 2 } else { 3 });
        if !expired {
            assert_eq!(
                format!("{}{}", sent[0].1, sent[1].1),
                format!("💭 Progress\n{body}")
            );
        }
        assert!(load(&w.file).links[0].progress.is_none());
    }
}

#[test]
fn a_question_card_cannot_establish_the_initial_progress_boundary() {
    let (_temp, mut w) = fixture();
    let card = commentary("codex-async:call:0", 2, "Optional");
    let mut page = json!({"agent":"codex","cursor":2,"last_event_at":1,"events":[],
        "provider_messages":[card],"provider_messages_error":"Transcript unavailable"});
    w.host.page.replace(Some(page.clone()));
    w.set_updates(0, "binding", Some(true)).unwrap();
    w.tick().unwrap();
    w.store = load(&w.file);
    page.as_object_mut()
        .unwrap()
        .remove("provider_messages_error");
    page["provider_messages"] = json!([card, commentary("old", 3, "Before opt-in")]);
    w.host.page.replace(Some(page.clone()));
    w.tick().unwrap();
    assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());

    page["provider_messages"] = json!([commentary("new", 4, "After recovery")]);
    w.host.page.replace(Some(page));
    w.host.reply.set(true);
    w.tick().unwrap();
    let sent = w.api.as_ref().unwrap().sent.borrow();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1.ends_with("\nAfter recovery"));
}

#[test]
fn a_temporary_provider_error_resumes_progress_after_the_confirmed_bytes() {
    let (_temp, mut w) = fixture();
    w.set_updates(0, "binding", Some(true)).unwrap();
    let body = "🛠".repeat(2200);
    let ok = json!({"agent":"codex","cursor":2,"events":[],
        "provider_messages":[commentary("p", 4, &body)]});
    w.host.page.replace(Some(ok.clone()));
    w.tick().unwrap();
    let sent_bytes = w.api.as_ref().unwrap().sent.borrow()[0].1.len();
    assert!(sent_bytes < body.len());
    w.host
        .page
        .replace(Some(json!({"agent":"codex","cursor":2,"events":[],
        "provider_messages":[],"provider_messages_error":"Transcript unavailable"})));
    w.tick().unwrap();
    w.store = load(&w.file);
    assert_eq!(
        w.store.links[0].progress.as_ref().map(|p| p.sent),
        Some(sent_bytes)
    );
    w.host.page.replace(Some(ok));
    w.tick().unwrap();
    w.tick().unwrap();
    let sent = w.api.as_ref().unwrap().sent.borrow();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        format!("{}{}", sent[0].1, sent[1].1),
        format!("💭 Progress\n{body}")
    );
    assert!(load(&w.file).links[0].progress.is_none());
}

#[test]
fn progress_waits_for_the_prompt_on_the_next_journal_page() {
    let (_temp, mut w) = fixture();
    w.store.links[0].cursor.seq = 1;
    w.set_updates(0, "binding", Some(true)).unwrap();
    let tools: Vec<_> = (2..=201)
        .map(|i| json!({"seq":i,"at":i,"type":"PostToolUse","run_id":"run"}))
        .collect();
    let prompt =
        json!({"seq":202,"at":202,"run_id":"run","type":"UserPromptSubmit","detail":"Check"});
    let answer = json!({"seq":203,"at":204,"run_id":"run","type":"Stop","detail":"Done"});
    let mut page = json!({"agent":"codex","cursor":201,"last_event_at":204,"events":tools,
        "message_events":[prompt,answer],"provider_messages":[commentary("p",203,"Checking")]});
    w.host.page.replace(Some(page.clone()));
    w.tick().unwrap();
    assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());
    assert_eq!(load(&w.file).links[0].cursor.seq, 201);
    page["cursor"] = json!(203);
    page["events"] = json!([prompt, answer]);
    w.host.page.replace(Some(page));
    for _ in 0..3 {
        w.tick().unwrap();
    }
    let sent = w.api.as_ref().unwrap().sent.borrow();
    assert_eq!(sent.len(), 3);
    assert!(sent[0].1.ends_with("\nCheck"));
    assert!(sent[1].1.ends_with("\nChecking"));
    assert_eq!(sent[2].1, "Done");
}

#[test]
fn a_provider_outage_never_blocks_a_regular_answer_or_restarts_a_partial_update() {
    for enabled in [false, true] {
        let (_temp, mut w) = fixture();
        w.set_updates(0, "binding", Some(enabled)).unwrap();
        let body = "x".repeat(4500);
        let mut page = json!({"agent":"codex","cursor":2,"events":[],
            "provider_messages":[commentary("p",4,&body)]});
        w.host.page.replace(Some(page.clone()));
        w.tick().unwrap();
        // Even a reply without a usable timestamp must release a pending
        // update without letting the first part reappear on recovery.
        w.host.reply.set(true);
        w.host.page.replace(Some(json!({"agent":"codex","cursor":3,
            "events":[{"seq":3,"run_id":"run","type":"Stop","detail":"Done"}],
            "provider_messages_error":"Transcript unavailable","provider_messages":[]})));
        w.tick().unwrap();
        w.store = load(&w.file);
        assert!(w.store.links[0].progress.is_none());
        page["cursor"] = json!(3);
        w.host.page.replace(Some(page));
        w.tick().unwrap();
        let sent = w.api.as_ref().unwrap().sent.borrow();
        assert_eq!(sent.len(), if enabled { 2 } else { 1 });
        assert_eq!(sent.last().unwrap().1, "Done");
    }
}

#[test]
fn missing_inherited_history_keeps_current_progress_available() {
    let (_temp, mut w) = fixture();
    w.set_updates(0, "binding", Some(true)).unwrap();
    w.host
        .page
        .replace(Some(json!({"agent":"codex","cursor":2,"events":[],
        "provider_history_notice":"Missing parent","provider_messages_error":"Missing parent",
        "provider_messages":[commentary("p",4,"Current")]})));
    w.tick().unwrap();
    let sent = w.api.as_ref().unwrap().sent.borrow();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1.ends_with("\nCurrent"));
}

fn test_voice() -> voice::Consent {
    voice::Consent {
        key: "agreed".into(),
        provider: SpeechProvider {
            machine_id: Uuid::new_v4().to_string(),
            computer: "studio".into(),
            profile_id: "voice".into(),
            name: "Russian".into(),
            profile_revision: 3,
            adapter: "gigaam".into(),
        },
    }
}

fn note_message(actor: i64, chat: Address, seconds: u64) -> Incoming {
    let mut update = file_message(actor, -17, "caption");
    if let Some(Event::Message {
        chat: dest,
        file: Some(file),
        ..
    }) = &mut update.event
    {
        *dest = chat;
        file.voice_seconds = Some(seconds);
    }
    update
}

fn voice_inbox(w: &mut Worker<FakeAdapter, FakeHost>, text: &str) {
    w.store.account.as_mut().unwrap().voice = Some(test_voice());
    w.host.transcript = text.into();
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![note_message(7, w.store.links[0].chat.id, 3)]);
}

fn finish_voice(w: &mut Worker<FakeAdapter, FakeHost>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        w.tick().unwrap();
        if w.voice_job.is_none() {
            return;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn voice_in_a_topic_only_downloads_for_the_owner_and_delivers_one_encrypted_transcript() {
    let (_temp, mut w) = fixture();
    let address = Address::Topic {
        group: -30,
        thread: 42,
    };
    w.store.links[0].chat.id = address;
    w.store.links[0].chat.scope = Scope::Project;
    w.store.links[0].chat.large = true;
    voice_inbox(&mut w, "  Проверка связи.  ");
    for wrong in [
        note_message(99, address, 2),
        note_message(
            7,
            Address::Topic {
                group: -30,
                thread: 43,
            },
            2,
        ),
    ] {
        let mut wrong = wrong;
        wrong.id = 8 + w.store.offset.min(1);
        w.api.as_ref().unwrap().incoming.replace(vec![wrong]);
        w.tick().unwrap();
    }
    assert!(w.api.as_ref().unwrap().downloads.borrow().is_empty());
    let note = note_message(7, address, 2);
    w.api.as_ref().unwrap().incoming.replace(vec![note.clone()]);
    w.tick().unwrap();
    assert!(w.store.links[0].inbox.len() == 1 && w.voice_job.is_some());
    let disk = std::fs::read_to_string(&w.file).unwrap();
    assert!(!disk.contains("private-token-for-file") && !disk.contains("caption"));
    w.api.as_ref().unwrap().incoming.replace(vec![note]);
    w.host.refuse.set(true);
    finish_voice(&mut w);
    assert!(!std::fs::read_to_string(&w.file)
        .unwrap()
        .contains("Проверка"));
    assert_eq!(w.store.links[0].inbox.len(), 1);
    w.store = load(&w.file);
    w.store.recover();
    w.host.refuse.set(false);
    w.tick().unwrap();
    w.tick().unwrap();
    assert_eq!(
        *w.host.deliveries.borrow(),
        vec!["caption\nПроверка связи."]
    );
    assert!(w.host.attachments.borrow().is_empty());
    assert_eq!(w.host.speech.lock().unwrap().len(), 1);
    assert_eq!(w.api.as_ref().unwrap().downloads.borrow().len(), 1);
}

#[test]
fn reserved_voice_recovery_queries_the_original_job_without_reuploading() {
    let (_temp, mut w) = fixture();
    voice_inbox(&mut w, "recovered transcript");
    w.host.speech_hold.store(true, Ordering::Release);
    w.tick().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while w.host.speech.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    w.voice_job = None;
    w.store = load(&w.file);
    w.store.recover();
    w.host.speech_hold.store(false, Ordering::Release);
    finish_voice(&mut w);
    let calls = w.host.speech.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].1 && !calls[1].1);
    assert_eq!(calls[0].0, calls[1].0);
    assert_eq!(w.api.as_ref().unwrap().downloads.borrow().len(), 1);
    assert_eq!(
        *w.host.deliveries.borrow(),
        vec!["caption\nrecovered transcript"]
    );
}

#[test]
fn disabled_oversize_or_changed_provider_voice_never_becomes_a_file_or_caption() {
    for case in ["off", "long", "switch", "unlink", "empty"] {
        let (_temp, mut w) = fixture();
        voice_inbox(&mut w, if case == "empty" { "" } else { "discard" });
        if case == "off" {
            w.store.account.as_mut().unwrap().voice = None;
        }
        if case == "long" {
            w.api.as_ref().unwrap().incoming.replace(vec![note_message(
                7,
                Address::Group(-17),
                121,
            )]);
        }
        w.tick().unwrap();
        if case == "switch" {
            w.store
                .account
                .as_mut()
                .unwrap()
                .voice
                .as_mut()
                .unwrap()
                .key = "another".into();
            w.voice_job = None;
        }
        if case == "unlink" {
            w.store.links.clear();
            w.persist().unwrap();
            assert!(w.voice_job.is_none());
        }
        finish_voice(&mut w);
        assert!(w.host.deliveries.borrow().is_empty() && w.host.attachments.borrow().is_empty());
        let api = w.api.as_ref().unwrap();
        if matches!(case, "off" | "long") {
            assert!(api.downloads.borrow().is_empty());
        }
        assert_eq!(api.sent.borrow().len(), usize::from(case != "unlink"));
    }
}

#[test]
fn voice_provider_tickets_are_bound_to_one_bot_and_one_choice() {
    let (temp, w) = fixture();
    let host = Host {
        pump: Default::default(),
        actions: crate::actions::Actions::new(temp.path().join("marks")),
    };
    let mut worker = Worker::<Telegram>::new(w.file, host, Default::default()).unwrap();
    worker.store = w.store;
    let key = "fixture".to_owned();
    let view = worker
        .handle(
            Command::VoiceOptions {
                key: key.clone(),
                options: vec![test_voice().provider],
            },
            None,
        )
        .unwrap();
    let ticket = view.voice_options.unwrap()[0].key.clone();
    let choose = |key: String| Command::Voice {
        key,
        choice: Some(ticket.clone()),
    };
    assert!(worker.handle(choose("other".into()), None).is_err());
    let selected = worker.handle(choose(key.clone()), None).unwrap();
    assert_eq!(selected.voice.unwrap().profile_revision, 3);
    assert!(worker.handle(choose(key.clone()), None).is_err());
    worker
        .handle(Command::Voice { key, choice: None }, None)
        .unwrap();
    assert!(load(&worker.file).account.unwrap().voice.is_none());
}

#[test]
fn slow_voice_keeps_its_fifo_position_without_blocking_a_sibling() {
    let (_temp, mut w) = fixture();
    voice_inbox(&mut w, "first");
    w.host.speech_hold.store(true, Ordering::Release);
    w.tick().unwrap();
    let mut other = w.store.links[0].clone();
    other.key = "other".into();
    other.chat.id = Address::Group(-18);
    other.id.selection.session = "sibling".into();
    other.inbox.clear();
    let api = w.api.as_ref().unwrap();
    other.inbox.push_back(
        api.inbox_key(&other)
            .unwrap()
            .seal("sibling".into())
            .unwrap(),
    );
    w.store.links.push(other);
    let link = &mut w.store.links[0];
    link.inbox
        .push_back(api.inbox_key(link).unwrap().seal("second".into()).unwrap());
    w.tick().unwrap();
    assert_eq!(*w.host.deliveries.borrow(), vec!["sibling"]);
    w.host.speech_hold.store(false, Ordering::Release);
    finish_voice(&mut w);
    w.tick().unwrap();
    assert_eq!(
        *w.host.deliveries.borrow(),
        vec!["sibling", "caption\nfirst", "second"]
    );
}

#[test]
fn disabling_the_extension_during_a_voice_job_cannot_deliver_the_result() {
    let (_temp, mut w) = fixture();
    let generation = Arc::new(AtomicU64::default());
    w.activation = runtime::Activation::capture(&generation);
    voice_inbox(&mut w, "discard");
    w.host.speech_hold.store(true, Ordering::Release);
    w.tick().unwrap();
    generation.fetch_add(1, Ordering::AcqRel);
    w.host.speech_hold.store(false, Ordering::Release);
    assert_eq!(w.tick(), Err(UNAVAILABLE));
    assert!(w.host.deliveries.borrow().is_empty());
    assert_eq!(load(&w.file).links[0].inbox.len(), 1);
}

#[test]
fn old_progress_opt_in_migrates_once_and_inherited_values_stay_inherited() {
    for old in [false, true] {
        let (_temp, mut w) = fixture();
        if old {
            w.set_updates(0, "binding", Some(true)).unwrap();
        }
        let mut legacy = serde_json::to_value(&w.store).unwrap();
        legacy.as_object_mut().unwrap().remove("update_defaults");
        legacy["links"][0]
            .as_object_mut()
            .unwrap()
            .remove("update_override");
        w.store = serde_json::from_value(legacy).unwrap();
        w.store.recover();
        assert_eq!(w.store.links[0].update_override, old.then_some(true));
        w.set_update_defaults(None, Some(true)).unwrap();
        w.set_updates(0, "binding", None).unwrap();
        w.store = load(&w.file);
        w.store.recover();
        assert!(w.store.links[0].cursor.updates_enabled());
        assert_eq!(w.store.links[0].update_override, None);
        w.set_update_defaults(None, Some(false)).unwrap();
        assert!(!w.store.links[0].cursor.updates_enabled());
    }
}

#[test]
fn direct_links_follow_current_project_and_session_rules_without_backfilling() {
    let (_temp, mut w) = fixture();
    let mut page = json!({"agent":"codex","cursor":0,"events":[],"provider_messages":[commentary("old",1,"Before")]});
    w.host.page.replace(Some(page.clone()));
    w.set_update_defaults(None, Some(true)).unwrap();
    w.set_update_defaults(Some("design".into()), Some(false))
        .unwrap();
    w.tick().unwrap();
    assert!(!w.store.links[0].cursor.updates_enabled());
    w.host.moved.set(true);
    w.tick().unwrap();
    assert!(w.store.links[0].cursor.updates_enabled());
    page["provider_messages"]
        .as_array_mut()
        .unwrap()
        .push(commentary("new", 2, "After"));
    w.host.page.replace(Some(page));
    w.tick().unwrap();
    let api = w.api.as_ref().unwrap();
    assert_eq!(api.sent.borrow().len(), 1);
    assert!(api.sent.borrow()[0].1.ends_with("After"));
    w.set_updates(0, "binding", Some(false)).unwrap();
    w.set_update_defaults(Some("new".into()), Some(true))
        .unwrap();
    assert!(!w.store.links[0].cursor.updates_enabled());
    w.set_updates(0, "binding", None).unwrap();
    assert!(w.store.links[0].cursor.updates_enabled());
    w.set_update_defaults(None, Some(false)).unwrap();
    assert!(w.store.links[0].cursor.updates_enabled());
    w.set_update_defaults(Some("new".into()), None).unwrap();
    assert!(!w.store.links[0].cursor.updates_enabled());
}

#[test]
fn automatic_topics_and_dedicated_groups_share_progress_defaults_but_keep_their_own_route() {
    for automatic in [false, true] {
        let (_temp, mut w) = fixture();
        let link = w.store.links.remove(0);
        w.set_update_defaults(Some("design".into()), Some(true))
            .unwrap();
        if automatic {
            let mut id = link.id;
            id.launch = Some("launch".into());
            w.attach_topic(
                id,
                &forum(-21, None),
                TopicTitle::new(Some("Design"), "Session"),
                Some(&fresh_launch()),
                None,
            )
            .unwrap();
        } else {
            w.attach(link.id, link.chat, None).unwrap();
        }
        let updated = &w.store.links[0];
        assert!(updated.cursor.updates_enabled());
        assert_eq!(updated.update_override, None);
        assert_eq!(
            updated.chat.scope,
            if automatic {
                Scope::Global
            } else {
                Scope::Session
            }
        );
        w.set_update_defaults(Some("design".into()), None).unwrap();
        assert!(!w.store.links[0].cursor.updates_enabled());
    }
}

#[test]
fn progress_commands_require_current_account_and_project_and_do_not_list_defaults_per_session() {
    use zerus_client_core::swarm;
    let (temp, fixture) = fixture();
    let pump = crate::pump::Pump::default();
    let org = json!({"default_project":"p","projects":[{"id":"p","name":"Project","sessions":[]}]});
    pump.present(&org, Arc::new(swarm::members(&org)), 1, Default::default());
    let host = Host {
        pump,
        actions: crate::actions::Actions::new(temp.path().join("marks")),
    };
    let mut w = Worker::<Telegram>::new(fixture.file, host, Default::default()).unwrap();
    w.store = fixture.store;
    let selection = w.store.links[0].id.selection.clone();
    let command = |key: &str, id: &str| Command::UpdateDefaults {
        key: key.into(),
        project: Some(id.into()),
        enabled: Some(true),
    };
    assert!(matches!(w.handle(command("other", "p"), None), Err(STALE)));
    assert!(matches!(
        w.handle(command("fixture", "missing"), None),
        Err(STALE)
    ));
    assert!(matches!(
        w.handle(command("fixture", "p"), Some(selection.clone())),
        Err(STALE)
    ));
    let settings = w.handle(command("fixture", "p"), None).unwrap();
    assert!(settings.update_defaults.unwrap().projects["p"]);
    let mode = |key: &str| Command::GroupProgress {
        key: key.into(),
        separate_messages: false,
    };
    assert!(matches!(w.handle(mode("other"), None), Err(STALE)));
    assert!(matches!(
        w.handle(mode("fixture"), Some(selection.clone())),
        Err(STALE)
    ));
    let settings = w
        .handle(mode("fixture"), None)
        .unwrap()
        .update_defaults
        .unwrap();
    assert!(!settings.separate_messages && settings.projects["p"]);
    assert!(!load(&w.file).update_defaults.unwrap().separate_messages);
    let view = w.handle(Command::Status, Some(selection)).unwrap();
    assert!(view.update_defaults.is_none());
    assert_eq!(view.trusted_count, Some(0));
    assert!(!view.updates);
}

#[test]
fn private_start_works_before_the_first_link_and_does_not_repeat_after_restart() {
    let (_temp, mut w) = fixture();
    w.store.links.clear();
    assert!(w.polling());
    let update = Incoming {
        id: 47,
        event: Some(Event::Menu(profile::Request {
            actor: 44,
            bot: None,
            date: chrono::Utc::now().timestamp(),
            russian: false,
            unlinked: None,
            help: false,
        })),
    };
    w.api
        .as_ref()
        .unwrap()
        .incoming
        .replace(vec![update.clone()]);
    w.tick().unwrap();
    w.store = load(&w.file);
    w.store.recover();
    assert_eq!(w.store.offset, 48);
    w.api.as_ref().unwrap().incoming.replace(vec![update]);
    w.tick().unwrap();
    assert_eq!(
        w.api.as_ref().unwrap().menus.borrow().as_slice(),
        &[(44, profile::Role::Visitor)]
    );
    assert!(w.store.links.is_empty());
    assert!(w.api.as_ref().unwrap().sent.borrow().is_empty());
}

#[test]
fn profile_uploads_are_reserved_once_and_failure_does_not_disconnect_the_bot() {
    use profile::{Avatar, Status, Step};
    let (_temp, mut w) = fixture();
    w.begin_profile(Avatar::default()).unwrap();
    assert_eq!(load(&w.file).profile.unwrap().avatar, Avatar::Shadow);
    assert_eq!(load(&w.file).profile.unwrap().status, Status::Incomplete);
    assert_eq!(w.profile_view().unwrap().status, Status::Syncing);
    w.api.as_ref().unwrap().no_network.set(true);
    w.advance_profile();
    assert_eq!(w.profile_step, None);
    w.store = load(&w.file);
    w.store.recover();
    assert_eq!(w.store.profile.unwrap().status, Status::Incomplete);
    assert!(w.polling() && w.store.links.len() == 1);
    w.api.as_ref().unwrap().no_network.set(false);
    w.begin_profile(Avatar::Orbit).unwrap();
    assert_eq!(w.profile_step, Some(Step::Apply(0)));
    w.advance_profile();
    let saved = load(&w.file).profile.unwrap();
    assert_eq!(saved.status, Status::Synced);
    assert_eq!(saved.avatar, Avatar::Orbit);
}

#[test]
fn profile_sync_is_limited_to_the_current_settings_account_and_bundled_artwork() {
    use profile::Avatar;
    let (temp, fixture) = fixture();
    let host = Host {
        pump: crate::pump::Pump::default(),
        actions: crate::actions::Actions::new(temp.path().join("marks")),
    };
    let mut worker = Worker::<Telegram>::new(fixture.file, host, Default::default()).unwrap();
    worker.store = fixture.store;
    let selected = worker.store.links[0].id.selection.clone();
    let command = |key: &str| Command::SyncProfile {
        key: key.into(),
        avatar: Avatar::Chat,
    };
    assert!(matches!(
        worker.handle(command("fixture"), Some(selected)),
        Err(STALE)
    ));
    assert!(matches!(
        worker.handle(command("replaced"), None),
        Err(STALE)
    ));
    assert!(matches!(
        worker.handle(command("fixture"), None),
        Err(LOCKED)
    ));
    for body in [
        json!({"op":"sync_profile","key":"fixture","avatar":"/tmp/arbitrary.jpg"}),
        json!({"op":"sync_profile","key":"fixture","avatar":"jade","url":"https://example.invalid"}),
    ] {
        assert!(serde_json::from_value::<Command>(body).is_err());
    }
    worker.api = Some(Telegram::new(format!("1:{}", "a".repeat(32))).unwrap());
    assert!(worker.handle(command("fixture"), None).is_ok());
    assert!(matches!(
        worker.handle(command("fixture"), None),
        Err(STALE)
    ));
}

#[test]
fn only_the_owner_gets_private_destinations_and_only_five_active_chats() {
    use profile::{Request, Role};
    let (_temp, mut w) = fixture();
    let sample = w.store.links.pop().unwrap();
    let links: Vec<_> = (0..8)
        .map(|i| {
            let mut link = sample.clone();
            link.chat.title = format!("Private group {i}");
            link.chat.large = true;
            link.chat.id = Address::Topic {
                group: -1_000_000_000_007,
                thread: 10 + i,
            };
            link.paused = i == 7;
            link.uncertain = i == 6;
            link
        })
        .collect();
    let req = Request {
        actor: 7,
        date: 19,
        unlinked: None,
        help: false,
        russian: false,
        bot: None,
    };
    for role in [Role::Owner, Role::Manager, Role::Member, Role::Visitor] {
        let body = telegram::menu_body(&req, role, &links);
        let wire = body.to_string();
        if role == Role::Owner {
            assert_eq!(wire.matches("https://t.me/c/").count(), 5);
            assert!(wire.contains("https://t.me/c/7/15"));
            assert!(wire.contains("Private group 5"));
            assert!(!wire.contains("Private group 6") && !wire.contains("Private group 7"));
        } else {
            assert!(!wire.contains("Private group") && !wire.contains("t.me/c/"));
        }
    }
}
