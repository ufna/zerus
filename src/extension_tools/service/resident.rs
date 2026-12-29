//! A local service sees only status codes, an event and its own bytes.
//! It cannot reach session APIs, supply a session identity, or confirm an effect.
use super::{
    now,
    protocol::{self, Event, Output, Recipient, Result},
    verified,
};
use crate::state::resident::{self as native, Target};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use uuid::Uuid;

mod background;
mod compare;
mod consent;
mod export;
#[cfg(test)]
mod fixture;
mod follow;
mod interrupt;
mod reply;
pub(super) use reply::respond;
mod snapshot;
mod start;
mod store;
#[cfg(test)]
mod tests;
mod watch;
pub(crate) use background::Worker;
use store::Store;

/// Only the original helper with a confirmed and durably reserved proposal
/// can enter the native extension writer.
pub(crate) struct Admission(Vec<(Target, u8, Option<String>)>, Option<reply::Binding>);

impl Admission {
    // Keep the sampled context with the original writer, including while
    // it waits for the state lock. No observer is a fallback destination.
    fn for_entry(entry: &Entry) -> Self {
        let mut context = Vec::new();
        if let (Some(pair), Some(secondary)) = (&entry.pair, &entry.grants.secondary) {
            // The chosen run is checked by the writer. Check its counterpart
            // under the same lock, even on a secondary-to-primary handoff.
            if entry.slot() == Some(Recipient::Secondary) {
                context.push((entry.target.clone(), 1, Some(pair.primary.clone())));
            } else {
                context.push((secondary.clone(), 1, Some(pair.secondary.clone())));
            }
        }
        context.extend(
            entry
                .observers()
                .map(|(target, status)| (target.clone(), status, None)),
        );
        Self(context, entry.reply_binding.clone())
    }

    pub(crate) fn reply_launch(&self) -> Option<&str> {
        self.1.as_ref().map(|b| b.launch.as_str())
    }

    pub(crate) fn delivery_sha256(&self) -> Option<&str> {
        Some(&self.1.as_ref()?.snapshot.as_ref()?.delivery)
    }

    pub(crate) fn observers(&self) -> &[(Target, u8, Option<String>)] {
        &self.0
    }
}

const CAPACITY: usize = 4;
const MAX_REQUEST: u64 = 8192;

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Pin {
    generation: Uuid,
    revision: u64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grants {
    #[serde(rename = "session.observe/1")]
    observe: bool,
    #[serde(rename = "session.send.review/1")]
    review: bool,
    #[serde(
        rename = "session.reply/1",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    reply: bool,
    #[serde(
        rename = "session.send.text.review/1",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    snapshot: bool,
    #[serde(
        rename = "session.reply.compare/1",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    compare: bool,
    #[serde(
        rename = "session.send.secondary.review/1",
        default,
        deserialize_with = "watch::secondary",
        skip_serializing_if = "Option::is_none"
    )]
    secondary: Option<Target>,
    #[serde(
        rename = "session.start.review/1",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    start: bool,
    #[serde(
        rename = "session.follow.review/1",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    follow: bool,
    #[serde(
        rename = "session.worktree.review/1",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    worktree: bool,
    #[serde(
        rename = "session.follow.message.review/1",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    message: bool,
    #[serde(
        rename = "session.interrupt.review/1",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    interrupt: bool,
    #[serde(
        rename = "session.observe.set/1",
        default,
        deserialize_with = "watch::targets",
        skip_serializing_if = "Option::is_none"
    )]
    watch: Option<Vec<Target>>,
}

impl Grants {
    fn valid(&self) -> bool {
        self.observe
            && (!self.compare || self.snapshot)
            && ((!self.snapshot && self.secondary.is_none()) || self.reply)
            && (!self.reply || (self.review && !self.start && !self.interrupt))
            && self.watch.as_ref().is_none_or(|targets| {
                !self.start
                    && !self.interrupt
                    && !targets.is_empty()
                    && targets.len() + usize::from(self.secondary.is_some()) <= watch::MAX_EXTRA
            })
            && (!(self.follow || self.worktree) || self.start)
            && (!self.message || self.follow)
    }
}

