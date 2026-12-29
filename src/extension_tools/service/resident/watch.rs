//! An installation has an ordered, bounded scope. Only two independently
//! granted slots can receive messages. A watch entry is always read-only.
use super::{distinct, named, native, valid_target, Entry, Grants, Recipient, Store, Target};
use serde::{Deserialize, Serialize};

pub(super) const MAX_EXTRA: usize = 3;

pub(super) fn secondary<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Target>, D::Error> {
    named(input).map(Some)
}

pub(super) fn targets<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Vec<Target>>, D::Error> {
    #[derive(Deserialize)]
    struct Named(#[serde(deserialize_with = "named")] Target);

    let targets = Vec::<Named>::deserialize(input)?;
    Ok(Some(targets.into_iter().map(|t| t.0).collect()))
}

pub(super) fn extras(grants: &Grants) -> impl Iterator<Item = &Target> {
    grants.secondary.iter().chain(grants.watch.iter().flatten())
}

pub(super) fn scope(primary: &Target, grants: &Grants) -> bool {
    extras(grants).enumerate().all(|(i, target)| {
        primary.name.starts_with("codex/")
            && valid_target(target)
            && target.name.starts_with("codex/")
            && distinct(primary, target)
            && extras(grants).take(i).all(|other| distinct(other, target))
    })
}

// A two-party workflow cannot silently transfer a role to another process
// on an in-pane relaunch, even if both session and run IDs are unchanged.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pair {
    pub primary: String,
    pub secondary: String,
}

impl Pair {
    pub fn capture(primary: &Target, grants: &Grants) -> super::Result<Option<Self>> {
        let Some(other) = grants.secondary.as_ref() else {
            return Ok(None);
        };
        Ok(Some(Self {
            primary: native::reply_launch(primary).ok_or("target")?,
            secondary: native::reply_launch(other).ok_or("target")?,
        }))
    }

    fn valid(&self, s: &Entry) -> bool {
        use crate::extension_tools::delivery::hex;
        hex(&self.primary, 64)
            && hex(&self.secondary, 64)
            && self.primary != self.secondary
            && s.reply_launch().is_none_or(|launch| match s.slot() {
                Some(Recipient::Primary) => launch == self.primary,
                Some(Recipient::Secondary) => launch == self.secondary,
                None => false,
            })
    }
}

impl Entry {
    pub(super) fn observers(&self) -> impl Iterator<Item = (&Target, u8)> {
        let offset = usize::from(self.grants.secondary.is_some());
        self.grants
            .watch
            .iter()
            .flatten()
            .zip(self.observations.iter().skip(offset).copied())
    }

    pub(super) fn slot(&self) -> Option<Recipient> {
        match &self.pending {
            Some(p) => p.recipient,
            None => self.last.as_ref().and_then(|r| r.recipient),
        }
    }

    pub(super) fn destination(&self, slot: Option<Recipient>) -> super::Result<&Target> {
        match (&self.grants.secondary, slot) {
            (None, None) | (Some(_), Some(Recipient::Primary)) => Ok(&self.target),
            (Some(other), Some(Recipient::Secondary)) => Ok(other),
            _ => Err("recipient"),
        }
    }

    pub(super) fn primary_status(&self) -> u32 {
        native::observe_pinned(&self.target, self.pair.as_ref().map(|p| p.primary.as_str()))
            .unwrap_or(3)
    }

    pub(super) fn sample_others(&self) -> Vec<u8> {
        extras(&self.grants)
            .enumerate()
            .map(|(i, t)| {
                let pin = self
                    .pair
                    .as_ref()
                    .filter(|_| i == 0)
                    .map(|p| p.secondary.as_str());
                native::observe_pinned(t, pin).unwrap_or(3) as u8
            })
            .collect()
    }

    pub(super) fn current_launch(&self) -> bool {
        if !self.grants.reply {
            return true;
        }
        if let Some(pair) = &self.pair {
            return self.grants.secondary.as_ref().is_some_and(|other| {
                native::reply_launch(&self.target).as_ref() == Some(&pair.primary)
                    && native::reply_launch(other).as_ref() == Some(&pair.secondary)
            });
        }
        self.reply_launch()
            .is_some_and(|launch| native::reply_launch(&self.target).as_deref() == Some(launch))
    }
}

pub(super) fn valid(s: &Entry) -> bool {
    let dual = s.grants.secondary.is_some();
    scope(&s.target, &s.grants)
        && dual == s.pair.is_some()
        && s.pair.as_ref().is_none_or(|p| p.valid(s))
        && s.last
            .as_ref()
            .is_none_or(|r| r.recipient.is_some() == dual)
        && s.pending
            .as_ref()
            .is_none_or(|p| p.recipient.is_some() == dual)
        && s.observations.len() == extras(&s.grants).count()
        && (s.observations.is_empty()
            || (s.follow.is_none()
                && s.observations.iter().all(|v| {
                    if s.observed == 0 {
                        *v == 0
                    } else {
                        (1..=3).contains(v)
                    }
                })
                && (s.pending.is_none() || available(s))))
}

// Both writable slots must be idle. An online read-only peer may be busy.
pub(super) fn available(s: &Entry) -> bool {
    s.observed == 1
        && (s.grants.secondary.is_none() || s.observations.first() == Some(&1))
        && s.observations.iter().all(|v| matches!(v, 1 | 2))
}

pub(super) fn current(store: &Store, s: &Entry) -> bool {
    (s.grants.watch.is_none() && !s.grants.reply)
        || (s.cursor != 0
            && store.running(s)
            && s.primary_status() == s.observed
            && s.sample_others() == s.observations)
}
