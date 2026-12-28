//! Device-local external chats. Each built-in adapter serializes pairing,
//! disconnect, provider offsets and native requests, even with no Activity open.
mod access;
mod activity;
mod collect;
mod delivery;
mod inbox;
mod profile;
mod progress;
mod reply_files;
mod runtime;
mod telegram;
#[cfg(all(test, unix))]
mod tests;
mod topics;
mod typing;
mod voice;
use topics::{Address, Forum, Scope, TopicEdit, TopicTitle};
use zerus_client_core::voice::transcription::{self, Provider as SpeechProvider};

use activity::{Cursor, Host, Identity};
pub use runtime::{start, Messaging};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use uuid::Uuid;
use zerus_client_core::{attachments::Attachment, fsx};

type Result<T> = std::result::Result<T, &'static str>;
const FILE_READ: &str = "Could not read the attachment in Zerus.";
const STATE: &str = "Could not save external chat state. Delivery stopped.";
const LOCKED: &str = "Unlock the system credential store and test the connection.";
const UNAVAILABLE: &str = "External chat is unavailable.";
const STALE: &str = "The connection changed. Open the dialog again.";
const EXPIRED: &str = "Pairing expired. Start again.";
const LINKED: &str = "This group or session is already connected.";
const LIMIT: usize = 64;
const MAX_INBOX: usize = 64;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_STORE_BYTES: usize = 12 << 20;

#[derive(Clone)]
struct Incoming {
    id: i64,
    event: Option<Event>,
}
#[derive(Clone)]
enum Event {
    Menu(profile::Request),
    PairOwner(String, Person),
    PairChat(String, i64, Chat, bool),
    SharedUser {
        actor: i64,
        request: i32,
        person: Person,
    },
    Manage(access::Management),
    Control(collect::Control),
    Progress(progress::Request),
    Message {
        russian: bool,
        album: Option<String>,
        photo: bool,
        date: i64,
        forward: Option<String>,
        chat: Address,
        actor: i64,
        message: i64,
        text: String,
        file: Option<RemoteFile>,
    },
}

/// Provider reference only. Resolve bytes after checking the sender and session.
#[derive(Clone, Serialize, Deserialize)]
struct RemoteFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    voice_seconds: Option<u64>,
    id: String,
    name: String,
    size: Option<u64>,
}
enum InputFailure {
    // Exact input-lock refusal for this UUID before any input. The original
    // UUID is spent. The encrypted item may be offered again after readiness.
    Pending,
    // The local check failed before a native action could start.
    NotStarted(&'static str),
    Refused(collect::Refusal),
    Media(&'static str),
    Unknown(&'static str),
}

#[cfg_attr(test, derive(Debug))]
enum PostFailure {
    Rejected(&'static str, i64),
    Unknown(&'static str),
}

struct Stamp {
    current_run: bool,
    needs_action: bool,
    updated_at: Option<f64>,
    working: bool,
    title: String,
}

trait Sessions {
    fn recognizer(&self, id: &Identity, run: &str) -> voice::Recognize;
    fn stamp(&self, id: &Identity) -> Result<Stamp>;
    fn project(&self, id: &Identity) -> Option<(String, String)>;
    fn read(&self, id: &Identity, after: i64, updates: bool) -> Result<activity::Page>;
    fn prepare(&self, id: &Identity) -> Result<String>;
    fn previous_pending(&self, id: &Identity, run: &str, queued: bool) -> Result<bool>;
    fn attachment(
        &self,
        id: &Identity,
        run: &str,
        request: &str,
        index: usize,
    ) -> Result<Attachment>;
    fn reply_file(
        &self,
        id: &Identity,
        run: &str,
        file: &reply_files::Reference,
    ) -> Result<Attachment>;
    fn deliver(
        &self,
        provider: &'static str,
        id: &Identity,
        run: &str,
        text: &str,
        attachments: Vec<Attachment>,
        request: String,
    ) -> std::result::Result<Option<String>, InputFailure>;
}

/// Trusted built-in bot integrations own their native entry points and local identities.
/// The host handles session selection, durable delivery and credential storage.
trait Messenger: Adapter + Clone + Send + 'static {
    const FILE: &'static str;
    const KEYRING: &'static str;
    const MISSING: &'static str;
    const INCOMPLETE: &'static str;
    const LEAVE_FAILED: &'static str;

    fn new(token: String) -> Result<Self>;
    fn restore(token: String, bot: &Person) -> Result<Self>;
    fn secret(&self) -> &str;
    fn test(&self, configured: bool) -> Result<Person>;
    fn allow_groups(&self) -> Result<()>;
    fn setup() -> Result<()>;
    fn pair(bot: &Person, nonce: &str, pairing: &Pairing) -> Result<()>;
    fn open_chat(chat: &Chat) -> Result<()>;
    fn open_forum(group: i64) -> Result<()>;
    /// Ephemeral presence only. Return how long to wait before refreshing it.
    fn typing(&self, chat: Address) -> Duration;
}

/// Only the first part can have an app-supplied heading. Progress text
/// keeps its style across parts. Never infer either from the message body.
#[derive(Clone, Copy)]
struct Part<'a> {
    link: Option<&'a crate::session_link::SessionLink>,
    text: &'a str,
    heading: bool,
    update: bool,
}

impl<'a> From<&'a str> for Part<'a> {
    fn from(text: &'a str) -> Self {
        Self {
            link: None,
            text,
            heading: false,
            update: false,
        }
    }
}

trait Adapter {
    const ID: &'static str;
    const OFFSET_TTL: Option<i64> = None;
    fn profile_step(&self, step: profile::Step, avatar: profile::Avatar) -> Result<profile::Step>;
    fn menu(
        &self,
        request: &profile::Request,
        role: profile::Role,
        links: &[Binding],
    ) -> Result<()>;
    fn inbox_key(&self, link: &Binding) -> Result<inbox::Key>;
    fn poll(&self, offset: i64) -> Result<Vec<Incoming>>;
    /// Read the pending batch without acknowledging any group's input.
    fn pending_updates(&self) -> Result<Vec<Incoming>>;
    fn card(
        &self,
        chat: Address,
        id: Option<i64>,
        card: &collect::Card,
    ) -> std::result::Result<i64, PostFailure>;
    fn delete_card(&self, chat: Address, id: i64) -> Result<()>;
    fn answer_button(&self, id: &str, text: &str) -> Result<()>;
    fn deferred_download(&self, file: RemoteFile) -> voice::Download;
    fn download(&self, file: &RemoteFile) -> Result<Attachment>;
    fn caption<'a>(&self, text: &'a str) -> &'a str;
    fn album_caption<'a>(&self, text: &'a str) -> &'a str {
        self.caption(text)
    }
    /// Maximum contiguous media of this type in one provider request.
    fn album_limit(file: &Attachment) -> usize;
    fn post_files(
        &self,
        chat: Address,
        files: &[Attachment],
        caption: Part<'_>,
    ) -> std::result::Result<Option<Prompt>, PostFailure>;
    /// Retain the exact delivered prompt only in memory, on this binding.
    fn post_prompt(
        &self,
        chat: Address,
        part: Part<'_>,
    ) -> std::result::Result<(usize, Option<Prompt>), PostFailure>;
    fn edit_prompt(
        &self,
        prompt: &Prompt,
        preview: Option<&str>,
    ) -> std::result::Result<(), PostFailure>;
    /// A preview can expire or fail without touching durable sends.
    fn draft(
        &self,
        chat: Address,
        id: u32,
        text: &str,
        link: Option<&crate::session_link::SessionLink>,
    ) -> std::result::Result<(), PostFailure>;
    /// Number of source bytes confirmed, including a shorter plain-text fallback.
    fn post(&self, chat: Address, part: Part<'_>) -> std::result::Result<usize, PostFailure>;
    fn request_user(&self, owner: i64, request: i32) -> Result<()>;
    fn check_admin(&self, group: i64, actor: i64) -> Result<()>;
    fn check_forum(&self, group: i64) -> topics::TopicResult;
    fn create_topic(&self, group: i64, title: &str) -> Result<i64>;
    fn edit_topic(&self, group: i64, thread: i64, title: &str) -> TopicEdit;
    fn leave(&self, chat: i64) -> Result<()>;
    fn parts<'a>(&self, text: &'a str) -> Vec<&'a str>;
}