// Derived struct deserializers also accept positional arrays. In requests
// each capability must be granted by name, independent of field order.
fn named<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<T, D::Error> {
    struct Named<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Named<T> {
        type Value = T;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON object")
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            map: M,
        ) -> std::result::Result<T, M::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    input.deserialize_map(Named(std::marker::PhantomData))
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Offer {
    #[serde(
        default,
        deserialize_with = "protocol::present",
        skip_serializing_if = "Option::is_none"
    )]
    compare: Option<std::num::NonZeroU16>,
    #[serde(
        default,
        deserialize_with = "protocol::recipient",
        skip_serializing_if = "Option::is_none"
    )]
    recipient: Option<Recipient>,
    token: Uuid,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start: Option<native::Start>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interrupt: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Review {
    #[serde(
        default,
        deserialize_with = "protocol::present",
        skip_serializing_if = "Option::is_none"
    )]
    compare: Option<std::num::NonZeroU16>,
    #[serde(
        default,
        deserialize_with = "protocol::recipient",
        skip_serializing_if = "Option::is_none"
    )]
    recipient: Option<Recipient>,
    #[serde(
        default,
        deserialize_with = "watch::secondary",
        skip_serializing_if = "Option::is_none"
    )]
    secondary: Option<Target>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reply: bool,
    id: String,
    sha256: String,
    target: Target,
    token: Uuid,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start: Option<native::Start>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interrupt: Option<String>,
    #[serde(
        default,
        deserialize_with = "watch::targets",
        skip_serializing_if = "Option::is_none"
    )]
    watch: Option<Vec<Target>>,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Accepted,
    Refused,
    Unknown,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    #[serde(
        default,
        deserialize_with = "protocol::present",
        skip_serializing_if = "Option::is_none"
    )]
    compare: Option<std::num::NonZeroU16>,
    #[serde(
        rename = "snapshotSha256",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    snapshot_sha256: Option<String>,
    #[serde(
        default,
        deserialize_with = "protocol::present",
        skip_serializing_if = "Option::is_none"
    )]
    comparison: Option<compare::Disposition>,
    #[serde(
        default,
        deserialize_with = "protocol::recipient",
        skip_serializing_if = "Option::is_none"
    )]
    recipient: Option<Recipient>,
    token: Uuid,
    outcome: Outcome,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    start: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worktree: Option<start::Placement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interrupt: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    sha256: String,
    pin: Pin,
    target: Target,
    grants: Grants,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pair: Option<watch::Pair>,
    enabled: bool,
    epoch: String,
    cursor: u32,
    observed: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    observations: Vec<u8>,
    due: Option<u64>,
    output: Output,
    pending: Option<Offer>,
    admitted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    launch: Option<start::Launch>,
    last: Option<Receipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    response: Option<reply::Response>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_binding: Option<reply::Binding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    follow: Option<follow::Link>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spent_turn: Option<String>,
    fault: bool,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Install {
        id: String,
        sha256: String,
        module: PathBuf,
        target: Target,
        #[serde(deserialize_with = "named")]
        grants: Grants,
    },
    List {},
    #[serde(rename = "verify-match")]
    VerifyMatch {
        generation: Uuid,
        token: Uuid,
        sha256: String,
    },
    Act {
        pin: Pin,
        id: u32,
    },
    Export {
        #[serde(deserialize_with = "named")]
        pin: Pin,
        token: Uuid,
        sha256: String,
        #[serde(deserialize_with = "named")]
        folder: zerus_client_core::send::snapshot::destination::Folder,
    },
    Compare {
        #[serde(deserialize_with = "named")]
        pin: Pin,
        token: Uuid,
        sample: Vec<u8>,
    },
    Snapshot {
        #[serde(deserialize_with = "named")]
        pin: Pin,
        #[serde(deserialize_with = "named")]
        review: Review,
        #[serde(deserialize_with = "named")]
        document: zerus_client_core::send::snapshot::Document,
    },
    Approve {
        pin: Pin,
        #[serde(deserialize_with = "named")]
        review: Review,
    },
    Interrupt {
        pin: Pin,
        #[serde(deserialize_with = "named")]
        review: Review,
    },
    Start {
        pin: Pin,
        review: Review,
    },
    Follow {
        pin: Pin,
        #[serde(deserialize_with = "named")]
        review: follow::Review,
    },
    Reject {
        pin: Pin,
    },
    Revoke {
        pin: Pin,
    },
    Retire {
        pin: Pin,
    },
}

