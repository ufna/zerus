//! A reviewed profile can change only the existing device-local extension
//! controls. The desktop validates the contents of its versioned layouts.
use super::{effective, Kind, Settings, KEYS};
use serde_json::{Map, Value};
use std::sync::PoisonError;

mod portable;

pub(super) const LIST: &str = "client/extensionProfiles";
pub(super) const WITH_PACKAGES: &str = "client/extensionProfilesWithPackages";
const MAX_KEYS: usize = 37;
const INVALID: &str = "Invalid extension profile change.";

fn profile_kind(name: &str) -> Option<Kind> {
    // Only statically declared keys qualify. Dynamic account, machine,
    // shortcut and project settings are outside this command.
    let key = KEYS.iter().find(|key| key.name == name && !key.seeded)?;
    match (key.name, key.kind) {
        (
            "client/extensionMachineCards" | "client/extensionLimitPreview",
            Kind::IntegerChoice(_),
        )
        | ("client/extensionTokenShortcut" | "client/extensionPackageNotices", Kind::Flag(_))
        | (
            "client/launcherOrder" | "client/planOrder" | LIST | WITH_PACKAGES,
            Kind::BoundedText(_),
        )
        | ("client/overviewLayout", Kind::Text(_)) => Some(key.kind),
        (id, Kind::Flag(_))
            if id.starts_with("extensions/") || id.starts_with("client/launcher/") =>
        {
            Some(key.kind)
        }
        _ => None,
    }
}

fn valid_scalar(kind: Kind, value: &Value) -> bool {
    match kind {
        Kind::Flag(_) => value.is_boolean(),
        Kind::IntegerChoice(choices) => value.as_i64().is_some_and(|n| choices.contains(&n)),
        Kind::BoundedText(max) => value.as_str().is_some_and(|s| s.len() <= max),
        Kind::Text(_) => value.as_str().is_some_and(|s| s.len() <= 512),
        _ => false,
    }
}

fn valid_body(name: &str, text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    if name == WITH_PACKAGES {
        return portable::library(text).is_some();
    }
    let Ok(data) = serde_json::from_str::<Map<String, Value>>(text) else {
        return false;
    };
    if name == LIST {
        return data.len() == 2
            && data.get("schema").and_then(Value::as_u64) == Some(1)
            && data
                .get("profiles")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items.len() <= 12
                        && items.iter().all(|item| {
                            item.is_object()
                                && item["schema"] == 1
                                && item.get("packages").is_none()
                        })
                });
    }
    let overview = name == "client/overviewLayout";
    data.len() == if overview { 4 } else { 2 }
        && data.get("version").and_then(Value::as_u64) == Some(1)
        && data
            .get("order")
            .and_then(Value::as_array)
            .is_some_and(|ids| (1..=10).contains(&ids.len()) && ids.iter().all(Value::is_string))
        && (!overview
            || ["wide", "hidden"].iter().all(|key| {
                data.get(*key)
                    .and_then(Value::as_object)
                    .is_some_and(|map| map.values().all(Value::is_boolean))
            }))
}

impl Settings {
    /// Compare the reviewed effective values and publish a single revision
    /// through the ordinary settings writer. The batch announcement precedes
    /// per-key listeners and runs outside the store lock.
    pub fn apply_extension_profile(
        &self,
        expected: &Map<String, Value>,
        mut values: Map<String, Value>,
        announce: impl FnOnce(&Map<String, Value>, u64),
    ) -> Result<u64, String> {
        if expected.is_empty() || expected.len() > MAX_KEYS || expected.len() != values.len() {
            return Err(INVALID.into());
        }
        let mut checks = Vec::with_capacity(expected.len());
        for (name, old) in expected {
            let kind = profile_kind(name).ok_or(INVALID)?;
            let new = values.get(name).ok_or(INVALID)?;
            if !valid_scalar(kind, old) || !valid_scalar(kind, new) {
                return Err(INVALID.into());
            }
            // Unchanged values can guard the review without rewriting an
            // unsupported layout or the previous profile list.
            if new != old && new.as_str().is_some_and(|s| !valid_body(name, s)) {
                return Err(INVALID.into());
            }
            checks.push((name, kind, old));
        }
        values.retain(|name, value| expected.get(name) != Some(value));
        let revision = {
            let mut state = self.writable()?;
            for (name, kind, old) in checks {
                if effective(kind, state.contents.values.get(name)) != *old {
                    return Err("Extension settings changed. Review the profile again.".into());
                }
            }
            if values.is_empty() {
                return Ok(state.revision);
            }
            let mut candidate = state.contents.clone();
            candidate.values.extend(values.clone());
            self.commit(&mut state, candidate)?
        };
        announce(&values, revision);
        let listeners = self
            .shared
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for (name, value) in values {
            for listener in listeners.iter() {
                listener(&name, &value, revision);
            }
        }
        Ok(revision)
    }
}
