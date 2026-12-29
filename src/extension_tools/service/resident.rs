//! A local service sees only a status number, an event and its own bytes.
//! It cannot reach session APIs, choose a recipient, or confirm an effect.
use super::{
    now,
    protocol::{self, Event, Output, Result},
    verified,
};
use crate::state::resident::{self as native, Target};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use uuid::Uuid;

mod background;
mod consent;
#[cfg(test)]
mod fixture;
mod follow;
mod start;
mod store;
#[cfg(test)]
mod tests;
pub(crate) use background::Worker;
use store::Store;

/// Only the original helper with a confirmed and durably reserved proposal
/// can enter the native extension writer.
pub(crate) struct Admission(());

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
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Offer {
    token: Uuid,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start: Option<native::Start>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Review {
    id: String,
    sha256: String,
    target: Target,
    token: Uuid,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start: Option<native::Start>,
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
    token: Uuid,
    outcome: Outcome,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    start: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worktree: Option<start::Placement>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    sha256: String,
    pin: Pin,
    target: Target,
    grants: Grants,
    enabled: bool,
    epoch: String,
    cursor: u32,
    observed: u32,
    due: Option<u64>,
    output: Output,
    pending: Option<Offer>,
    admitted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    launch: Option<start::Launch>,
    last: Option<Receipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    follow: Option<follow::Link>,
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
        grants: Grants,
    },
    List {},
    Act {
        pin: Pin,
        id: u32,
    },
    Approve {
        pin: Pin,
        review: Review,
    },
    Start {
        pin: Pin,
        review: Review,
    },
    Follow {
        pin: Pin,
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

fn valid_message(text: &str) -> bool {
    protocol::label(text, 512)
        && text.trim() == text
        && !zerus_client_core::send::is_terminal_command(text)
}

fn valid_id(id: &str) -> bool {
    id.len() <= 80 && super::super::package_identity(id).is_ok()
}

impl Entry {
    fn validate(&self) -> Result<()> {
        self.output.validate().map_err(|_| "store")?;
        if !valid_id(&self.id)
            || !super::super::delivery::hex(&self.sha256, 64)
            || !valid_target(&self.target)
            || !self.grants.observe
            || ((self.grants.follow || self.grants.worktree) && !self.grants.start)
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
                    || match &p.start {
                        None => !self.grants.review,
                        Some(plan) => {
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

    fn view(&self, active: Option<&str>) -> Value {
        let status = if !self.enabled || self.fault {
            "fault"
        } else if active.is_none() {
            "paused"
        } else if active != Some(&self.epoch) {
            "waiting"
        } else {
            match self.observed {
                1 => "idle",
                2 => "busy",
                3 => "offline",
                _ => "waiting",
            }
        };
        let mut view = json!({"id":self.id,"sha256":self.sha256,"target":self.target,"pin":self.pin,
            "enabled":self.enabled,"status":status,"page":self.output.page,"tab":self.output.tab,
            "pending":self.pending,"admitted":self.admitted,"last":self.last});
        if self.enabled {
            if let Some(link) = &self.follow {
                view["follow"] = link.view();
            }
        }
        view
    }

    fn following(&self) -> bool {
        matches!(self.follow, Some(follow::Link::Active { .. }))
    }

    fn starting(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.start.is_some())
    }

    fn review(&self) -> Result<Review> {
        Ok(Review {
            id: self.id.clone(),
            sha256: self.sha256.clone(),
            target: self.target.clone(),
            start: self.pending.as_ref().ok_or("pending")?.start.clone(),
            token: self.pending.as_ref().ok_or("pending")?.token,
            text: self.pending.as_ref().ok_or("pending")?.text.clone(),
        })
    }

    fn apply(&mut self, mut output: Output, allow_offer: bool, action: bool) -> Result<()> {
        self.pending = if let Some(intent) = output.intent.take() {
            if !valid_message(&intent.text)
                || !allow_offer
                || self.following()
                || match intent.kind {
                    protocol::Kind::Send => !self.grants.review,
                    protocol::Kind::Start => !self.grants.start || !action || self.observed != 1,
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
                protocol::Kind::Send => None,
            };
            // The one handover slot belongs to the most recent receipt only.
            self.follow = None;
            Some(Offer {
                token,
                start,
                text: intent.text,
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
    if !grants.observe || ((grants.follow || grants.worktree) && !grants.start) {
        return Err("grant");
    }
    if native::observe(&target)? == 3 {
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
        follow: None,
        fault: false,
    };
    if native::observe(&entry.target)? == 3 {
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
        Event::Status(status) if entry.following() => Event::FollowedStatus(status),
        other => other,
    };
    let action = matches!(event, Event::Act(_));
    let output = protocol::step(&module, &entry.output.state, entry.cursor, event)?;
    entry.apply(output, can_offer, action)
}

fn approve(store: &mut Store, s: &Entry, review: Review) -> Result<()> {
    if s.admitted
        || s.fault
        || !s.enabled
        || review.start.is_some()
        || !s.grants.review
        || !store.running(s)
        || s.observed != 1
        || s.review()? != review
    {
        return Err("review");
    }
    let proof = consent::Desktop::capture()?;
    if native::observe(&s.target)? != 1 {
        return Err("target");
    }
    // The slot lease excludes another original, immediate revoke and recovery
    // through the physical send. No database lock is held during the send.
    let mut next = s.clone();
    next.admitted = true;
    proof.current()?;
    if !store.running(s) {
        return Err("stale");
    }
    store.save(s, &mut next)?;
    if proof.current().is_err() || !store.running(&next) {
        return Err("unknown");
    }
    let offer = review;
    let sent = native::submit(&Admission(()), &s.target, offer.token, &offer.text);
    match sent {
        Ok(()) => store.accept(&next).map_err(|_| "unknown")?,
        Err(native::SendFailure::NotOffered) => {
            return finish(store, &next, Outcome::Refused, false).map_err(|_| "unknown");
        }
        Err(native::SendFailure::Unknown) => {}
    }
    // Never call the writer from resume. Settlement can also be performed by
    // the background worker after client cancellation, timeout or restart.
    settle(store, &next).map_err(|_| "unknown")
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
    next.last = Some(Receipt {
        token,
        outcome,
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
    if store.accepted(s)? || native::submitted(&s.target, p.token, &p.text) {
        Ok(Outcome::Accepted)
    } else {
        Ok(Outcome::Unknown)
    }
}

fn settle(store: &mut Store, s: &Entry) -> Result<()> {
    if s.starting() {
        return start::settle(store, s, false);
    }
    finish(store, s, outcome(store, s)?, false)
}

fn update(store: &mut Store, request: Request) -> Result<()> {
    let pin = match &request {
        Request::Act { pin, .. }
        | Request::Approve { pin, .. }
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
        return store.save(&s, &mut next);
    }
    let lease = store.lease(&s)?;
    store.get(pin)?;
    match request {
        Request::Follow { review, .. } => follow::approve(store, &s, review),
        Request::Start { review, .. } => start::approve(store, &s, review, &lease),
        Request::Approve { review, .. } => approve(store, &s, review),
        Request::Reject { .. } if !s.admitted => finish(store, &s, Outcome::Refused, false),
        Request::Act { id, .. } if s.pending.is_none() && !s.fault && s.output.offers(id) => {
            let mut next = s.clone();
            invoke(store, &s, &mut next, Event::Act(id), true)?;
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
        Request::Approve { .. } | Request::Start { .. } | Request::Follow { .. }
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