fn uuid(s: &str) -> bool {
    Uuid::parse_str(s).is_ok_and(|id| !id.is_nil() && id.to_string() == s)
}

fn valid_target(target: &Target) -> bool {
    protocol::label(&target.name, 256)
        && target
            .name
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
        && !target.name.contains('\\')
        && uuid(&target.session_id)
        && uuid(&target.run_id)
        && uuid(&target.conversation_id)
}

fn distinct(left: &Target, right: &Target) -> bool {
    left.name != right.name
        && left.session_id != right.session_id
        && left.run_id != right.run_id
        && left.conversation_id != right.conversation_id
}

fn valid_message(text: &str) -> bool {
    protocol::label(text, 512)
        && text.trim() == text
        && !zerus_client_core::send::is_terminal_command(text)
}

fn valid_id(id: &str) -> bool {
    id.len() <= 80 && super::super::package_identity(id).is_ok()
}

impl Entry {
    fn reply_launch(&self) -> Option<&str> {
        self.reply_binding.as_ref().map(|b| b.launch.as_str())
    }

    fn validate(&self) -> Result<()> {
        self.output.validate().map_err(|_| "store")?;
        if !valid_id(&self.id)
            || !super::super::delivery::hex(&self.sha256, 64)
            || !valid_target(&self.target)
            || !self.grants.valid()
            || !watch::valid(self)
            || !reply::valid(self)
            || !snapshot::valid(self)
            || !compare::valid(self)
            || !interrupt::valid(self)
            || self.follow.as_ref().is_some_and(|link| !link.valid(self))
            || self.pin.generation.is_nil()
            || self.pin.revision == 0
            || self.pin.revision > 9_007_199_254_740_991
            || self.observed > 3
            || self.epoch.len() > 128
            || self.output.intent.is_some()
            || (self.admitted && self.pending.is_none())
            || (!self.enabled && (self.due.is_some() || self.pending.is_some()))
            || self.launch.as_ref().is_some_and(|l| {
                self.pending
                    .as_ref()
                    .is_none_or(|p| !l.valid(p.token, self.grants.worktree))
            })
            || self.launch.is_some() != (self.admitted && self.starting())
            || self.last.as_ref().is_some_and(|r| {
                r.token.is_nil()
                    || (r.start && !self.grants.start && !self.following())
                    || r.worktree.as_ref().is_some_and(|w| {
                        !r.start
                            || r.outcome == Outcome::Refused
                            || (!self.grants.worktree && !self.following())
                            || !w.valid(r.token)
                    })
                    || (r.start
                        && r.outcome == Outcome::Accepted
                        && !self.following()
                        && self.grants.worktree != r.worktree.is_some())
                    || (r.start && r.outcome == Outcome::Accepted) != r.session.is_some()
                    || r.session
                        .as_deref()
                        .is_some_and(|name| !start::session(name, r.token))
            })
            || self.pending.as_ref().is_some_and(|p| {
                p.token.is_nil()
                    || !valid_message(&p.text)
                    || match (&p.start, &p.interrupt) {
                        (None, None) => !self.send_allowed(),
                        (None, Some(_)) => false, // Checked by interrupt::valid.
                        (Some(_), Some(_)) => true,
                        (Some(plan), None) => {
                            !self.grants.start
                                || plan.worktree.is_some() != self.grants.worktree
                                || !start::valid(plan, p.token)
                        }
                    }
                    || self.cursor == 0
                    || self.due.is_some()
                    || self
                        .last
                        .as_ref()
                        .is_some_and(|r| r.token == p.token || r.outcome == Outcome::Unknown)
            })
        {
            return Err("store");
        }
        Ok(())
    }

