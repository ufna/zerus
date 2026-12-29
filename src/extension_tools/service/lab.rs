//! Native lab supervisor. It can only read one synthetic session and deliver
//! into that lab's inbox. No invocation ever runs a command for the provider.
use super::protocol::{self, Event, Output, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use store::Store;
use uuid::Uuid;

mod store;

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Pin {
    generation: Uuid,
    revision: u64,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Target {
    session: u32,
    run: String,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Review {
    token: Uuid,
    id: String,
    sha256: String,
    generation: Uuid,
    target: Target,
    cursor: u32,
    text: String,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Grants {
    #[serde(rename = "fixture.observe/1")]
    observe: bool,
    #[serde(rename = "fixture.send/1")]
    send: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Installation {
    id: String,
    sha256: String,
    generation: Uuid,
    revision: u64,
    enabled: bool,
    grants: Grants,
    target: Target,
    cursor: u32,
    wake_at: Option<u64>,
    output: Output,
    pending: Option<Review>,
    admitted: bool,
    last: Option<Receipt>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Receipt {
    token: Uuid,
    outcome: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "op", rename_all = "camelCase")]
enum Request {
    Install {
        id: String,
        module: PathBuf,
        sha256: String,
        session: u32,
        grants: Grants,
    },
    Show,
    Fixture {
        pin: Pin,
        cursor: u32,
        status: u32,
        #[serde(default)]
        replace: bool,
    },
    Snapshot {
        pin: Pin,
    },
    Observe {
        pin: Pin,
    },
    Act {
        pin: Pin,
        id: u32,
    },
    Supervise {
        pin: Pin,
    },
    Approve {
        pin: Pin,
        review: Review,
    },
    Reject {
        pin: Pin,
    },
    Resume {
        pin: Pin,
    },
    Revoke {
        pin: Pin,
    },
}

use super::{now, verified};

impl Installation {
    fn pin(&self) -> Pin {
        Pin {
            generation: self.generation,
            revision: self.revision,
        }
    }
    fn validate(&self) -> Result<()> {
        self.output.validate().map_err(|_| "store")?;
        if self.output.intent.is_some()
            || self.revision == 0
            || self.generation.is_nil()
            || super::super::package_identity(&self.id).is_err()
            || !super::super::delivery::hex(&self.sha256, 64)
            || !(1..=20000).contains(&self.target.session)
            || self.target.run != "run-1"
            || self.admitted && self.pending.is_none()
            || self.wake_at.is_some() != (self.enabled && self.output.wake_ms.is_some())
            || self.last.as_ref().is_some_and(|r| {
                r.token.is_nil()
                    || !matches!(r.outcome.as_str(), "accepted" | "refused" | "unknown")
            })
            || self.pending.as_ref().is_some_and(|p| {
                !self.enabled
                    || !self.grants.send
                    || !self.grants.observe
                    || p.token.is_nil()
                    || self.cursor == 0
                    || p.cursor != self.cursor
                    || p.generation != self.generation
                    || p.target != self.target
                    || p.id != self.id
                    || p.sha256 != self.sha256
                    || self.wake_at.is_some()
                    || !protocol::label(&p.text, 512)
                    || self
                        .last
                        .as_ref()
                        .is_some_and(|r| r.token == p.token || r.outcome == "unknown")
            })
        {
            return Err("store");
        }
        Ok(())
    }
    fn reply(&self, delivered: u32) -> Value {
        json!({"synthetic":true,"id":self.id,"sha256":self.sha256,"pin":self.pin(),"revision":self.revision,
            "enabled":self.enabled,"grants":self.grants,"target":self.target,"cursor":self.cursor,
            "wakeAt":self.wake_at,"page":self.output.page,"tab":self.output.tab,
            "pending":self.pending,"admitted":self.admitted,"last":self.last,"delivered":delivered})
    }
    fn check(&self, pin: &Pin) -> Result<()> {
        if &self.pin() != pin {
            return Err("stale");
        }
        if !self.enabled {
            return Err("revoked");
        }
        Ok(())
    }

    fn set_output(&mut self, mut output: Output) -> Result<()> {
        self.pending = if let Some(intent) = output.intent.take() {
            if intent.kind != protocol::Kind::Send
                || intent.recipient.is_some()
                || intent.compare.is_some()
                || !self.grants.send
                || self.cursor == 0
                || self.last.as_ref().is_some_and(|r| r.outcome == "unknown")
            {
                return Err("grant");
            }
            Some(Review {
                token: Uuid::new_v4(),
                id: self.id.clone(),
                sha256: self.sha256.clone(),
                generation: self.generation,
                target: self.target.clone(),
                cursor: self.cursor,
                text: intent.text,
            })
        } else {
            None
        };
        self.wake_at = match output.wake_ms {
            Some(ms) => Some(now()?.checked_add(ms.into()).ok_or("clock")?),
            None => None,
        };
        self.output = output;
        Ok(())
    }
}

fn install(
    path: &Path,
    id: String,
    module: &Path,
    sha256: String,
    session: u32,
    grants: Grants,
) -> Result<Value> {
    super::super::package_identity(&id).map_err(|_| "id")?;
    if !(1..=20_000).contains(&session) {
        return Err("target");
    }
    let bytes = super::module_bytes(module, &sha256)?;
    let output = protocol::step(&bytes, "", 0, Event::Init)?;
    if output.intent.is_some() {
        return Err("grant");
    }
    let wake_at = match output.wake_ms {
        Some(ms) => Some(now()? + u64::from(ms)),
        None => None,
    };
    let s = Installation {
        id,
        sha256,
        generation: Uuid::new_v4(),
        revision: 1,
        enabled: true,
        grants,
        target: Target {
            session,
            run: "run-1".into(),
        },
        cursor: 0,
        wake_at,
        output,
        pending: None,
        admitted: false,
        last: None,
    };
    let mut store = Store::open(path, true)?;
    store.init(&s, &bytes)?;
    store.snapshot(Some(&s))
}

// Test-only crash points in this synthetic transport. A normal invocation
// never pauses. No barrier, signal or environment input reaches the guest.
fn checkpoint(stage: &str) {
    if std::env::var("HGS_SERVICE_LAB_PAUSE").as_deref() == Ok(stage) {
        eprintln!("lab:{stage}");
        std::thread::sleep(Duration::from_secs(3));
    }
}

fn approve(store: &mut Store, s: &Installation, review: &Review) -> Result<Installation> {
    if !s.grants.send || s.admitted || s.pending.as_ref() != Some(review) {
        return Err("review");
    }
    let mut next = s.clone();
    next.admitted = true;
    let admitted = store.commit(s, next, true)?;
    checkpoint("admitted");
    store.deliver(&admitted)?;
    checkpoint("delivered");
    // Only resume consumes a receipt. A lost command reply is safe to inspect.
    Ok(admitted)
}

fn wait(store: &Store, s: &Installation) -> Result<()> {
    let due = s.wake_at.ok_or("wake")?;
    let start = Instant::now();
    loop {
        let remaining = due.saturating_sub(now()?);
        if remaining == 0 {
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(61) || remaining > 60_000 {
            return Err("clock");
        }
        std::thread::sleep(Duration::from_millis(remaining.min(100)));
        store.load()?.check(&s.pin())?;
    }
}

fn execute(store: &mut Store, s: Installation, request: Request) -> Result<Installation> {
    let pin = match &request {
        Request::Snapshot { pin }
        | Request::Observe { pin }
        | Request::Act { pin, .. }
        | Request::Supervise { pin }
        | Request::Reject { pin }
        | Request::Approve { pin, .. }
        | Request::Resume { pin }
        | Request::Revoke { pin }
        | Request::Fixture { pin, .. } => pin,
        _ => return Err("command"),
    };
    s.check(pin)?;
    if let Request::Fixture {
        cursor,
        status,
        replace,
        ..
    } = request
    {
        if !(1..=3).contains(&status) {
            return Err("status");
        }
        store.fixture(&s, cursor, status, replace)?;
        return Ok(s);
    }
    let mut next = s.clone();
    if let Request::Revoke { .. } = request {
        next.enabled = false;
        next.wake_at = None;
        if !next.admitted {
            next.pending = None;
        }
        return store.commit(&s, next, false);
    }
    if matches!(request, Request::Supervise { .. }) {
        store.timer()?;
        wait(store, &s)?;
    }
    store.lease()?;
    store.load()?.check(pin)?;
    if let Request::Approve { review, .. } = &request {
        return approve(store, &s, review);
    }
    let event = if let Some(review) = s.pending.as_ref() {
        let (code, outcome) = match request {
            Request::Resume { .. } if s.admitted => {
                if store.receipt(&s)? {
                    (1, "accepted")
                } else {
                    (3, "unknown")
                }
            }
            Request::Reject { .. } if !s.admitted => (2, "refused"),
            _ => return Err("pending"),
        };
        next.last = Some(Receipt {
            token: review.token,
            outcome: outcome.into(),
        });
        next.admitted = false;
        Event::Receipt(code)
    } else {
        match request {
            Request::Observe { .. } | Request::Snapshot { .. } => {
                if !s.grants.observe {
                    return Err("grant");
                }
                let (cursor, value) = store.observe(&s)?;
                if cursor <= s.cursor {
                    return Err("cursor");
                }
                if cursor - s.cursor != 1 && matches!(request, Request::Observe { .. }) {
                    return Err("gap");
                }
                next.cursor = cursor;
                Event::Status(value)
            }
            Request::Act { id, .. } if s.output.offers(id) => Event::Act(id),
            Request::Supervise { .. } => Event::Wake,
            _ => return Err("command"),
        }
    };
    let module = store.module()?;
    verified(&module, &s.sha256)?;
    let output = protocol::step(&module, &s.output.state, next.cursor, event)?;
    // A receipt consumes the single outbox slot. A subsequent intent
    // requires a separate event and a fresh check of the observed cursor.
    if s.pending.is_some() && output.intent.is_some() {
        return Err("output");
    }
    next.set_output(output)?;
    checkpoint("prepared");
    let recheck = s.pending.is_none();
    let result = store.commit(&s, next, recheck)?;
    checkpoint("committed");
    Ok(result)
}

pub(super) fn request(path: &Path) -> Result<Value> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(8193)
        .read_to_end(&mut bytes)
        .map_err(|_| "input")?;
    if bytes.len() > 8192 {
        return Err("size");
    }
    let request: Request = serde_json::from_slice(&bytes).map_err(|_| "input")?;
    if let Request::Install {
        id,
        module,
        sha256,
        session,
        grants,
    } = request
    {
        return install(path, id, &module, sha256, session, grants);
    }
    let mut store = Store::open(path, false)?;
    if matches!(request, Request::Show) {
        return store.snapshot(None);
    }
    let s = store.load()?;
    let result = execute(&mut store, s, request)?;
    store.snapshot(Some(&result))
}
