//! A forum is a destination for future exports. A live binding pins a single
//! thread. Changes to project membership or defaults never redirect a live feed.
use super::*;
use std::collections::BTreeMap;

pub(super) type TopicResult = std::result::Result<(), TopicError>;

#[derive(Debug, PartialEq)]
pub(super) enum TopicError {
    Retry(&'static str, Duration),
    Stop(&'static str),
}

// All errors are terminal by default, including every failure at or after
// create_topic. Only explicitly read-only probes may opt into retry.
impl From<&'static str> for TopicError {
    fn from(reason: &'static str) -> Self {
        Self::Stop(reason)
    }
}

impl TopicError {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Retry(msg, _) | Self::Stop(msg) => msg,
        }
    }

    fn inspect(msg: &'static str) -> Self {
        match msg {
            activity::OFFLINE => Self::Retry(msg, Duration::ZERO),
            _ => Self::Stop(msg),
        }
    }
}

// Preserve the v1 integer and inbox key for direct groups. Older builds must
// reject topic records instead of accidentally publishing them to General.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Address {
    Group(i64),
    Topic { group: i64, thread: i64 },
    // Private topics never use group access lists or a group's General route.
    Private { owner: i64, thread: i64 },
}

impl Address {
    pub fn private(self) -> bool {
        matches!(self, Self::Private { .. })
    }
    pub fn group(self) -> i64 {
        match self {
            Self::Group(id) | Self::Topic { group: id, .. } | Self::Private { owner: id, .. } => id,
        }
    }
    pub fn thread(self) -> Option<i64> {
        match self {
            // Zero represents the private bot menu only. valid_topics
            // rejects it as a persistent session or input destination.
            Self::Group(_) | Self::Private { thread: 0, .. } => None,
            Self::Topic { thread, .. } | Self::Private { thread, .. } => Some(thread),
        }
    }
    pub fn conflicts(self, other: Self) -> bool {
        self.group() == other.group()
            && (self == other || self.thread().is_none() || other.thread().is_none())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Scope {
    #[default]
    Session,
    Project,
    Global,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Forum {
    #[serde(default)]
    pub access: access::ForumAccess,
    pub key: String,
    pub group: i64,
    pub title: String,
    pub project: Option<String>,
    #[serde(default)]
    pub automatic_since: Option<i64>,
    // Shared groups only. A missing entry inherits the default, null is
    // explicitly manual, and a timestamp opts in from that launch time.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, Option<i64>>,
}

#[derive(Serialize)]
pub(super) struct ForumView {
    access_count: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    access_projects: BTreeMap<String, usize>,
    key: String,
    title: String,
    project: Option<String>,
    automatic: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    overrides: BTreeMap<String, bool>,
}

impl From<&Forum> for ForumView {
    fn from(f: &Forum) -> Self {
        Self {
            access_count: 1 + f.access.members.len(),
            access_projects: f
                .access
                .projects
                .iter()
                .map(|(id, members)| (id.clone(), members.len() + 1))
                .collect(),
            key: f.key.clone(),
            title: f.title.clone(),
            project: f.project.clone(),
            automatic: f.automatic_since.is_some(),
            overrides: f
                .overrides
                .iter()
                .map(|(id, since)| (id.clone(), since.is_some()))
                .collect(),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Inactive {
    id: Identity,
    pub chat: Chat,
}

impl Inactive {
    fn matches(&self, id: &Identity) -> bool {
        self.id.machine == id.machine
            && self.id.selection.session == id.selection.session
            && self.id.selection.conversation == id.selection.conversation
    }
}

impl Store {
    pub(super) fn valid_topics(&self) -> bool {
        self.forums.len() <= LIMIT
            && self.inactive_topics.len() <= LIMIT
            && (self.account.is_some()
                || (self.links.is_empty()
                    && self.forums.is_empty()
                    && self.inactive_topics.is_empty()))
            && (self.automatic_since.is_none() || !self.forums.is_empty())
            && self.forums.iter().enumerate().all(|(i, f)| {
                f.group < 0
                    && !f.key.is_empty()
                    && f.overrides.len() <= LIMIT
                    && (f.overrides.is_empty() || f.project.is_none())
                    && f.overrides.keys().all(|id| !id.is_empty())
                    && !self.forums[..i]
                        .iter()
                        .any(|g| g.key == f.key || f.project == g.project)
            })
            && self
                .links
                .iter()
                .map(|l| &l.chat)
                .chain(self.inactive_topics.iter().map(|l| &l.chat))
                .all(|chat| match chat.id {
                    Address::Group(id) => {
                        id < 0
                            && chat.scope == Scope::Session
                            && !self.forums.iter().any(|f| f.group == id)
                    }
                    Address::Private { owner, thread } => {
                        owner > 0
                            && thread > 1
                            && chat.scope == Scope::Session
                            && chat.topic.is_some()
                            && self.account.as_ref().is_some_and(|a| a.owner.id == owner)
                    }
                    Address::Topic { group, thread } => {
                        group < 0 && thread > 1 && chat.large && chat.scope != Scope::Session
                    }
                })
    }

    pub(super) fn forum(&self, project: &str) -> Option<&Forum> {
        self.forums
            .iter()
            .find(|f| f.project.as_deref() == Some(project))
            .or_else(|| self.forums.iter().find(|f| f.project.is_none()))
    }

    fn automatic_for(&self, launch: &Launch) -> bool {
        if let Some(key) = &launch.private_account {
            return self.account.as_ref().is_some_and(|a| a.key == *key);
        }
        self.forum(&launch.project)
            .and_then(|f| {
                f.overrides
                    .get(&launch.project)
                    .copied()
                    .unwrap_or(f.automatic_since)
            })
            .is_some_and(|since| launch.created >= since)
    }

    pub(super) fn remember_topic(&mut self, link: Binding) {
        // Keep the address and title state, never the inbox or an interrupted delivery.
        if self.inactive_topics.len() >= LIMIT {
            self.inactive_topics.pop_front();
        }
        self.inactive_topics.push_back(Inactive {
            id: link.id,
            chat: link.chat,
        });
    }
}

pub(super) enum TopicEdit {
    Confirmed,
    RetryAfter(i64),
    Unconfirmed,
}

// Keep the original shared-group prefix even if the session later moves.
// Never expose another project's name to an existing group.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct TopicTitle {
    project: Option<String>,
    pub(super) name: String,
    #[serde(default)]
    unconfirmed: bool,
    #[serde(default)]
    retry_at: i64,
}

impl TopicTitle {
    pub(super) fn new(project: Option<&str>, session: &str) -> Self {
        Self {
            project: project.map(|p| topic_name(None, p)),
            name: topic_name(project, session),
            unconfirmed: false,
            retry_at: 0,
        }
    }

    // The usual idle check should not format or allocate a new name.
    // Normalize and apply Telegram's length limit only on a mismatch.
    pub(super) fn renamed(&self, title: &str) -> Option<String> {
        let session = match &self.project {
            Some(project) => self
                .name
                .strip_prefix(project)
                .and_then(|s| s.strip_prefix(": ")),
            None => Some(self.name.as_str()),
        };
        if session == Some(title) {
            return None;
        }
        let name = topic_name(self.project.as_deref(), title);
        (name != self.name).then_some(name)
    }

    pub(super) fn problem(&self) -> Option<&'static str> {
        self.unconfirmed
            .then_some("Could not confirm the topic rename. Check the title in Telegram.")
    }
}

pub(super) fn topic_name(project: Option<&str>, session: &str) -> String {
    let clean = |name: &str| name.split_whitespace().collect::<Vec<_>>().join(" ");
    let session = clean(session);
    match project {
        Some(project) => {
            let project = clean(project);
            // Leave room for both names under Telegram's 128-character limit.
            let n = project
                .chars()
                .count()
                .min(126 - session.chars().count().min(63));
            format!(
                "{}: {}",
                project.chars().take(n).collect::<String>(),
                session.chars().take(126 - n).collect::<String>()
            )
        }
        None => session.chars().take(128).collect(),
    }
}

pub(super) struct Destination {
    peer: i64,
    label: String,
    scope: Scope,
}

impl Destination {
    pub(super) fn private(account: &Account) -> Self {
        Self {
            peer: account.owner.id,
            label: format!("@{}", account.bot.name),
            scope: Scope::Session,
        }
    }
}

impl From<&Forum> for Destination {
    fn from(f: &Forum) -> Self {
        Self {
            peer: f.group,
            label: f.title.clone(),
            scope: f.scope(),
        }
    }
}

impl<A: Adapter, H: Sessions> Worker<A, H> {
    /// Consume one rotation slot only when recording a baseline or editing a topic.
    pub(super) fn sync_topic_title(&mut self, i: usize, title: &str, now: i64) -> Result<bool> {
        let link = &mut self.store.links[i];
        let group = link.chat.id.group();
        let Some(thread) = link.chat.id.thread() else {
            return Ok(false);
        };
        if title.trim().is_empty() {
            return Ok(false);
        }
        let Some(topic) = &mut link.chat.topic else {
            // Older versions only saved the group name. Do not overwrite
            // hand-edited Telegram titles when upgrading.
            let prefix = match link.chat.scope {
                Scope::Global => {
                    let Some((_, project)) = self.host.project(&link.id) else {
                        return Ok(false);
                    };
                    Some(project)
                }
                Scope::Project => None,
                Scope::Session => return Ok(false),
            };
            link.chat.topic = Some(TopicTitle::new(prefix.as_deref(), title));
            self.persist()?;
            return Ok(true);
        };
        if topic.retry_at > now {
            return Ok(false);
        }
        let Some(name) = topic.renamed(title) else {
            return Ok(false);
        };
        // Journal the intended name before crossing the network. A lost
        // response must not trigger another edit or block message delivery.
        let previous = topic.clone();
        topic.name.clone_from(&name);
        topic.unconfirmed = true;
        topic.retry_at = 0;
        self.persist()?;
        self.activation.check()?;
        let result = self
            .api
            .as_ref()
            .ok_or(LOCKED)?
            .edit_topic(group, thread, &name);
        let topic = self.store.links[i].chat.topic.as_mut().ok_or(STATE)?;
        match result {
            TopicEdit::Confirmed => topic.unconfirmed = false,
            TopicEdit::RetryAfter(delay) => {
                *topic = previous;
                topic.retry_at = delivery::retry_deadline(chrono::Utc::now(), delay);
            }
            TopicEdit::Unconfirmed => return Ok(true),
        }
        self.persist()?;
        Ok(true)
    }

    // A changed destination invalidates only its own pending launches.
    pub(super) fn discard_launches_for(&mut self, project: Option<&str>) {
        self.launches.retain(|l| {
            l.private_account.is_some()
                || match project {
                    Some(id) => l.project != id,
                    None => self
                        .store
                        .forum(&l.project)
                        .is_some_and(|f| f.project.is_some()),
                }
        });
    }

    pub(super) fn configure_forum(&mut self, project: Option<String>, chat: Chat) -> Result<()> {
        let group = chat.id.group();
        if self
            .store
            .links
            .iter()
            .any(|l| l.chat.id == Address::Group(group))
        {
            return Err(LINKED);
        }
        if self.store.forums.len() >= LIMIT
            && !self.store.forums.iter().any(|f| f.project == project)
        {
            return Err("Remove a topic group before adding another.");
        }
        self.activation.check()?;
        self.api
            .as_ref()
            .ok_or(LOCKED)?
            .check_forum(group)
            .map_err(TopicError::message)?;
        self.activation.check()?;
        self.discard_launches_for(project.as_deref());
        let previous = self
            .store
            .forums
            .iter()
            .position(|f| f.project == project)
            .map(|i| self.store.forums.remove(i));
        self.store.forums.push(Forum {
            access: Default::default(),
            key: Uuid::new_v4().to_string(),
            project,
            group,
            title: chat.title,
            automatic_since: previous.as_ref().and_then(|f| f.automatic_since),
            overrides: previous.map(|f| f.overrides).unwrap_or_default(),
        });
        self.auto_error = None;
        self.prune_access();
        self.persist()
    }

    pub(super) fn attach_topic(
        &mut self,
        id: Identity,
        forum: &Forum,
        title: TopicTitle,
        launch: Option<&Launch>,
        updates: Option<bool>,
    ) -> TopicResult {
        self.attach_destination(id, forum.into(), title, launch, updates, None)
    }

    // Only switch between turns. A partial reply, active collector, in-flight
    // input or unknown outcome still belongs to the old audience.
    pub(super) fn check_move(&self, i: usize, id: &Identity) -> Result<()> {
        const BUSY: &str =
            "Finish the current turn and check pending deliveries before moving this chat.";
        let link = self.store.links.get(i).ok_or(STALE)?;
        if link.id != *id || link.paused {
            return Err(STALE);
        }
        let busy = || {
            self.host
                .stamp(id)
                .map(|s| s.working || s.needs_action || !s.current_run)
        };
        if link.uncertain
            || link.sending
            || link.posting
            || link.missed_notice.is_some()
            || !link.inbox.is_empty()
            || !link.batches.is_empty()
            || link.progress.is_some()
            || busy()?
        {
            return Err(BUSY);
        }
        let page = self.host.read(id, link.cursor.seq, true)?;
        if page.run != id.selection.run
            || page.more_journal
            || page.outgoing(&mut link.cursor.clone(), None)?.is_some()
            || busy()?
        {
            return Err(BUSY);
        }
        self.activation.check()
    }

    pub(super) fn attach_destination(
        &mut self,
        id: Identity,
        destination: Destination,
        title: TopicTitle,
        launch: Option<&Launch>,
        updates: Option<bool>,
        replace: Option<usize>,
    ) -> TopicResult {
        let Destination { peer, label, scope } = destination;
        if peer == 0
            || (peer > 0
                && (scope != Scope::Session
                    || self
                        .store
                        .account
                        .as_ref()
                        .is_none_or(|a| a.owner.id != peer)))
        {
            return Err(STALE.into());
        }
        if self.store.index(&id.selection, Some(&id.machine)) != replace
            || self
                .store
                .links
                .iter()
                .any(|l| l.chat.id == Address::Group(peer))
        {
            return Err(LINKED.into());
        }
        if self.store.links.len() >= LIMIT && replace.is_none() {
            return Err("Disconnect an external chat before adding another.".into());
        }
        let api = self.api.as_ref().ok_or(LOCKED)?;
        self.activation.check()?;
        api.check_forum(peer)?;
        self.activation.check()?;
        if let Some(i) = self
            .store
            .inactive_topics
            .iter()
            .position(|old| old.matches(&id) && old.chat.id.group() == peer)
        {
            let mut chat = self.store.inactive_topics[i].chat.clone();
            if let Some(old) = &mut chat.topic {
                old.project = title.project;
            } else {
                chat.topic = Some(title);
            }
            chat.scope = scope;
            chat.title = label;
            // The thread already exists. Fence both directions just like a
            // direct pair so messages sent while disabled cannot leak through.
            return self
                .attach_existing(id, chat, updates, replace)
                .map_err(Into::into);
        }
        let enabled = self.resolve_updates(&id, peer, updates);
        let page = self
            .host
            .read(&id, 0, enabled)
            .map_err(TopicError::inspect)?;
        if page.run != id.selection.run {
            return Err(STALE.into());
        }
        // Fresh desktop launches can already have an initial prompt. Existing
        // sessions start at the current end of their public Activity.
        let cursor = if let Some(l) = launch {
            // Catalog membership can change while the provider and Activity
            // are being read, even when both projects share a forum.
            if id.launch.as_ref() != Some(&l.launch)
                || self.host.project(&id).is_none_or(|(p, _)| p != l.project)
                || Instant::now() >= l.expires
            {
                return Err(STALE.into());
            }
            let mut cursor = Cursor::default();
            if enabled {
                page.start_updates(&mut cursor);
            }
            cursor
        } else {
            page.link_cursor(enabled)
        };
        self.activation.check()?;
        let thread = api.create_topic(peer, &title.name)?;
        let address = if peer > 0 {
            Address::Private {
                owner: peer,
                thread,
            }
        } else {
            Address::Topic {
                group: peer,
                thread,
            }
        };
        if self
            .store
            .links
            .iter()
            .any(|l| l.chat.id.conflicts(address))
            || self
                .store
                .inactive_topics
                .iter()
                .any(|l| l.chat.id == address)
        {
            return Err(LINKED.into());
        }
        // Telegram assigns the topic's service message ID as the thread
        // root. No earlier input can belong to a newly-created thread.
        let chat = Chat {
            id: address,
            scope,
            topic: Some(title),
            large: peer < 0,
            title: label,
            message: thread,
        };
        self.save_link(id, chat, thread, cursor, updates, replace)
            .map_err(Into::into)
    }
}

impl Forum {
    pub(super) fn scope(&self) -> Scope {
        if self.project.is_some() {
            Scope::Project
        } else {
            Scope::Global
        }
    }
}

impl<A: Messenger> Worker<A> {
    pub(super) fn set_automatic(
        &mut self,
        key: &str,
        project: Option<&str>,
        enabled: Option<bool>,
    ) -> Result<()> {
        // Bind to the exact group shown in Settings. A stale shared-group
        // action must not configure a newly linked project group.
        if let Some(id) = project {
            if self.store.forum(id).is_none_or(|f| f.key != key) {
                return Err(STALE);
            }
            if enabled.is_some() {
                self.validate_project(Some(id))?;
            }
        }
        let forum = self
            .store
            .forums
            .iter_mut()
            .find(|f| f.key == key)
            .ok_or(STALE)?;
        let now = || chrono::Utc::now().timestamp();
        if forum.project.as_deref() == project {
            forum.automatic_since = enabled.ok_or(STALE)?.then(now);
        } else {
            let id = project.ok_or(STALE)?;
            if let Some(enabled) = enabled {
                if forum.overrides.len() >= LIMIT && !forum.overrides.contains_key(id) {
                    return Err("Remove an automatic export exception before adding another.");
                }
                forum.overrides.insert(id.to_owned(), enabled.then(now));
            } else {
                forum.overrides.remove(id).ok_or(STALE)?;
            }
        }
        self.launches.retain(|l| self.store.automatic_for(l));
        self.auto_error = None;
        self.persist()
    }

    pub(super) fn validate_project(&self, project: Option<&str>) -> Result<()> {
        if project.is_some_and(|p| self.host.pump.project_name(p).is_none()) {
            return Err(STALE);
        }
        Ok(())
    }

    pub(super) fn suggestion(
        &self,
        s: &Selection,
        launch_project: Option<&str>,
    ) -> Result<(&Forum, TopicTitle)> {
        let (project, label, title) = self
            .host
            .pump
            .topic_context(&s.computer, &s.run)
            .ok_or(STALE)?;
        // Two projects can share the same forum key but differ in consent.
        if launch_project.is_some_and(|id| id != project) {
            return Err(STALE);
        }
        let forum = self.store.forum(&project).ok_or(STALE)?;
        Ok((
            forum,
            TopicTitle::new(forum.project.is_none().then_some(&label), &title),
        ))
    }

    pub(super) fn export_private(
        &mut self,
        s: &Selection,
        key: &str,
        launch: Option<&Launch>,
        updates: Option<bool>,
        replace: Option<usize>,
    ) -> TopicResult {
        let account = self
            .store
            .account
            .as_ref()
            .filter(|a| a.key == key)
            .ok_or(STALE)?;
        let destination = Destination::private(account);
        let id = self.host.capture(s).map_err(TopicError::inspect)?;
        if launch.is_some_and(|l| {
            id.launch.as_ref() != Some(&l.launch) || l.retry.as_ref().is_some_and(|r| r.id != id)
        }) {
            return Err(STALE.into());
        }
        let row = self.host.current(&id).map_err(TopicError::inspect)?;
        let project = self.host.project(&id);
        let title = TopicTitle::new(
            project.as_ref().map(|(_, label)| label.as_str()),
            &row.title,
        );
        if row.title.trim().is_empty() || destination.peer <= 0 {
            return Err(STALE.into());
        }
        self.attach_destination(id, destination, title, launch, updates, replace)?;
        self.auto_error = None;
        Ok(())
    }

    pub(super) fn move_topic(&mut self, s: &Selection, key: &str, destination: &str) -> Result<()> {
        let i = self
            .index(s)
            .filter(|i| self.store.links[*i].key == key)
            .ok_or(STALE)?;
        let id = self.host.capture(s)?;
        self.check_move(i, &id)?;
        let link = &self.store.links[i];
        let updates = link.update_override;
        if link.chat.id.private() {
            let (forum, title) = self.suggestion(s, None)?;
            if forum.key != destination || title.name.trim().is_empty() {
                return Err(STALE);
            }
            self.attach_destination(id, forum.into(), title, None, updates, Some(i))
        } else {
            self.export_private(s, destination, None, updates, Some(i))
        }
        .map_err(TopicError::message)
    }

    pub(super) fn export(
        &mut self,
        s: &Selection,
        key: &str,
        launch: Option<&Launch>,
        updates: Option<bool>,
    ) -> TopicResult {
        let id = self.host.capture(s).map_err(TopicError::inspect)?;
        if let Some(l) = launch {
            if id.launch.as_ref() != Some(&l.launch) || l.retry.as_ref().is_some_and(|r| r.id != id)
            {
                return Err(STALE.into());
            }
        }
        let (forum, title) = self.suggestion(s, launch.map(|l| l.project.as_str()))?;
        if forum.key != key || title.name.trim().is_empty() {
            return Err(STALE.into());
        }
        let forum = forum.clone();
        self.attach_topic(id, &forum, title, launch, updates)?;
        self.auto_error = None;
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct Launch {
    pub private_account: Option<String>,
    pub changed: std::sync::Arc<dyn Fn() + Send + Sync>,
    pub computer: String,
    pub launch: String,
    pub project: String,
    pub created: i64,
    pub retry: Option<Box<Retry>>,
    pub expires: Instant,
}

#[derive(Clone)]
pub(super) struct Retry {
    id: Identity,
    at: Instant,
    delay: Duration,
}

impl Launch {
    pub(super) fn defer(&mut self, id: Identity, floor: Duration, now: Instant) -> bool {
        let delay = self
            .retry
            .as_ref()
            .map_or(Duration::from_secs(2), |r| r.delay.saturating_mul(2))
            .min(Duration::from_secs(30))
            .max(floor);
        let Some(at) = now.checked_add(delay).filter(|at| *at < self.expires) else {
            return false;
        };
        self.retry = Some(Box::new(Retry { id, at, delay }));
        true
    }
}

impl<A: Messenger> Worker<A> {
    pub(super) fn enqueue(&mut self, launch: Launch) {
        if self.store.automatic_for(&launch)
            && !self.launches.iter().any(|l| l.launch == launch.launch)
        {
            if self.launches.len() < LIMIT {
                self.launches.push_back(launch);
            } else {
                self.auto_error = Some((
                    None,
                    "Automatic export is busy. Add the session to export manually.",
                ));
                (launch.changed)();
            }
        }
    }

    // Only the native creation coordinator can enqueue a fresh launch. A
    // reconnect, a catalog refresh or an old run never triggers enrollment.
    pub(super) fn advance_launch(&mut self) {
        let Some(mut launch) = self.launches.pop_front() else {
            return;
        };
        if !self.store.automatic_for(&launch) {
            return;
        }
        if Instant::now() >= launch.expires {
            eprintln!("{}: automatic export expired before topic creation", A::ID);
            let failed = launch.retry.map(|r| r.id.selection);
            self.auto_error = Some((
                failed,
                "Session setup timed out. Add the session to export manually.",
            ));
            (launch.changed)();
            return;
        }
        if launch.retry.as_ref().is_some_and(|r| Instant::now() < r.at) {
            self.launches.push_back(launch);
            return;
        }
        let Some(id) = self.launched_session(&launch) else {
            self.launches.push_back(launch);
            return;
        };
        let s = &id.selection;
        if self.index(s).is_some()
            || self
                .store
                .inactive_topics
                .iter()
                .any(|old| old.id.launch.as_ref() == Some(&launch.launch))
            || self.pending.as_ref().is_some_and(|p| p.matches(Some(s)))
        {
            return;
        }
        let result = if let Some(key) = &launch.private_account {
            self.export_private(s, key, Some(&launch), None, None)
        } else {
            let Some(forum) = self.store.forum(&launch.project) else {
                return;
            };
            let key = forum.key.clone();
            self.export(s, &key, Some(&launch), None)
        };
        if let Err(e) = result {
            if let TopicError::Retry(_, delay) = e {
                if launch.defer(id.clone(), delay, Instant::now()) {
                    eprintln!("{}: automatic export deferred after a read failure", A::ID);
                    self.launches.push_back(launch);
                    return;
                }
            }
            let reason = e.message();
            eprintln!("{}: automatic export stopped: {reason}", A::ID);
            self.auto_error = Some((Some(id.selection), reason));
        }
        (launch.changed)();
    }

    pub(super) fn launched_session(&self, l: &Launch) -> Option<Identity> {
        let row = self.host.pump.row_for_launch(&l.computer, &l.launch)?;
        let run = row.run_id?;
        let (project, _, title) = self.host.pump.topic_context(&l.computer, &run)?;
        if row.launch_id.as_ref() != Some(&l.launch)
            || project != l.project
            || title.trim().is_empty()
        {
            return None;
        }
        let selection = Selection {
            computer: l.computer.clone(),
            session: row.session_id?,
            run,
            conversation: row.conversation_id?,
        };
        self.host.capture(&selection).ok()
    }
}