    fn status(&self, active: Option<&str>, observed: u32) -> &'static str {
        if !self.enabled || self.fault {
            "fault"
        } else if active.is_none() {
            "paused"
        } else if active != Some(&self.epoch) {
            "waiting"
        } else {
            match observed {
                1 => "idle",
                2 => "busy",
                3 => "offline",
                _ => "waiting",
            }
        }
    }

    fn view(&self, active: Option<&str>) -> Value {
        let status = self.status(active, self.observed);
        let mut view = json!({"id":self.id,"sha256":self.sha256,"target":self.target,"pin":self.pin,
            "enabled":self.enabled,"status":status,"page":self.output.page,"tab":self.output.tab,
            "pending":self.pending,"admitted":self.admitted,"last":self.last});
        if self.grants.reply {
            view["reply"] = json!(true);
            if self.grants.snapshot {
                view["snapshot"] = json!(true);
            }
            if self.grants.compare {
                view["compare"] = json!(true);
            }
            if let Some(response) = self.response.as_ref().filter(|_| compare::released(self)) {
                view["replyCode"] = json!(response.code);
            }
        }
        if let Some(secondary) = &self.grants.secondary {
            view["secondary"] = json!({"target":secondary,"status":self.status(active,u32::from(self.observations[0]))});
        }
        if self.grants.watch.is_some() {
            view["watch"] = Value::Array(self.observers().map(|(target, code)| {
                json!({"target":target, "status":self.status(active, u32::from(code))})
            }).collect());
        }
        if let Some(link) = &self.follow {
            // After a message settles, the worktree receipt lives here.
            if self.enabled || link.has_creation_receipt() {
                view["follow"] = link.view(&self.grants);
            }
        }
        view
    }

    fn following(&self) -> bool {
        matches!(self.follow, Some(follow::Link::Active { .. }))
    }

    fn send_allowed(&self) -> bool {
        match &self.follow {
            Some(follow::Link::Active { message, .. }) => {
                matches!(message, Some(follow::Message::Available))
            }
            _ => self.grants.review,
        }
    }

    fn starting(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.start.is_some())
    }

    fn review(&self) -> Result<Review> {
        let offer = self.pending.as_ref().ok_or("pending")?;
        Ok(self.review_for(offer))
    }

    fn review_for(&self, offer: &Offer) -> Review {
        Review {
            compare: offer.compare,
            recipient: offer.recipient,
            secondary: self.grants.secondary.clone(),
            reply: self.grants.reply,
            id: self.id.clone(),
            sha256: self.sha256.clone(),
            target: self.target.clone(),
            start: offer.start.clone(),
            token: offer.token,
            text: offer.text.clone(),
            interrupt: offer.interrupt.clone(),
            watch: self.grants.watch.clone(),
        }
    }

    fn apply(&mut self, mut output: Output, allow_offer: bool, action: bool) -> Result<()> {
        self.pending = if let Some(intent) = output.intent.take() {
            if !valid_message(&intent.text)
                || !allow_offer
                || self.pending.is_some()
                || compare::unresolved(self)
                || (intent.compare.is_some()
                    && (!self.grants.compare || intent.kind != protocol::Kind::Send))
                || intent.recipient.is_some() != self.grants.secondary.is_some()
                || match intent.kind {
                    protocol::Kind::Send => {
                        !self.send_allowed()
                            || ((self.grants.watch.is_some() || self.grants.reply)
                                && (!action || !watch::available(self)))
                            || (self.following() && (!action || self.observed != 1))
                    }
                    protocol::Kind::Start => !self.grants.start || !action || self.observed != 1,
                    protocol::Kind::Interrupt => {
                        !self.grants.interrupt
                            || !action
                            || self.observed != 2
                            || self.turn.is_none()
                            || self.following()
                    }
                }
                || self.cursor == 0
                || self
                    .last
                    .as_ref()
                    .is_some_and(|r| r.outcome == Outcome::Unknown)
            {
                return Err("grant");
            }
            let token = Uuid::new_v4();
            let start = match intent.kind {
                protocol::Kind::Start => Some(
                    native::Start::prepare(&self.target, token, self.grants.worktree)
                        .filter(|p| start::valid(p, token))
                        .ok_or("target")?,
                ),
                protocol::Kind::Send | protocol::Kind::Interrupt => None,
            };
            let interrupt = if intent.kind == protocol::Kind::Interrupt {
                if self.turn != native::interrupt_turn(&self.target) {
                    return Err("target");
                }
                self.turn.clone()
            } else {
                self.turn = None;
                None
            };
            // A newer source proposal supersedes a candidate. Never detach
            // a followed target from its creation and one-message limit.
            if !self.following() {
                self.follow = None;
            }
            let mut text = intent.text;
            if self.grants.reply {
                text = reply::prompt(text, token)?;
                let launch =
                    native::reply_launch(self.destination(intent.recipient)?).ok_or("target")?;
                self.reply_binding = Some(reply::Binding::new(launch, &text));
            }
            Some(Offer {
                compare: intent.compare,
                recipient: intent.recipient,
                token,
                start,
                interrupt,
                text,
            })
        } else {
            None
        };
        self.due = output
            .wake_ms
            .map(|ms| now().map(|t| t.saturating_add(u64::from(ms))))
            .transpose()?;
        self.output = output;
        Ok(())
    }
}

