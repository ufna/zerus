//! A service catalog projector ranks already allowlisted models. Only the host
//! fetches the snapshot, validates identities, and writes or refreshes a cache.
#[cfg(test)]
use super::{ApiVersion, Provider};
use serde_json::{json, Value};
use std::collections::HashSet;

pub(crate) use super::opencode::CATALOG as OPENCODE;

pub(crate) struct Adapter {
    #[cfg(test)]
    pub(super) provider: Provider,
    #[cfg(test)]
    pub(super) required: ApiVersion,
    pub(crate) project: fn(Selection<'_>) -> Options,
}

#[cfg(test)]
pub(crate) fn registered() -> impl Iterator<Item = (Provider, ApiVersion)> {
    [OPENCODE].into_iter().map(|a| (a.provider, a.required))
}

pub(crate) struct Selection<'a> {
    pub(crate) models: Models<'a>,
    pub(crate) default: &'a str,
    pub(crate) pinned: &'a [&'a str],
    pub(crate) favorites: &'a [String],
    pub(crate) configured: &'a HashSet<String>,
    pub(crate) limit: usize,
}

pub(crate) struct Options {
    pub(crate) rows: Vec<Value>,
    pub(crate) truncated: bool,
}

// Borrow the sanitized rows. Ranking needs only identity, provider and free
// status. Keep all other fields opaque and clone only selected output rows.
pub(crate) struct Models<'a>(&'a [Value]);

impl<'a> From<&'a [Value]> for Models<'a> {
    fn from(rows: &'a [Value]) -> Self {
        Self(rows)
    }
}

impl<'a> Models<'a> {
    pub(super) fn iter(&self) -> impl Iterator<Item = Model<'a>> {
        self.0.iter().map(Model)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Model<'a>(&'a Value);

impl<'a> Model<'a> {
    pub fn id(self) -> Option<&'a str> {
        self.0["value"].as_str()
    }

    pub fn provider(&self) -> Option<&str> {
        self.0["provider"].as_str()
    }

    pub fn free(&self) -> bool {
        self.0["free"] == true
    }

    pub fn marked(&self, favorite: bool, default: bool) -> Value {
        let mut row = self.0.clone();
        if favorite {
            row["favorite"] = json!(true);
        }
        if default {
            row["default"] = json!(true);
        }
        row
    }
}