#[derive(Clone, Serialize, Deserialize)]
struct Person {
    id: i64,
    name: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Chat {
    id: Address,
    #[serde(default)]
    scope: Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    topic: Option<TopicTitle>,
    title: String,
    message: i64,
    large: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    computer: String,
    session: String,
    run: String,
    conversation: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Progress {
    digest: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    update: bool,
    sent: usize,
    #[serde(default)]
    file_index: usize,
    // A provider refusal can be retried, but the path may now name different bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // A single hex digest on older clients, colon-delimited in album order.
    file_digest: Option<String>,
    retry_at: i64,
}

/// Adapter-owned edit receipt. Never serialize message content or accept
/// an edit target from incoming chat events or the renderer.
#[derive(Clone)]
struct Prompt {
    chat: Address,
    message: i64,
    original: serde_json::Value,
}

#[derive(Clone, Default)]
struct Draft {
    prompt: Option<Prompt>,
    edited: bool,
    id: Option<u32>,
    visible_until: Option<Instant>,
    limited_until: Option<Instant>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Binding {
    #[serde(skip)]
    draft: Draft,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    update_override: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    batches: Vec<collect::Batch>,
    #[serde(default)]
    access: access::Session,
    key: String,
    id: Identity,
    chat: Chat,
    // The original pairing post remains the target of Open Chat.
    #[serde(default)]
    input_after: i64,
    cursor: Cursor,
    paused: bool,
    uncertain: bool,
    // Opaque ID only. A refusal whose chat notice failed must survive
    // normal polling, successful sends and restarts until acknowledged.
    #[serde(default)]
    missed_notice: Option<String>,
    #[serde(default)]
    sending: bool,
    #[serde(skip)]
    problem: Option<&'static str>,
    #[serde(skip)]
    polled: Option<(Instant, Option<f64>)>,
    #[serde(default)]
    inbox: VecDeque<inbox::PendingText>,
    #[serde(default)]
    posting: bool,
    #[serde(default)]
    progress: Option<Progress>,
}

#[derive(Clone, Serialize, Deserialize)]
struct UpdateDefaults {
    #[serde(default = "UpdateDefaults::separate_by_default")]
    separate_messages: bool,
    enabled: bool,
    projects: std::collections::BTreeMap<String, bool>,
}

impl UpdateDefaults {
    // Existing groups keep their history unless the owner explicitly chooses edits.
    fn separate_by_default() -> bool {
        true
    }
}

impl Default for UpdateDefaults {
    fn default() -> Self {
        Self {
            separate_messages: Self::separate_by_default(),
            enabled: false,
            projects: Default::default(),
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    progress_menu_checked: bool,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    group_updates: std::collections::BTreeMap<i64, bool>,
    #[serde(skip)]
    progress_panels: VecDeque<progress::Panel>,
    #[serde(skip)]
    private_hint: Option<(Address, Instant)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<profile::Profile>,
    #[serde(default)]
    update_defaults: Option<UpdateDefaults>,
    #[serde(default)]
    collection_delay: collect::Delay,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    receipts: VecDeque<collect::Receipt>,
    account: Option<Account>,
    offset: i64,
    #[serde(default)]
    last_update: i64,
    links: Vec<Binding>,
    #[serde(default)]
    forums: Vec<Forum>,
    // Read the original account-wide switch once. Never leave it on for
    // older clients that cannot enforce project exclusions.
    #[serde(default, skip_serializing)]
    automatic_since: Option<i64>,
    #[serde(default)]
    inactive_topics: VecDeque<topics::Inactive>,
    // A durable deletion intent closes the crash windows on both sides of
    // a keychain write. Only the opaque key is kept here.
    #[serde(default)]
    cleanup: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Account {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    voice: Option<voice::Consent>,
    key: String,
    bot: Person,
    owner: Person,
}

impl Binding {
    fn dismiss(&mut self, key: &str, notice: &str) -> Result<()> {
        if self.key != key || self.missed_notice.as_deref() != Some(notice) {
            return Err(STALE);
        }
        self.missed_notice = None;
        Ok(())
    }

    fn stop_updates(&mut self) {
        self.cursor.stop_updates();
        self.draft = Draft::default();
        if self.progress.as_ref().is_some_and(|p| p.update) {
            self.progress = None;
        }
        self.polled = None;
    }

    fn pause(&mut self) {
        self.paused = true;
        self.draft = Draft::default();
        self.inbox.clear();
        self.progress = None;
    }
}

impl Store {
    fn inherited_updates(&self, project: Option<&str>) -> (bool, bool) {
        let Some(defaults) = &self.update_defaults else {
            return (false, false);
        };
        match project {
            Some(id) => match defaults.projects.get(id) {
                Some(value) => (*value, true),
                None => (defaults.enabled, false),
            },
            // Never guess a project's consent if the session can't be resolved.
            None => (defaults.enabled && defaults.projects.is_empty(), false),
        }
    }

    fn recover(&mut self) {
        self.prune_group_updates();
        // The original per-session box defaulted to off. Preserve only
        // positive opt-ins, once, before introducing inherited settings.
        if self.update_defaults.is_none() {
            for link in &mut self.links {
                if link.cursor.updates_enabled() {
                    link.update_override = Some(true);
                }
            }
            self.update_defaults = Some(UpdateDefaults::default());
        }
        if let Some(since) = self.automatic_since.take() {
            for forum in &mut self.forums {
                forum.automatic_since = Some(since);
            }
        }
        let separate = self
            .update_defaults
            .as_ref()
            .is_none_or(|d| d.separate_messages);
        for i in 0..self.links.len() {
            let (prior, rest) = self.links.split_at_mut(i);
            let link = &mut rest[0];
            // The first live snapshot after restart is a new preview baseline.
            // Retain every ordinary receipt, including pending multipart finals.
            if link.chat.id.private() {
                link.stop_updates();
            } else if !separate && link.progress.as_ref().is_some_and(|p| p.update) {
                // Older builds may have reserved part of a separate progress
                // message. Never resume it in inline mode.
                link.progress = None;
            }
            link.uncertain |= std::mem::take(&mut link.sending);
            link.uncertain |= std::mem::take(&mut link.posting);
            // Old stores allowed two aliases for one session. Never pick a
            // winner or let the other binding publish before manual review.
            for other in prior {
                if (other.id.machine == link.id.machine
                    && other.id.selection.session == link.id.selection.session)
                    || other.chat.id.conflicts(link.chat.id)
                {
                    link.pause();
                    other.pause();
                }
            }
        }
    }

    fn index(&self, s: &Selection, machine: Option<&str>) -> Option<usize> {
        self.links
            .iter()
            .position(|l| {
                l.id.selection.computer == s.computer && l.id.selection.session == s.session
            })
            .or_else(|| {
                self.links.iter().position(|l| {
                    l.id.selection.session == s.session && machine == Some(l.id.machine.as_str())
                })
            })
    }
}

enum Pairing {
    Forum {
        project: Option<String>,
        candidate: Option<Chat>,
    },
    Owner {
        bot: Person,
        candidate: Option<Person>,
    },
    Group {
        id: Identity,
        candidate: Option<Chat>,
    },
}

struct Pending {
    problem: Option<&'static str>,
    expires: Instant,
    nonce: String,
    ticket: String,
    pairing: Pairing,
}

impl Pending {
    fn new(pairing: Pairing) -> Self {
        Self {
            problem: None,
            expires: Instant::now() + Duration::from_secs(300),
            nonce: Uuid::new_v4().simple().to_string(),
            ticket: Uuid::new_v4().to_string(),
            pairing,
        }
    }
    fn matches(&self, s: Option<&Selection>) -> bool {
        match &self.pairing {
            Pairing::Owner { .. } | Pairing::Forum { .. } => s.is_none(),
            Pairing::Group { id, .. } => Some(&id.selection) == s,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    SyncProfile {
        key: String,
        avatar: profile::Avatar,
    },
    CollectionDelay {
        key: String,
        delay: collect::Delay,
    },
    Access {
        key: String,
        project: Option<String>,
        action: access::Action,
    },
    Bindings,
    Status,
    Setup,
    Connect {
        token: String,
    },
    Test,
    VoiceOptions {
        key: String,
        #[serde(skip)]
        options: Vec<SpeechProvider>,
    },
    Voice {
        key: String,
        choice: Option<String>,
    },
    Disconnect {
        key: String,
    },
    Select {
        key: String,
    },
    SelectForum {
        key: String,
        project: Option<String>,
    },
    OpenForum {
        key: String,
    },
    RemoveForum {
        key: String,
    },
    Automatic {
        key: String,
        project: Option<String>,
        enabled: bool,
    },
    InheritAutomatic {
        key: String,
        project: String,
    },
    GroupProgress {
        key: String,
        separate_messages: bool,
    },
    ForumUpdates {
        key: String,
        enabled: Option<bool>,
    },
    UpdateDefaults {
        key: String,
        project: Option<String>,
        enabled: Option<bool>,
    },
    PrivateTopic {
        key: String,
        #[serde(default)]
        updates: Option<bool>,
    },
    MoveTopic {
        key: String,
        destination: String,
    },
    Export {
        key: String,
        #[serde(default)]
        updates: Option<bool>,
    },
    Confirm {
        ticket: String,
        #[serde(default)]
        updates: Option<bool>,
    },
    Updates {
        key: String,
        enabled: Option<bool>,
    },
    Cancel {
        ticket: String,
    },
    Open {
        key: String,
    },
    Unlink {
        key: String,
    },
    Dismiss {
        key: String,
        notice: String,
    },
}

// A list row needs only the target identity and the group label.
#[derive(Serialize)]
struct ChatBinding {
    computer: String,
    machine: String,
    session: String,
    conversation: String,
    chat: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    private_topic: bool,
    scope: Scope,
}

impl From<&Binding> for ChatBinding {
    fn from(link: &Binding) -> Self {
        let s = &link.id.selection;
        Self {
            computer: s.computer.clone(),
            machine: link.id.machine.clone(),
            session: s.session.clone(),
            conversation: s.conversation.clone(),
            chat: link.chat.title.clone(),
            private_topic: link.chat.id.private(),
            scope: link.chat.scope,
        }
    }
}

#[derive(Default, Serialize)]
pub struct View {
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<profile::Profile>,
    collection_delay: collect::Delay,
    #[serde(skip_serializing_if = "Option::is_none")]
    access: Option<access::Panel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    voice: Option<SpeechProvider>,
    #[serde(skip_serializing_if = "Option::is_none")]
    voice_options: Option<Vec<voice::Consent>>,
    forums: Vec<topics::ForumView>,
    suggested: Option<topics::ForumView>,
    scope: Option<Scope>,
    forum_project: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    bindings: Vec<ChatBinding>,
    bot: Option<Person>,
    account: Option<String>,
    chat: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    private_topic: bool,
    binding: Option<String>,
    updates: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    update_group: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    group_rules: Vec<progress::GroupRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    update_defaults: Option<UpdateDefaults>,
    #[serde(skip_serializing_if = "Option::is_none")]
    update_override: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    update_project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trusted_count: Option<usize>,
    cleanup: bool,
    paused: bool,
    missed_notice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    export_notice: Option<&'static str>,
    problem: Option<&'static str>,
    pending: Option<String>,
    expires_in_ms: Option<u64>,
    candidate: Option<Person>,
    group: Option<String>,
}

fn entry<A: Messenger>(key: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(A::KEYRING, key).map_err(|_| LOCKED)
}

fn forget<A: Messenger>(key: &str) -> Result<()> {
    const RETRY: &str = "Unlock the credential store and retry removing the saved token.";
    match entry::<A>(key).map_err(|_| RETRY)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        _ => Err(RETRY),
    }
}

struct Worker<A, H = Host> {
    downloads: std::sync::Arc<tokio::sync::Semaphore>,
    transfers: Option<collect::Transfers>,
    picker: Option<access::Picker>,
    voice_job: Option<voice::Job>,
    voice_options: Vec<voice::Consent>,
    activation: runtime::Activation,
    typing: Option<typing::Watch>,
    file: PathBuf,
    host: H,
    store: Store,
    pending: Option<Pending>,
    api: Option<A>,
    fault: Option<&'static str>,
    poll_error: Option<&'static str>,
    stopped: bool,
    next: usize,
    input_next: usize,
    launches: VecDeque<topics::Launch>,
    auto_error: Option<(Option<Selection>, &'static str)>,
    profile_step: Option<profile::Step>,
    settings_changed: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

impl<A: Messenger> Worker<A> {
    fn new(file: PathBuf, host: Host, activation: runtime::Activation) -> Result<Self> {
        let store: Store =
            match fsx::read_private_bounded(&file, MAX_STORE_BYTES).map_err(|_| STATE)? {
                None => Store::default(),
                Some(bytes) => serde_json::from_slice(&bytes).map_err(|_| STATE)?,
            };
        if store.cleanup.is_some() && store.account.is_some()
            || store.group_updates.len() > LIMIT * 2
            || store.group_updates.keys().any(|id| *id >= 0)
            || store.links.len() > LIMIT
            || store
                .update_defaults
                .as_ref()
                .is_some_and(|d| d.projects.len() > LIMIT)
            || store.links.iter().map(|l| l.inbox.len()).sum::<usize>() > MAX_INBOX
            || !store.valid_topics()
            || !store.valid_collections()
        {
            return Err(STATE);
        }
        let mut worker = Self {
            downloads: std::sync::Arc::new(tokio::sync::Semaphore::new(3)),
            transfers: None,
            picker: None,
            voice_job: None,
            voice_options: Vec::new(),
            activation,
            typing: None,
            file,
            host,
            store,
            pending: None,
            api: None,
            fault: None,
            poll_error: None,
            stopped: false,
            next: 0,
            input_next: 0,
            launches: VecDeque::new(),
            auto_error: None,
            profile_step: None,
            settings_changed: None,
        };
        worker.store.recover();
        worker.prune_access();
        worker.retire_collections();
        if let Err(e) = worker.clean_credentials() {
            worker.fault = Some(e);
        }
        if worker.store.account.is_some() {
            if let Err(e) = worker.unlock() {
                worker.fault = Some(e);
            }
        }
        Ok(worker)
    }

    fn clean_credentials(&mut self) -> Result<()> {
        self.finish_cleanup(forget::<A>)
    }

    fn unlock(&mut self) -> Result<()> {
        let a = self.store.account.as_ref().ok_or(A::MISSING)?;
        let token = entry::<A>(&a.key)?.get_password().map_err(|_| LOCKED)?;
        self.api = Some(A::restore(token, &a.bot)?);
        if self.store.profile.is_none() {
            self.profile_step = Some(profile::Step::Inspect(0));
        } else if !self.store.progress_menu_checked
            && self
                .store
                .profile
                .is_some_and(|p| p.status == profile::Status::Synced)
        {
            self.profile_step = Some(profile::Step::CheckMenu(0));
        }
        self.fault = None;
        Ok(())
    }
}

impl<A: Adapter, H: Sessions> Worker<A, H> {
    fn finish_cleanup(&mut self, remove: impl FnOnce(&str) -> Result<()>) -> Result<()> {
        if let Some(key) = &self.store.cleanup {
            remove(key)?;
            self.store.cleanup = None;
            self.persist()?;
            self.fault = None;
        }
        Ok(())
    }

    fn resolve_updates(&self, id: &Identity, group: i64, choice: Option<bool>) -> bool {
        choice
            .or_else(|| self.store.group_updates.get(&group).copied())
            .unwrap_or_else(|| {
                let project = self
                    .store
                    .update_defaults
                    .as_ref()
                    .filter(|d| !d.projects.is_empty())
                    .and_then(|_| self.host.project(id));
                self.store
                    .inherited_updates(project.as_ref().map(|(id, _)| id.as_str()))
                    .0
            })
    }

    fn attach(&mut self, id: Identity, chat: Chat, choice: Option<bool>) -> Result<()> {
        self.attach_existing(id, chat, choice, None)
    }

    fn attach_existing(
        &mut self,
        id: Identity,
        chat: Chat,
        choice: Option<bool>,
        replace: Option<usize>,
    ) -> Result<()> {
        if self.store.links.len() >= LIMIT && replace.is_none() {
            return Err("Disconnect an external chat before adding another.");
        }
        let owner = self.store.account.as_ref().ok_or(STALE)?.owner.id;
        if self.store.index(&id.selection, Some(&id.machine)) != replace
            || self
                .store
                .links
                .iter()
                .any(|l| l.chat.id.conflicts(chat.id))
            || self
                .store
                .forums
                .iter()
                .any(|f| chat.id == Address::Group(f.group))
        {
            return Err(LINKED);
        }
        let api = self.api.as_ref().ok_or(LOCKED)?;
        let show_updates = self.resolve_updates(&id, chat.id.group(), choice);
        let page = self.host.read(&id, 0, show_updates)?;
        if page.run != id.selection.run {
            return Err(STALE);
        }
        // A busy sibling can leave pre-confirmation input in the common
        // queue. Fence only this group, keeping the shared offset intact.
        let mut input_after = chat.message;
        self.activation.check()?;
        let updates = api.pending_updates()?;
        self.activation.check()?;
        for update in updates {
            // A standalone session starts owner-only. A reused topic may
            // already have inherited senders and delegated managers.
            let (group, message) = match update.event {
                Some(Event::Message {
                    chat: group,
                    actor,
                    message,
                    ..
                }) if actor == owner || chat.id.thread().is_some() => (group, message),
                Some(Event::Manage(c)) if chat.id.thread().is_some() => (c.chat, c.message),
                Some(Event::Progress(c)) if c.press.is_none() => (c.chat, c.message),
                Some(Event::Control(c)) if c.callback.is_none() => (c.chat, c.message),
                _ => continue,
            };
            if group == chat.id {
                input_after = input_after.max(message);
            }
        }
        self.save_link(
            id,
            chat,
            input_after,
            page.link_cursor(show_updates),
            choice,
            replace,
        )
    }

    fn set_updates(&mut self, i: usize, key: &str, choice: Option<bool>) -> Result<()> {
        let link = &self.store.links[i];
        if link.key != key {
            return Err(STALE);
        }
        let enabled = self.resolve_updates(&link.id, link.chat.id.group(), choice);
        let link = &mut self.store.links[i];
        if !enabled {
            link.stop_updates();
        } else if !link.cursor.updates_enabled() {
            let page = self.host.read(&link.id, link.cursor.seq, true)?;
            page.start_updates(&mut link.cursor);
            link.polled = None;
        }
        link.update_override = choice;
        self.persist()
    }

    fn set_update_defaults(
        &mut self,
        project: Option<String>,
        enabled: Option<bool>,
    ) -> Result<()> {
        let defaults = self.store.update_defaults.get_or_insert_default();
        match (project, enabled) {
            (None, Some(value)) => defaults.enabled = value,
            (Some(id), Some(value)) => {
                if defaults.projects.len() >= LIMIT && !defaults.projects.contains_key(&id) {
                    return Err("Reset another project rule before adding one.");
                }
                defaults.projects.insert(id, value);
            }
            (Some(id), None) => {
                defaults.projects.remove(&id);
            }
            (None, None) => return Err(STALE),
        }
        self.revoke_updates(|l| l.update_override.is_none());
        self.persist()
    }

    fn revoke_updates(&mut self, affected: impl Fn(&Binding) -> bool) {
        // Revoke immediately, including partially sent progress. Enabling
        // takes a fresh baseline on the next normal poll, never a blocking
        // series of remote Activity reads on the settings path.
        for i in 0..self.store.links.len() {
            let link = &self.store.links[i];
            if affected(link)
                && link.cursor.updates_enabled()
                && !self.resolve_updates(&link.id, link.chat.id.group(), link.update_override)
            {
                self.store.links[i].stop_updates();
            }
        }
    }

    fn save_link(
        &mut self,
        id: Identity,
        chat: Chat,
        input_after: i64,
        cursor: Cursor,
        update_override: Option<bool>,
        replace: Option<usize>,
    ) -> Result<()> {
        self.activation.check()?;
        if let Some(i) = replace {
            self.check_move(i, &id)?;
            let previous = self.store.links.remove(i);
            if previous.chat.id.thread().is_some() {
                self.store.remember_topic(previous);
            }
        }
        self.store
            .inactive_topics
            .retain(|old| old.chat.id != chat.id);
        self.store.links.push(Binding {
            draft: Draft::default(),
            update_override,
            access: Default::default(),
            batches: Vec::new(),
            key: Uuid::new_v4().to_string(),
            chat,
            input_after,
            id,
            cursor,
            paused: false,
            uncertain: false,
            missed_notice: None,
            sending: false,
            problem: None,
            polled: None,
            inbox: VecDeque::new(),
            posting: false,
            progress: None,
        });
        self.pin_access(self.store.links.len() - 1)?;
        self.persist()
    }

    fn persist(&mut self) -> Result<()> {
        if self.stopped {
            return Err(STATE);
        }
        self.retire_collections();
        self.store.prune_group_updates();
        let ok = serde_json::to_vec(&self.store).is_ok_and(|bytes| {
            bytes.len() <= MAX_STORE_BYTES && fsx::write_private_durable(&self.file, &bytes).is_ok()
        });
        if !ok {
            self.stopped = true;
            self.api = None;
            self.typing = None;
            return Err(STATE);
        }
        if self
            .voice_job
            .as_ref()
            .is_some_and(|job| !self.store.links.iter().any(|link| job.matches(link)))
        {
            self.voice_job = None;
        }
        if let Some(watch) = &self.typing {
            if !watch.update(&self.store.links) {
                self.typing = None;
            }
        }
        Ok(())
    }
}

impl<A: Messenger> Worker<A> {
    fn index(&self, s: &Selection) -> Option<usize> {
        self.store.index(s, self.host.machine(s).ok().as_deref())
    }

    fn view(&self, s: Option<&Selection>) -> View {
        let account = self.store.account.as_ref();
        let index = s.and_then(|s| self.index(s));
        let link = index.map(|i| &self.store.links[i]);
        let defaults = self.store.update_defaults.as_ref();
        let project = match link {
            Some(link) => self.host.project(&link.id),
            None => s
                .and_then(|s| self.host.pump.topic_context(&s.computer, &s.run))
                .map(|(id, name, _)| (id, name)),
        };
        let (inherited, custom) = self
            .store
            .inherited_updates(project.as_ref().map(|(id, _)| id.as_str()));
        let update_override = link.and_then(|l| l.update_override);
        let suggested = s.and_then(|s| self.suggestion(s, None).ok());
        let update_group = link
            .map(|l| l.chat.id.group())
            .or_else(|| suggested.as_ref().map(|(f, _)| f.group))
            .and_then(|id| self.store.group_updates.get(&id).copied());
        let mut v = View {
            profile: if s.is_none() && account.is_some() {
                self.profile_view()
            } else {
                None
            },
            collection_delay: self.store.collection_delay,
            access: None,
            voice: account
                .and_then(|a| a.voice.as_ref())
                .filter(|_| s.is_none())
                .map(|v| v.provider.clone()),
            voice_options: None,
            bindings: Vec::new(),
            scope: link.map(|l| l.chat.scope),
            forums: if s.is_none() {
                self.store.forums.iter().map(Into::into).collect()
            } else {
                Vec::new()
            },
            suggested: suggested.map(|(f, _)| f.into()),
            forum_project: None,
            bot: account.map(|a| a.bot.clone()),
            account: account.map(|a| a.key.clone()),
            chat: link.map(|l| l.chat.title.clone()),
            private_topic: link.is_some_and(|l| l.chat.id.private()),
            binding: link.map(|l| l.key.clone()),
            updates: update_override
                .or_else(|| link.and(update_group))
                .unwrap_or(inherited),
            update_group,
            group_rules: if s.is_none() {
                self.store.group_rules()
            } else {
                Vec::new()
            },
            update_defaults: (s.is_none() && account.is_some())
                .then(|| defaults.cloned().unwrap_or_default()),
            update_override,
            update_project: project.filter(|_| custom).map(|(_, label)| label),
            trusted_count: index.map(|i| self.store.trusted_count(i)),
            cleanup: self.store.cleanup.is_some(),
            paused: link.is_some_and(|l| l.paused),
            missed_notice: link.and_then(|l| l.missed_notice.clone()),
            // A previous launch failure must not block a fresh manual connection.
            export_notice: match (s, link, &self.auto_error) {
                (Some(selection), None, Some((Some(failed), reason))) if selection == failed => {
                    Some(*reason)
                }
                _ => None,
            },
            problem: self
                .fault
                .or(self.poll_error)
                .or_else(|| {
                    self.auto_error
                        .as_ref()
                        .filter(|_| s.is_none())
                        .map(|(_, reason)| *reason)
                })
                .or_else(|| {
                    if link.is_none() && account.is_some() {
                        return s.and_then(|selection| self.host.capture(selection).err());
                    }
                    link.and_then(|l| {
                        if l.paused {
                            Some("This connection is paused. Disconnect and pair again.")
                        } else if l.uncertain {
                            Some("Delivery is uncertain. Check both chats before resending.")
                        } else if s.is_some_and(|s| s.conversation != l.id.selection.conversation) {
                            Some("The conversation changed. Disconnect and pair again.")
                        } else {
                            l.problem.or_else(|| l.chat.topic.as_ref()?.problem())
                        }
                    })
                }),
            pending: None,
            candidate: None,
            expires_in_ms: None,
            group: None,
        };
        if let Some(p) = self.pending.as_ref().filter(|p| p.matches(s)) {
            v.pending = Some(p.ticket.clone());
            v.problem = p.problem.or(v.problem);
            v.expires_in_ms = Some(
                p.expires
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64,
            );
            match &p.pairing {
                Pairing::Owner { bot, candidate } => {
                    v.bot = Some(bot.clone());
                    v.candidate = candidate.clone();
                }
                Pairing::Forum { project, candidate } => {
                    v.forum_project = project.clone();
                    v.group = candidate.as_ref().map(|c| c.title.clone());
                }
                Pairing::Group { candidate, .. } => {
                    v.group = candidate.as_ref().map(|c| c.title.clone())
                }
            }
        }
        v
    }
}

impl<A, H> Worker<A, H> {
    fn polling(&self) -> bool {
        self.api.is_some()
            && (self.store.account.is_some()
                || self.picker.is_some()
                || self.pending.is_some()
                || !self.store.receipts.is_empty()
                || self.store.links.iter().any(|l| !l.paused))
    }

    // An idle worker has no next successful poll to clear a transient
    // error. Keep credential failures and the adapter's cooldown intact.
    fn clear_idle_poll_error(&mut self) {
        if !self.polling() {
            self.poll_error = None;
        }
    }

    fn cancel(&mut self) {
        self.pending = None;
        if self.store.account.is_none() {
            self.api = None;
            self.profile_step = None;
            self.store = Store {
                cleanup: self.store.cleanup.take(),
                ..Store::default()
            };
            self.fault = None;
        }
        self.clear_idle_poll_error();
    }
}

impl<A: Messenger> Worker<A> {
    fn begin(&mut self, bot: &Person, pairing: Pairing) -> Result<()> {
        let p = Pending::new(pairing);
        self.activation.check()?;
        A::pair(bot, &p.nonce, &p.pairing)?;
        self.pending = Some(p);
        Ok(())
    }

    fn confirm(&mut self, updates: Option<bool>) -> Result<()> {
        self.clean_credentials()?;
        match &self.pending.as_ref().ok_or(EXPIRED)?.pairing {
            Pairing::Owner {
                bot,
                candidate: Some(owner),
            } => {
                if self.store.account.is_some() {
                    return Err(STALE);
                }
                let bot = bot.clone();
                let owner = owner.clone();
                let key = Uuid::new_v4().to_string();
                let vault = entry::<A>(&key)?;
                self.store.cleanup = Some(key.clone());
                self.persist()?;
                let api = self.api.as_ref().ok_or(LOCKED)?;
                if let Err(e) = vault
                    .set_password(api.secret())
                    .map_err(|_| LOCKED)
                    .and_then(|_| api.allow_groups())
                {
                    self.cancel();
                    self.clean_credentials()?;
                    return Err(e);
                }
                self.store.cleanup = None;
                self.store.account = Some(Account {
                    key,
                    bot,
                    owner,
                    voice: None,
                });
                self.begin_profile(profile::Avatar::default())?;
            }
            Pairing::Forum {
                project,
                candidate: Some(chat),
            } => {
                self.validate_project(project.as_deref())?;
                self.configure_forum(project.clone(), chat.clone())?;
            }
            Pairing::Group {
                id,
                candidate: Some(chat),
            } => {
                self.attach(id.clone(), chat.clone(), updates)?;
            }
            _ => return Err(A::INCOMPLETE),
        }
        self.pending = None;
        self.clear_idle_poll_error();
        Ok(())
    }

    fn handle(&mut self, command: Command, s: Option<Selection>) -> Result<View> {
        if self.stopped {
            return Err(STATE);
        }
        let s = s.as_ref();
        let account = self.store.account.as_ref();
        match command {
            Command::SyncProfile { key, avatar } => {
                if s.is_some()
                    || account.is_none_or(|a| a.key != key)
                    || self.pending.is_some()
                    || self.profile_step.is_some()
                {
                    return Err(STALE);
                }
                self.begin_profile(avatar)?;
            }
            Command::CollectionDelay { key, delay } => {
                if s.is_some() || account.is_none_or(|a| a.key != key) {
                    return Err(STALE);
                }
                self.store.collection_delay = delay;
                self.persist()?;
            }
            Command::Access {
                key,
                project,
                action,
            } => {
                let target = if let Some(s) = s {
                    let i = self
                        .index(s)
                        .filter(|i| {
                            let l = &self.store.links[*i];
                            l.key == key
                                && l.id.selection.conversation == s.conversation
                                && project.is_none()
                        })
                        .ok_or(STALE)?;
                    self.pin_access(i)?;
                    access::Target::Session(i)
                } else {
                    self.validate_project(project.as_deref())?;
                    self.store.access_target(&key, project)?
                };
                let panel = self.access(target, action)?;
                let mut view = self.view(s);
                view.access = Some(panel);
                return Ok(view);
            }
            Command::Bindings => {
                return Ok(View {
                    bindings: self.store.links.iter().map(ChatBinding::from).collect(),
                    forums: self.store.forums.iter().map(Into::into).collect(),
                    ..View::default()
                });
            }
            Command::Status if s.is_none() && self.store.cleanup.is_some() => {
                self.fault = self.clean_credentials().err();
            }
            Command::Status => {}
            Command::Setup => A::setup()?,
            Command::Connect { token } => {
                if account.is_some() || s.is_some() {
                    return Err(STALE);
                }
                self.clean_credentials()?;
                self.cancel();
                let api = A::new(token)?;
                let bot = api.test(false)?;
                self.begin(
                    &bot,
                    Pairing::Owner {
                        bot: bot.clone(),
                        candidate: None,
                    },
                )?;
                self.api = Some(api);
            }
            Command::Test => {
                if self.api.is_none() {
                    self.unlock()?;
                }
                let me = self.api.as_ref().ok_or(A::MISSING)?.test(true)?;
                let a = self.store.account.as_mut().ok_or(A::MISSING)?;
                if a.bot.id != me.id {
                    return Err(STALE);
                }
                a.bot = me;
                self.fault = None;
                // Testing the bot does not establish that polling recovered.
                self.clear_idle_poll_error();
                self.persist()?;
            }
            Command::VoiceOptions { key, options } => {
                if account.is_none_or(|a| a.key != key) || s.is_some() {
                    return Err(STALE);
                }
                self.voice_options = options
                    .into_iter()
                    .map(|provider| voice::Consent {
                        key: Uuid::new_v4().to_string(),
                        provider,
                    })
                    .collect();
                let mut view = self.view(None);
                view.voice_options = Some(self.voice_options.clone());
                return Ok(view);
            }
            Command::Voice { key, choice } => {
                let account = self
                    .store
                    .account
                    .as_mut()
                    .filter(|a| a.key == key && s.is_none())
                    .ok_or(STALE)?;
                account.voice = choice
                    .map(|key| {
                        self.voice_options
                            .iter()
                            .find(|c| c.key == key)
                            .cloned()
                            .ok_or(STALE)
                    })
                    .transpose()?;
                self.voice_options.clear();
                self.voice_job = None;
                self.persist()?;
            }
            Command::Disconnect { key } => {
                if account.is_none_or(|a| a.key != key) || s.is_some() {
                    return Err(STALE);
                }
                self.voice_options.clear();
                for link in &self.store.links {
                    self.clear_cards(link);
                }
                self.picker = None;
                self.launches.clear();
                self.auto_error = None;
                self.store = Store {
                    cleanup: Some(key),
                    ..Store::default()
                };
                self.cancel();
                self.persist()?;
                self.clean_credentials()?;
            }
            Command::SelectForum { key, project } => {
                let a = account
                    .filter(|a| a.key == key && s.is_none())
                    .ok_or(STALE)?;
                if self.api.is_none() {
                    return Err(LOCKED);
                }
                self.validate_project(project.as_deref())?;
                self.begin(
                    &a.bot.clone(),
                    Pairing::Forum {
                        project,
                        candidate: None,
                    },
                )?;
            }
            Command::OpenForum { key } => {
                let forum = self
                    .store
                    .forums
                    .iter()
                    .find(|f| f.key == key && s.is_none() && account.is_some())
                    .ok_or(STALE)?;
                self.activation.check()?;
                A::open_forum(forum.group)?;
            }
            Command::RemoveForum { key } if s.is_none() => {
                let i = self
                    .store
                    .forums
                    .iter()
                    .position(|f| f.key == key)
                    .ok_or(STALE)?;
                let removed = self.store.forums.remove(i);
                self.discard_launches_for(removed.project.as_deref());
                self.prune_access();
                self.auto_error = None;
                self.persist()?;
            }
            Command::RemoveForum { .. } => return Err(STALE),
            Command::Automatic {
                key,
                project,
                enabled,
            } if s.is_none() => {
                self.set_automatic(&key, project.as_deref(), Some(enabled))?;
            }
            Command::InheritAutomatic { key, project } if s.is_none() => {
                self.set_automatic(&key, Some(&project), None)?;
            }
            Command::Automatic { .. } | Command::InheritAutomatic { .. } => return Err(STALE),
            Command::ForumUpdates { key, enabled } => {
                if s.is_some() || account.is_none() {
                    return Err(STALE);
                }
                let group = self
                    .store
                    .group_updates
                    .keys()
                    .find(|&&id| self.store.progress_group(id).is_some_and(|(k, _)| k == key))
                    .copied()
                    .ok_or(STALE)?;
                self.change_group_updates(group, enabled);
                self.persist()?;
            }
            Command::GroupProgress {
                key,
                separate_messages,
            } => {
                if s.is_some() || account.is_none_or(|a| a.key != key) {
                    return Err(STALE);
                }
                let defaults = self.store.update_defaults.get_or_insert_default();
                if defaults.separate_messages != separate_messages {
                    defaults.separate_messages = separate_messages;
                    for link in &mut self.store.links {
                        if !link.chat.id.private() {
                            link.stop_updates();
                        }
                    }
                    self.persist()?;
                }
            }
            Command::UpdateDefaults {
                key,
                project,
                enabled,
            } => {
                if s.is_some() || account.is_none_or(|a| a.key != key) {
                    return Err(STALE);
                }
                if enabled.is_some() {
                    self.validate_project(project.as_deref())?;
                }
                self.set_update_defaults(project, enabled)?;
            }
            Command::PrivateTopic { key, updates } => {
                self.export_private(s.ok_or(STALE)?, &key, None, updates, None)
                    .map_err(topics::TopicError::message)?;
            }
            Command::MoveTopic { key, destination } => {
                self.move_topic(s.ok_or(STALE)?, &key, &destination)?;
            }
            Command::Export { key, updates } => {
                self.export(s.ok_or(STALE)?, &key, None, updates)
                    .map_err(topics::TopicError::message)?;
            }
            Command::Updates { key, enabled } => {
                let s = s.ok_or(STALE)?;
                let i = self.index(s).ok_or(STALE)?;
                if enabled != Some(false)
                    && self.store.links[i].id.selection.conversation != s.conversation
                {
                    return Err(STALE);
                }
                self.set_updates(i, &key, enabled)?;
            }
            Command::Select { key } => {
                let s = s.ok_or(STALE)?;
                let a = account.ok_or(A::MISSING)?;
                if a.key != key {
                    return Err(STALE);
                }
                if self.index(s).is_some() {
                    return Err(LINKED);
                }
                if self.store.links.len() >= LIMIT {
                    return Err("Disconnect an external chat before adding another.");
                }
                if self.api.is_none() {
                    return Err(LOCKED);
                }
                let id = self.host.capture(s)?;
                let bot = a.bot.clone();
                self.begin(
                    &bot,
                    Pairing::Group {
                        id,
                        candidate: None,
                    },
                )?;
            }
            Command::Confirm { ref ticket, .. } | Command::Cancel { ref ticket } => {
                let p = self
                    .pending
                    .as_ref()
                    .filter(|p| &p.ticket == ticket && p.matches(s))
                    .ok_or(EXPIRED)?;
                if let Command::Confirm { updates, .. } = command {
                    if p.expires <= Instant::now() {
                        self.cancel();
                        return Err(EXPIRED);
                    }
                    self.confirm(updates)?;
                } else {
                    self.cancel();
                }
            }
            Command::Dismiss {
                ref key,
                ref notice,
            } => {
                let i = self.index(s.ok_or(STALE)?).ok_or(STALE)?;
                self.store.links[i].dismiss(key, notice)?;
                self.persist()?;
            }
            Command::Open { ref key } | Command::Unlink { ref key } => {
                let i = self
                    .index(s.ok_or(STALE)?)
                    .filter(|i| &self.store.links[*i].key == key)
                    .ok_or(STALE)?;
                if matches!(command, Command::Open { .. }) {
                    A::open_chat(&self.store.links[i].chat)?;
                } else {
                    let link = self.store.links.remove(i);
                    self.clear_cards(&link);
                    self.clear_idle_poll_error();
                    if link.chat.id.thread().is_some() {
                        self.store.remember_topic(link);
                        self.persist()?;
                        return Ok(self.view(s));
                    }
                    self.persist()?;
                    if self
                        .api
                        .as_ref()
                        .is_none_or(|api| api.leave(link.chat.id.group()).is_err())
                    {
                        return Err(A::LEAVE_FAILED);
                    }
                }
            }
        }
        Ok(self.view(s))
    }
}

type Request = (
    Command,
    Option<Selection>,
    tokio::sync::oneshot::Sender<Result<View>>,
);

// The data file is atomically replaced. Lock a stable sibling for the
// worker lifetime, including startup, credential cleanup and disconnect.
fn claim(path: &Path) -> Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|_| STATE)?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(STATE);
    }
    file.try_lock()
        .map_err(|_| "External Chat is active in another Zerus window.")?;
    Ok(file)
}

#[tauri::command]
pub async fn external_chat(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Messaging>,
    provider: String,
    command: Command,
    selection: Option<Selection>,
) -> std::result::Result<View, &'static str> {
    if window.label() != crate::MAIN_WINDOW {
        return Err(UNAVAILABLE);
    }
    let mut command = command;
    if let Command::VoiceOptions { key, options } = &mut command {
        // Discovery can reach verified peers. Never hold the bot poller
        // while waiting for them or accept a renderer-supplied profile.
        static DISCOVERY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let _permit = DISCOVERY.try_acquire().map_err(|_| UNAVAILABLE)?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        state.request(&provider, (Command::Status, None, tx))?;
        let current = rx.await.map_err(|_| UNAVAILABLE)??;
        if selection.is_some() || current.account.as_ref() != Some(key) {
            return Err(STALE);
        }
        *options = tokio::task::spawn_blocking(|| {
            transcription::providers(&zerus_client_core::default_hgs())
        })
        .await
        .map_err(|_| UNAVAILABLE)?
        .map_err(|_| voice::FAILED)?;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    state.request(&provider, (command, selection, tx))?;
    rx.await.map_err(|_| UNAVAILABLE)?
}