fn install(
    root: &Path,
    id: String,
    module: &Path,
    sha256: String,
    target: Target,
    grants: Grants,
) -> Result<()> {
    if !valid_id(&id) {
        return Err("id");
    }
    if !valid_target(&target) {
        return Err("target");
    }
    if !grants.valid()
        || !watch::scope(&target, &grants)
        || (grants.reply && !target.name.starts_with("codex/"))
    {
        return Err("grant");
    }
    let pair = watch::Pair::capture(&target, &grants)?;
    if native::observe(&target)? == 3
        || watch::extras(&grants).any(|t| !matches!(native::observe(t), Ok(1 | 2)))
    {
        return Err("target");
    }
    let bytes = super::module_bytes(module, &sha256)?;
    let output = protocol::step(&bytes, "", 0, Event::Init)?;
    if output.intent.is_some() {
        return Err("grant");
    }
    // Observe the exact run before delivering any initial timer.
    let entry = Entry {
        id,
        sha256,
        pin: Pin {
            generation: Uuid::new_v4(),
            revision: 1,
        },
        target,
        observations: vec![0; watch::extras(&grants).count()],
        pair,
        grants,
        enabled: true,
        epoch: String::new(),
        cursor: 0,
        observed: 0,
        due: None,
        output,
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
    };
    if entry.primary_status() == 3 || entry.sample_others().contains(&3) {
        return Err("target");
    }
    Store::install(root, &entry, &bytes)
}

fn invoke(
    store: &Store,
    original: &Entry,
    entry: &mut Entry,
    event: Event,
    can_offer: bool,
) -> Result<()> {
    let module = store.module(original)?;
    let event = match event {
        Event::Status(status) if !entry.observations.is_empty() => {
            let mut statuses = vec![status as u8];
            statuses.extend(&entry.observations);
            Event::Snapshot(statuses)
        }
        Event::Status(status) if entry.following() => Event::FollowedStatus(status),
        Event::Status(2) if entry.turn.is_some() => Event::Interruptible,
        other => other,
    };
    let action = matches!(event, Event::Act(_));
    let output = protocol::step(&module, &entry.output.state, entry.cursor, event)?;
    entry.apply(output, can_offer, action)
}

