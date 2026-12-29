//! The host correlates one small return value. Only a guest knows what
//! it means. The printed request ID is a locator, never a credential.
use super::{invoke, native, store, valid_message, Entry, Event, Outcome, Result, Store};
use crate::extension_tools::delivery::hex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::num::NonZeroU16;
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    pub(super) launch: String,
    message_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) snapshot: Option<super::snapshot::Proof>,
}

impl Binding {
    pub(super) fn new(launch: String, text: &str) -> Self {
        Self {
            launch,
            snapshot: None,
            message_sha256: format!("{:x}", Sha256::digest(text)),
        }
    }

    pub(super) fn agrees(&self, text: &str) -> bool {
        self.message_sha256 == format!("{:x}", Sha256::digest(text))
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Response {
    pub(super) token: Uuid,
    pub(super) code: NonZeroU16,
}

fn suffix(token: Uuid) -> String {
    format!(" Reply using hgs extension resident reply {token} CODE")
}

pub(super) fn prompt(mut text: String, token: Uuid) -> Result<String> {
    if text.len() > 400 || !valid_message(&text) {
        return Err("message");
    }
    text.push_str(&suffix(token));
    Ok(text)
}

fn matches(text: &str, token: Uuid) -> bool {
    text.strip_suffix(&suffix(token))
        .is_some_and(|body| body.len() <= 400 && valid_message(body))
}

pub(super) fn valid(entry: &Entry) -> bool {
    if !entry.grants.reply {
        return entry.response.is_none() && entry.reply_binding.is_none();
    }
    let needs_launch = entry.enabled
        && (entry.pending.is_some()
            || entry
                .last
                .as_ref()
                .is_some_and(|r| r.outcome == Outcome::Accepted));
    entry.target.name.starts_with("codex/")
        && entry.follow.is_none()
        && (entry.reply_binding.is_some() == needs_launch)
        && entry
            .reply_binding
            .as_ref()
            .is_none_or(|b| hex(&b.launch, 64) && hex(&b.message_sha256, 64))
        && entry.pending.as_ref().is_none_or(|p| {
            matches(&p.text, p.token)
                && entry
                    .reply_binding
                    .as_ref()
                    .is_some_and(|b| b.agrees(&p.text))
        })
        && entry.response.as_ref().is_none_or(|r| {
            entry
                .last
                .as_ref()
                .is_some_and(|last| last.token == r.token && last.outcome == Outcome::Accepted)
        })
}

fn parse(token: &OsStr, code: &OsStr) -> Result<(Uuid, NonZeroU16)> {
    let token = token.to_str().filter(|s| super::uuid(s)).ok_or("input")?;
    let raw = code.to_str().filter(|s| s.len() <= 5).ok_or("input")?;
    let code = raw.parse::<NonZeroU16>().map_err(|_| "input")?;
    if code.to_string() != raw {
        return Err("input");
    }
    Ok((Uuid::parse_str(token).map_err(|_| "input")?, code))
}

pub(in super::super) fn respond(token: &OsStr, code: &OsStr) -> Result<()> {
    let (token, code) = parse(token, code)?;
    let config = crate::config::Config::load().map_err(|_| "config")?;
    if !native::matches_root(&config.state) {
        return Err("config");
    }
    let mut store = Store::open(&store::path(&config.state))?.ok_or("reply")?;
    apply(&mut store, token, code, native::reply_origin)
}

pub(super) fn locate(
    entries: Vec<Entry>,
    token: Uuid,
    origin: impl Fn(&native::Target, &str) -> bool,
) -> Result<Entry> {
    for entry in entries {
        if !entry.enabled || entry.fault || !entry.grants.reply {
            continue;
        }
        if let Some(pending) = &entry.pending {
            // A fast recipient can answer between the terminal write and
            // settlement. Only this admitted original can become eligible.
            if entry.admitted
                && pending.token == token
                && entry.reply_launch().is_some_and(|pin| {
                    entry
                        .destination(pending.recipient)
                        .is_ok_and(|t| origin(t, pin))
                })
            {
                return Err("busy");
            }
            continue;
        }
        if entry
            .last
            .as_ref()
            .is_some_and(|r| r.token == token && r.outcome == Outcome::Accepted)
        {
            return Ok(entry);
        }
    }
    Err("reply")
}

fn apply(
    store: &mut Store,
    token: Uuid,
    code: NonZeroU16,
    origin: impl Fn(&native::Target, &str) -> bool,
) -> Result<()> {
    // At most four live installations. Historical requests never select a
    // successor, even after a same-ID, same-digest reinstall.
    let entry = locate(store.list()?, token, &origin)?;
    let _lease = store.lease(&entry)?;
    store.get(&entry.pin)?;
    let message = store.accepted_message(&entry, token)?;
    let launch = entry.reply_launch().ok_or("reply")?;
    let destination = entry.destination(entry.slot())?;
    let authenticated =
        || origin(destination, launch) && (entry.pair.is_none() || entry.current_launch());
    if !matches(&message, token) || !authenticated() {
        return Err("reply");
    }
    if let Some(previous) = &entry.response {
        return if previous.code == code {
            Ok(())
        } else {
            Err("reply")
        };
    }
    let epoch = store.active().ok_or("paused")?;
    let mut next = entry.clone();
    // Never submit an effect from a reply. Clear the sampling epoch so
    // the next action waits for a new snapshot, including after a crash.
    if !super::compare::hold(&mut next, code)? {
        invoke(store, &entry, &mut next, Event::Reply(code), false)?;
    }
    next.epoch.clear();
    next.response = Some(Response { token, code });
    if store.active().ok_or("paused")? != epoch {
        return Err("stale");
    }
    if !authenticated() {
        return Err("reply");
    }
    // A concurrent revoke invalidates the old body. Private state, views
    // and the deduplication marker become visible in the same commit.
    store.save_reply(&entry, &mut next, token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_canonical_locator_and_bounded_integer_cross_the_reply_boundary() {
        let id = Uuid::new_v4();
        let token = id.to_string();
        let raw = OsStr::new(&token);
        for value in ["1", "65535"] {
            let (key, code) = parse(raw, OsStr::new(value)).unwrap();
            assert_eq!(key, id);
            assert_eq!(code.to_string(), value);
        }
        for value in ["", "+1", " 1", "01", "0", "65536", "1.0", "2\n"] {
            assert_eq!(parse(raw, OsStr::new(value)), Err("input"));
        }
        for bad in [
            "other".to_string(),
            id.simple().to_string(),
            Uuid::nil().to_string(),
        ] {
            assert_eq!(parse(OsStr::new(&bad), OsStr::new("1")), Err("input"));
        }
        let text = prompt("x".repeat(400), id).unwrap();
        assert!(matches(&text, id));
        assert!(!matches(&text, Uuid::new_v4()));
        assert!(valid_message(&text));
        assert!(prompt("x".repeat(401), id).is_err());
    }
}
