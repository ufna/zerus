//! A collection is a per-sender draft inside one binding. Each caption, file
//! reference and voice reservation remains in the encrypted inbox. A random
//! ticket authenticates membership and identifies the single Telegram card.
mod cards;
mod prepare;
use super::*;
use crate::native_text::render;
pub(super) use prepare::{Prepared, Transfers};
use zerus_client_core::{attachments::MAX_ATTACHMENTS, text};

pub(super) fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delay {
    Five,
    #[default]
    Ten,
    Thirty,
    Manual,
}

impl Delay {
    fn seconds(self) -> Option<i64> {
        match self {
            Self::Five => Some(5),
            Self::Ten => Some(10),
            Self::Thirty => Some(30),
            Self::Manual => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Hold,
    Send,
    Cancel,
    Retry,
}

#[derive(Clone)]
pub(super) struct Control {
    pub chat: Address,
    pub actor: i64,
    pub action: Action,
    pub bot: Option<String>,
    pub message: i64,
    pub date: i64,
    // Telegram query ID, ticket and author of the card.
    pub callback: Option<(String, String, i64)>,
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Card {
    pub link: Option<crate::session_link::SessionLink>,
    pub reply_to: Option<i64>,
    pub text: String,
    pub buttons: Vec<Vec<(String, String)>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Phase {
    Timed(i64),
    Held,
    Ready,
    Retry,
    Overflow(i64),
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Batch {
    pub id: String,
    anchor: i64,
    pub grant: Option<String>,
    pub phase: Phase,
    resume: Option<Phase>,
    #[serde(skip)]
    warmed: bool,
    delay: Delay,
    pub card: Option<i64>,
    attempted: bool,
    last_date: i64,
    album: Option<String>,
    pub count: usize,
    photos: usize,
    single_photo: bool,
    files: usize,
    voices: usize,
    #[serde(skip)]
    shown: Option<Card>,
    #[serde(skip)]
    next_edit: i64,
    #[serde(skip)]
    pub unavailable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_run: Option<String>,
    #[serde(skip)]
    pub check_after: Option<Instant>,
}

impl Batch {
    fn new(grant: Option<String>, delay: Delay, anchor: i64) -> Self {
        Self {
            id: Uuid::new_v4().simple().to_string(),
            grant,
            anchor,
            phase: Phase::Held,
            resume: None,
            warmed: false,
            delay,
            card: None,
            attempted: false,
            last_date: 0,
            album: None,
            count: 0,
            single_photo: false,
            photos: 0,
            files: 0,
            voices: 0,
            shown: None,
            next_edit: 0,
            unavailable: false,
            waiting_run: None,
            check_after: None,
        }
    }
    pub(super) fn needs_preparation(&self) -> bool {
        self.open() && !self.warmed && (self.photos + self.files + self.voices) > 0
    }

    fn open(&self) -> bool {
        matches!(self.phase, Phase::Held | Phase::Timed(_))
    }
    fn seconds(&self) -> Option<i64> {
        self.delay.seconds().map(|delay| {
            if self.count == 1 && self.photos == 1 && self.album.is_none() && self.single_photo {
                3
            } else {
                delay
            }
        })
    }
    #[cfg(all(test, unix))]
    pub(super) fn expire(&mut self) {
        self.phase = Phase::Timed(0);
    }
    fn reset(&mut self) {
        if let Some(delay) = self.seconds() {
            self.phase = Phase::Timed(now() + delay * 1000)
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
pub(super) enum ResultKind {
    Accepted,
    Cancelled,
    Unknown,
    Refused,
    RunChanged,
    TooLarge,
    Voice,
}

// Keep the durable result compatible with older clients. This optional
// explanation is display-only, never authorization to replay a request.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Refusal {
    Terminal,
    Attention,
    Busy,
    #[serde(other)]
    Other,
}

impl Refusal {
    pub(super) fn from_failure(detail: &str) -> Self {
        // Older CLIs return stderr. Never forward a path, terminal row,
        // provider output or other arbitrary text to a shared chat.
        let reason = detail.trim().strip_prefix("hgs: ").unwrap_or(detail.trim());
        let reason = reason
            .strip_prefix("Message was not sent: ")
            .unwrap_or(reason);
        if reason.starts_with("terminal has a draft, dialog, or unrecognized prompt")
            || reason.starts_with("the terminal kept redrawing")
            || reason.starts_with("agent busy: terminal queue prompt")
        {
            Self::Terminal
        } else if reason.starts_with("agent busy") || reason.starts_with("agent is busy") {
            Self::Busy
        } else if reason.starts_with("agent is waiting for input, approval")
            || ["Codex", "Claude", "Kimi"].iter().any(|name| {
                reason
                    .strip_prefix(name)
                    .is_some_and(|s| s.starts_with(" is waiting for "))
            })
        {
            Self::Attention
        } else {
            Self::Other
        }
    }

    pub(super) fn source(self) -> &'static str {
        match self {
            Self::Terminal => zerus_client_core::source!("Message not sent. Zerus could not verify an empty input line. Open Terminal, check for a draft or dialog, then resend here."),
            Self::Attention => zerus_client_core::source!("Message not sent. Answer the pending request in Zerus, then resend here."),
            Self::Busy => zerus_client_core::source!("Message not sent. The agent is busy. Resend when it is ready."),
            Self::Other => zerus_client_core::source!("Zerus declined the message. Open the session and check Activity and Terminal before resending."),
        }
    }

    pub(super) fn label(self) -> String {
        render(&zerus_client_core::text::Text::new(self.source()))
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Receipt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refusal: Option<Refusal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binding: Option<String>,
    chat: Address,
    pub card: i64,
    pub result: ResultKind,
    pub delete_at: Option<i64>,
    #[serde(default)]
    attempts: u8,
    #[serde(default)]
    retry_at: i64,
}

impl Binding {
    pub(super) fn overflow(&mut self, j: usize) {
        let b = &mut self.batches[j];
        self.inbox.retain(|p| p.batch.as_ref() != Some(&b.id));
        b.phase = Phase::Overflow(now() + 30000);
        b.count = 0;
        b.next_edit = 0;
    }
}

impl Store {
    pub(super) fn valid_collections(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        self.receipts.len() <= MAX_INBOX
            && self.links.iter().all(|l| {
                l.batches.len() <= LIMIT
                    && l.batches.iter().all(|b| {
                        b.id.len() == 32
                            && b.id.bytes().all(|v| v.is_ascii_hexdigit())
                            && ids.insert(&b.id)
                            && b.count <= MAX_INBOX
                            && b.count
                                == l.inbox
                                    .iter()
                                    .filter(|p| p.batch.as_ref() == Some(&b.id))
                                    .count()
                            && (matches!(b.phase, Phase::Overflow(_))
                                || b.photos.saturating_add(b.files).saturating_add(b.voices)
                                    <= b.count)
                    })
                    && l.inbox.iter().all(|p| {
                        p.batch.as_ref().is_none_or(|id| {
                            l.batches.iter().any(|b| &b.id == id && b.grant == p.grant)
                        })
                    })
            })
    }

    pub(super) fn take_receipt(&mut self, chat: Address, card: i64) -> Result<()> {
        let i = self
            .receipts
            .iter()
            .position(|r| r.chat == chat && r.card == card)
            .ok_or(STATE)?;
        self.receipts.remove(i);
        Ok(())
    }

    pub(super) fn receipt(&mut self, chat: Address, card: Option<i64>, result: ResultKind) {
        self.receipt_with_reason(chat, card, result, None)
    }

    pub(super) fn receipt_with_reason(
        &mut self,
        chat: Address,
        card: Option<i64>,
        result: ResultKind,
        refusal: Option<Refusal>,
    ) {
        let Some(card) = card else { return };
        if self.receipts.len() >= MAX_INBOX {
            self.receipts.pop_front();
        }
        let binding = self
            .links
            .iter()
            .find(|l| l.chat.id == chat)
            .map(|l| l.key.clone());
        self.receipts.push_back(Receipt {
            refusal,
            binding,
            chat,
            card,
            result,
            delete_at: None,
            attempts: 0,
            retry_at: 0,
        });
    }
    pub(super) fn discard_batch(&mut self, i: usize, id: &str, result: ResultKind) {
        let link = &mut self.links[i];
        if let Some(j) = link.batches.iter().position(|b| b.id == id) {
            let batch = link.batches.remove(j);
            link.inbox.retain(|p| p.batch.as_deref() != Some(id));
            let chat = link.chat.id;
            self.receipt(chat, batch.card, result);
        }
    }
}

pub(super) struct Message {
    pub message: i64,
    pub date: i64,
    pub album: Option<String>,
    pub photo: bool,
    pub forwarded: bool,
    pub header: String,
    pub grant: Option<String>,
    pub text: String,
    pub file: Option<RemoteFile>,
}

pub(super) const INPUT_CHECK: Duration = Duration::from_secs(5);

impl<A: Adapter, H: Sessions> Worker<A, H> {
    // Only the blocked binding is deferred. Promote single messages to
    // normal ready collections so the same cancel, access, recovery and
    // confirmation rules apply to both kinds of input.
    pub(super) fn wait_for_input(&mut self, i: usize, run: &str) -> Result<bool> {
        let api = self.api.as_ref().ok_or(LOCKED)?;
        let link = &mut self.store.links[i];
        let mut changed = false;
        for index in 0..link.inbox.len() {
            let item = &link.inbox[index];
            if item.batch.is_some() || link.batches.len() >= LIMIT {
                continue;
            }
            let key = api.inbox_key(link)?.for_grant(item.grant.clone());
            let mut batch = Batch::new(
                item.grant.clone(),
                self.store.collection_delay,
                item.reply_to.unwrap_or(0),
            );
            batch.phase = Phase::Ready;
            batch.count = 1;
            let message = key.open_message(item)?;
            let key = key.for_batch(Some(batch.id.clone()));
            link.inbox[index] = match message {
                inbox::Input::Voice(note) => {
                    batch.voices = 1;
                    key.seal_voice(&note)?
                }
                inbox::Input::Ordinary(text, file) => {
                    batch.files = usize::from(file.is_some());
                    key.seal_message(text, file)?
                }
            };
            link.batches.push(batch);
            changed = true;
        }
        let next = Instant::now() + INPUT_CHECK;
        for b in &mut link.batches {
            if b.phase == Phase::Ready && b.waiting_run.is_none() {
                b.waiting_run = Some(run.to_owned());
                b.next_edit = 0;
                b.check_after = Some(next);
                changed = true;
            }
        }
        if changed {
            self.persist()?;
            self.refresh_cards(false)?;
        }
        Ok(changed)
    }

    // Stage all members of a burst before scheduling any work. A long-poll
    // response is just a transport page and never a delivery boundary.
    pub(super) fn stage(&mut self, i: usize, m: Message, series: bool) -> Result<bool> {
        let queued: usize = self.store.links.iter().map(|l| l.inbox.len()).sum();
        let link = &mut self.store.links[i];
        // If a burst exceeded the limit, refuse its tail as well. Never send
        // a subset of a rejected album as though it were a new task.
        if let Some(b) = link
            .batches
            .iter_mut()
            .find(|b| matches!(b.phase, Phase::Overflow(_)) && b.grant == m.grant)
        {
            if m.date.saturating_sub(b.last_date) <= b.delay.seconds().unwrap_or(10) {
                b.last_date = m.date;
                b.phase = Phase::Overflow(now() + 30000);
                return Ok(true);
            }
        }
        let mut current = link
            .batches
            .iter()
            .position(|b| (b.open() || b.phase == Phase::Retry) && b.grant == m.grant);
        if let Some(j) = current {
            let b = &mut link.batches[j];
            // Use Telegram's send time for offline backlog, never the date
            // of the original forward. A single album can straddle pages.
            let same_album = m.album.is_some() && m.album == b.album;
            if matches!(b.phase, Phase::Timed(_))
                && (b.card.is_some() || !b.attempted)
                && !same_album
                && m.date.saturating_sub(b.last_date) > b.seconds().unwrap_or(10)
            {
                b.phase = Phase::Ready;
                current = None;
            }
        }
        let start = series || m.forwarded || m.photo || m.album.is_some();
        let batch = current.or_else(|| {
            if !start || link.batches.len() >= LIMIT {
                return None;
            }
            link.batches.push(Batch::new(
                m.grant.clone(),
                self.store.collection_delay,
                m.message,
            ));
            Some(link.batches.len() - 1)
        });
        let voice = m.file.as_ref().is_some_and(|f| f.voice_seconds.is_some());
        let file = m.file.is_some() && !voice;
        let mut id = None;
        if let Some(j) = batch {
            let b = &link.batches[j];
            if b.count >= MAX_INBOX - 1
                || queued >= MAX_INBOX - 1
                || (file && b.files + b.photos >= MAX_ATTACHMENTS)
            {
                link.batches[j].last_date = m.date;
                link.overflow(j);
                return Ok(true);
            }
            id = Some(b.id.clone());
        } else if start || queued >= MAX_INBOX {
            return Ok(false);
        }
        let key = self
            .api
            .as_ref()
            .ok_or(LOCKED)?
            .inbox_key(link)?
            .for_grant(m.grant)
            .for_batch(id);
        let header = if batch.is_some()
            && !m.forwarded
            && m.header.is_empty()
            && (voice || !m.text.trim().is_empty())
        {
            render(&text!("Sender’s comment"))
        } else {
            m.header
        };
        let mut pending = if voice {
            let consent = self
                .store
                .account
                .as_ref()
                .and_then(|a| a.voice.as_ref())
                .map(|c| c.key.clone());
            key.seal_voice(&voice::Note {
                consent,
                header,
                file: m.file,
                text: m.text,
                reservation: None,
            })?
        } else {
            key.seal_message(access::attributed(&header, m.text), m.file)?
        };
        if let Some(j) = batch {
            let b = &mut link.batches[j];
            if b.count == 0 {
                b.next_edit = 0;
            }
            let auto = current.is_none() || matches!(b.phase, Phase::Timed(_));
            b.warmed = false;
            b.count += 1;
            b.photos += usize::from(m.photo);
            b.files += usize::from(file && !m.photo);
            b.voices += usize::from(voice);
            b.last_date = m.date;
            b.album = m.album;
            b.single_photo = m.photo && !m.forwarded && !series;
            if auto {
                b.reset();
            }
        }
        if pending.batch.is_none() {
            pending.reply_to = Some(m.message);
        }
        link.inbox.push_back(pending);
        Ok(true)
    }

    pub(super) fn control(&mut self, c: &Control) -> Result<String> {
        let invalid = || {
            render(&text!(
                "This collection is closed or belongs to someone else."
            ))
        };
        let Some(i) = self.store.accepts(c.chat, c.actor) else {
            return Ok(invalid());
        };
        // The sender can still hold or finish their draft while a session
        // is offline. Delivery rechecks the project before any external work.
        self.pin_access(i)?;
        let Some(account) = &self.store.account else {
            return Ok(invalid());
        };
        let grant = if c.actor == account.owner.id {
            None
        } else {
            let Some(g) = self.store.grant(i, c.actor) else {
                return Ok(invalid());
            };
            if c.callback.is_none() && self.store.attribution(i, c.actor, c.date, None).is_none() {
                return Ok(invalid());
            }
            Some(g.key.clone())
        };
        let link = &mut self.store.links[i];
        if c.bot
            .as_ref()
            .is_some_and(|b| !b.eq_ignore_ascii_case(&account.bot.name))
            || c.message <= link.input_after.max(link.chat.message)
        {
            return Ok(invalid());
        }
        let j = link.batches.iter().position(|b| {
            b.grant == grant
                && match &c.callback {
                    Some((_, id, bot)) => {
                        *bot == account.bot.id && b.id == *id && b.card == Some(c.message)
                    }
                    None => {
                        b.open()
                            || b.phase == Phase::Retry
                            || (c.action == Action::Cancel && matches!(b.phase, Phase::Overflow(_)))
                    }
                }
        });
        let Some(j) = j else {
            if c.callback.is_none() && c.action == Action::Hold && link.batches.len() < LIMIT {
                // Starting a fresh draft is an explicit boundary after an oversized album.
                link.batches
                    .retain(|b| b.grant != grant || !matches!(b.phase, Phase::Overflow(_)));
                link.batches
                    .push(Batch::new(grant, self.store.collection_delay, c.message));
                return Ok(String::new());
            }
            return Ok(invalid());
        };
        let b = &mut link.batches[j];
        b.next_edit = 0;
        Ok(match c.action {
            Action::Hold if b.open() => {
                b.phase = Phase::Held;
                render(&text!("Automatic sending paused."))
            }
            Action::Cancel => {
                let id = b.id.clone();
                self.store.discard_batch(i, &id, ResultKind::Cancelled);
                render(&text!("Collection cancelled."))
            }
            Action::Send if b.open() && b.count == 0 => {
                render(&text!("Add a message or file first."))
            }
            Action::Retry if b.phase == Phase::Retry => {
                b.phase = b.resume.take().unwrap_or(Phase::Held);
                if matches!(b.phase, Phase::Timed(_)) {
                    b.reset()
                }
                render(&text!("Retrying the download…"))
            }
            Action::Send if b.open() => {
                b.phase = Phase::Ready;
                render(&text!("Preparing your message…"))
            }
            _ => invalid(),
        })
    }

    pub(super) fn retire_collections(&mut self) {
        let mut retired = Vec::new();
        for l in &mut self.store.links {
            l.batches.retain(|b| {
                if l.paused
                    || (b.count > 0 && !l.inbox.iter().any(|p| p.batch.as_deref() == Some(&b.id)))
                {
                    retired.push((l.chat.id, b.card));
                    false
                } else {
                    true
                }
            });
        }
        for (chat, card) in retired {
            self.store.receipt(chat, card, ResultKind::Cancelled)
        }
        if self.transfers.as_ref().is_some_and(|t| {
            !self.store.links.iter().any(|l| {
                l.batches
                    .iter()
                    .any(|b| b.id == t.id && !matches!(b.phase, Phase::Overflow(_)))
            })
        }) {
            self.transfers = None;
        }
    }
}