fn approve(store: &mut Store, s: &Entry, review: Review) -> Result<()> {
    check_send(store, s, &review)?;
    if review.compare.is_some() {
        return Err("review");
    }
    let proof = consent::Desktop::capture()?;
    send_with_confirmation(store, s, review, || proof.current(), settle)
}

fn check_send(store: &Store, s: &Entry, review: &Review) -> Result<()> {
    if s.admitted
        || s.fault
        || !s.enabled
        || review.start.is_some()
        || review.interrupt.is_some()
        || !s.send_allowed()
        || (!s.observations.is_empty() && !watch::available(s))
        || !store.running(s)
        || s.observed != 1
        || s.review()? != *review
    {
        return Err("review");
    }
    Ok(())
}

fn send_with_confirmation(
    store: &mut Store,
    s: &Entry,
    review: Review,
    confirm: impl Fn() -> Result<()>,
    reconcile: impl FnOnce(&mut Store, &Entry) -> Result<()>,
) -> Result<()> {
    send_checked(store, s, review, None, confirm, reconcile)
}

fn send_checked(
    store: &mut Store,
    s: &Entry,
    review: Review,
    snapshot: Option<snapshot::Prepared>,
    confirm: impl Fn() -> Result<()>,
    reconcile: impl FnOnce(&mut Store, &Entry) -> Result<()>,
) -> Result<()> {
    check_send(store, s, &review)?;
    if review.compare.is_some() && snapshot.is_none() {
        return Err("review");
    }
    if s.primary_status() != 1 || s.sample_others() != s.observations || !s.current_launch() {
        // A mismatch observed by the approval helper consumes a set
        // proposal even if both runs recover before the next periodic poll.
        if s.grants.watch.is_some() || s.grants.reply {
            return finish(store, s, Outcome::Refused, false);
        }
        return Err("target");
    }
    deliver(store, s, review, snapshot, confirm, reconcile)
}

fn deliver(
    store: &mut Store,
    s: &Entry,
    review: Review,
    snapshot: Option<snapshot::Prepared>,
    confirm: impl Fn() -> Result<()>,
    reconcile: impl FnOnce(&mut Store, &Entry) -> Result<()>,
) -> Result<()> {
    // The slot lease excludes another original, immediate revoke and recovery
    // through terminal input. No database lock is held during delivery.
    let mut next = s.clone();
    next.admitted = true;
    let message = if let Some(prepared) = snapshot {
        prepared.bind(&mut next)?
    } else {
        review.text
    };
    confirm()?;
    if !store.running(s) {
        return Err("stale");
    }
    store.save(s, &mut next)?;
    if confirm().is_err() || !store.running(&next) {
        return Err("unknown");
    }
    if !watch::current(store, &next) {
        return finish(store, &next, Outcome::Refused, false).map_err(|_| "unknown");
    }
    let permit = Admission::for_entry(&next);
    let sent = match &review.interrupt {
        Some(turn) => native::interrupt(&permit, &s.target, review.token, turn),
        None => native::submit(
            &permit,
            s.destination(review.recipient)?,
            review.token,
            &message,
        ),
    };
    match sent {
        Ok(()) => store.accept(&next).map_err(|_| "unknown")?,
        Err(native::SendFailure::NotOffered) => {
            return finish(store, &next, Outcome::Refused, false).map_err(|_| "unknown");
        }
        Err(native::SendFailure::Unknown) => {}
    }
    // Never call the writer from resume. Settlement can also be performed by
    // the background worker after client cancellation, timeout or restart.
    reconcile(store, &next).map_err(|_| "unknown")
}

fn finish(store: &mut Store, s: &Entry, outcome: Outcome, disable: bool) -> Result<()> {
    finish_with_session(store, s, outcome, disable, None)
}

fn finish_with_session(
    store: &mut Store,
    s: &Entry,
    outcome: Outcome,
    disable: bool,
    created: Option<Target>,
) -> Result<()> {
    let token = s.pending.as_ref().ok_or("pending")?.token;
    let mut next = s.clone();
    if !disable && s.grants.follow {
        if let Some(target) = &created {
            next.follow = follow::candidate(s, target)?;
        }
    }
    if let Some(follow::Link::Active { message, .. }) = &mut next.follow {
        if !matches!(message, Some(follow::Message::Available)) {
            return Err("store");
        }
        *message = Some(follow::Message::Spent(Box::new(
            next.last.take().ok_or("store")?,
        )));
    }
    let interrupt = s.pending.as_ref().and_then(|p| p.interrupt.clone());
    if interrupt.is_some() {
        next.spent_turn.clone_from(&interrupt);
        next.turn = None;
    }
    next.response = None;
    if outcome != Outcome::Accepted || disable {
        next.reply_binding = None;
    }
    let compare = s
        .pending
        .as_ref()
        .and_then(|p| p.compare)
        .filter(|_| outcome == Outcome::Accepted);
    next.last = Some(Receipt {
        compare,
        comparison: compare.map(|_| compare::Disposition::Waiting),
        snapshot_sha256: s
            .snapshot()
            .map(|proof| proof.document.clone())
            .filter(|_| outcome == Outcome::Accepted),
        recipient: s.slot(),
        token,
        outcome,
        interrupt,
        start: s.starting(),
        session: created.map(|t| t.name),
        worktree: if outcome != Outcome::Refused && s.admitted {
            s.pending
                .as_ref()
                .and_then(|p| p.start.as_ref())
                .and_then(start::Placement::from_plan)
        } else {
            None
        },
    });
    next.admitted = false;
    next.launch = None;
    // Status changes during a review invalidate its pin but are not delivered
    // to the guest. Always follow settlement with a fresh, gapped snapshot.
    next.epoch.clear();
    next.pending = None;
    if disable {
        next.enabled = false;
        next.due = None;
    } else {
        let code = match outcome {
            Outcome::Accepted => 1,
            Outcome::Refused => 2,
            Outcome::Unknown => 3,
        };
        if invoke(store, s, &mut next, Event::Receipt(code), false).is_err() {
            // Guest failure cannot erase an original's disposition.
            next.fault = true;
            next.due = None;
        }
    }
    store.save(s, &mut next)
}

fn outcome(store: &Store, s: &Entry) -> Result<Outcome> {
    let p = s.pending.as_ref().ok_or("pending")?;
    match store.journal_state(s)? {
        Some(true) => Ok(Outcome::Accepted),
        Some(false)
            if match &p.interrupt {
                Some(turn) => native::interrupted(&s.target, p.token, turn),
                None => {
                    let target = s.destination(p.recipient)?;
                    match s.snapshot() {
                        Some(proof) => native::submitted_snapshot(target, p.token, &proof.delivery),
                        None => native::submitted(target, p.token, &p.text),
                    }
                }
            } =>
        {
            Ok(Outcome::Accepted)
        }
        // A missing reservation cannot attest delivery, even if a terminal
        // receipt survives. Do not trap revocation in a permanent busy state.
        Some(false) | None => Ok(Outcome::Unknown),
    }
}

fn settle(store: &mut Store, s: &Entry) -> Result<()> {
    if s.starting() {
        return start::settle(store, s, false);
    }
    let result = outcome(store, s)?;
    // Recovery may have proved submission from the native receipt alone.
    // Persist that proof before making a reply eligible after restart.
    if s.grants.reply && result == Outcome::Accepted {
        store.accept(s)?;
    }
    finish(store, s, result, false)
}

fn update(store: &mut Store, request: Request) -> Result<()> {
    let pin = match &request {
        Request::Act { pin, .. }
        | Request::Compare { pin, .. }
        | Request::Export { pin, .. }
        | Request::Snapshot { pin, .. }
        | Request::Approve { pin, .. }
        | Request::Interrupt { pin, .. }
        | Request::Start { pin, .. }
        | Request::Follow { pin, .. }
        | Request::Reject { pin }
        | Request::Revoke { pin }
        | Request::Retire { pin } => pin,
        _ => return Err("input"),
    };
    let s = store.get(pin)?;
    if let Request::Retire { .. } = request {
        if s.enabled {
            return Err("enabled");
        }
        return store.retire(&s);
    }
    if !s.enabled {
        return Err("revoked");
    }
    if let Request::Revoke { .. } = request {
        if s.admitted {
            let _lease = store.lease(&s)?;
            store.get(pin)?;
            if s.starting() {
                return start::settle(store, &s, true);
            }
            return finish(store, &s, outcome(store, &s)?, true);
        }
        // Invalidate even a currently executing worker. Its compare-and-set
        // cannot commit after this revision has changed.
        let mut next = s.clone();
        next.enabled = false;
        next.due = None;
        next.pending = None;
        next.reply_binding = None;
        return store.save(&s, &mut next);
    }
    let lease = store.lease(&s)?;
    store.get(pin)?;
    match request {
        Request::Follow { review, .. } => follow::approve(store, &s, review),
        Request::Start { review, .. } => start::approve(store, &s, review, &lease),
        Request::Approve { review, .. } => approve(store, &s, review),
        Request::Export {
            token,
            sha256,
            folder,
            ..
        } => {
            let desktop = consent::Desktop::capture()?;
            export::confirmed(store, &s, token, &sha256, &folder, || desktop.current())
        }
        Request::Compare { token, sample, .. } => compare::submit(store, &s, token, &sample),
        Request::Snapshot {
            review, document, ..
        } => snapshot::approve(store, &s, review, document),
        Request::Interrupt { review, .. } => interrupt::approve(store, &s, review),
        Request::Reject { .. } if !s.admitted => finish(store, &s, Outcome::Refused, false),
        Request::Act { id, .. }
            if s.pending.is_none()
                && !s.fault
                && !compare::unresolved(&s)
                && s.output.offers(id) =>
        {
            if !watch::current(store, &s) {
                return Err("stale");
            }
            let mut next = s.clone();
            invoke(store, &s, &mut next, Event::Act(id), true)?;
            if !watch::current(store, &s) {
                return Err("stale");
            }
            store.save(&s, &mut next)
        }
        _ => Err("command"),
    }
}

pub(super) fn request() -> Result<Value> {
    let mut data = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_REQUEST + 1)
        .read_to_end(&mut data)
        .map_err(|_| "input")?;
    if data.len() > MAX_REQUEST as usize {
        return Err("size");
    }
    let req: Request = serde_json::from_slice(&data).map_err(|_| "input")?;
    let config = crate::config::Config::load().map_err(|_| "config")?;
    if !native::matches_root(&config.state) {
        return Err("config");
    }
    let root = store::path(&config.state);
    let approving = matches!(
        req,
        Request::Approve { .. }
            | Request::Compare { .. }
            | Request::Export { .. }
            | Request::Snapshot { .. }
            | Request::Start { .. }
            | Request::Follow { .. }
            | Request::Interrupt { .. }
    );
    match req {
        Request::Install {
            id,
            sha256,
            module,
            target,
            grants,
        } => install(&root, id, &module, sha256, target, grants)?,
        Request::List {} => {}
        Request::VerifyMatch {
            generation,
            token,
            sha256,
        } => {
            let store = Store::open(&root)?.ok_or("stale")?;
            return export::verify_match(&store, generation, token, &sha256);
        }
        other => update(&mut Store::open(&root)?.ok_or("stale")?, other)?,
    }
    let entries = (|| {
        Ok(match Store::open(&root)? {
            None => vec![],
            Some(store) => {
                let active = store.active();
                store
                    .list()?
                    .iter()
                    .map(|s| s.view(active.as_deref()))
                    .collect::<Vec<_>>()
            }
        })
    })()
    .map_err(|e| if approving { "unknown" } else { e })?;
    Ok(json!({"entries":entries}))
}
