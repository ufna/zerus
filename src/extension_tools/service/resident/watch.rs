//! An installation can pin a bounded, ordered set of additional read-only
//! runs. The sole destination is always Entry::target. No observer can be
//! promoted or supplied by the guest. The caller chooses what statuses mean.
use super::{distinct, named, native, valid_target, Entry, Grants, Store, Target};
use serde::Deserialize;

pub(super) const MAX_EXTRA: usize = 3;

// An absent grant preserves the old frame. A supplied grant must contain
// named records. Null and positional arrays must not silently change scope.
pub(super) fn targets<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Vec<Target>>, D::Error> {
    #[derive(Deserialize)]
    struct Named(#[serde(deserialize_with = "named")] Target);

    let targets = Vec::<Named>::deserialize(input)?;
    Ok(Some(targets.into_iter().map(|t| t.0).collect()))
}

pub(super) fn scope(primary: &Target, grants: &Grants) -> bool {
    let Some(targets) = &grants.watch else {
        return true;
    };
    primary.name.starts_with("codex/")
        && targets.iter().enumerate().all(|(i, target)| {
            valid_target(target)
                && target.name.starts_with("codex/")
                && distinct(primary, target)
                && targets[..i].iter().all(|other| distinct(other, target))
        })
}

pub(super) fn valid(s: &Entry) -> bool {
    let Some(targets) = &s.grants.watch else {
        return s.observations.is_empty();
    };
    scope(&s.target, &s.grants)
        && s.follow.is_none()
        && s.observations.len() == targets.len()
        && s.observations.iter().all(|v| {
            if s.observed == 0 {
                *v == 0
            } else {
                (1..=3).contains(v)
            }
        })
        && (s.pending.is_none() || available(s))
}

pub(super) fn sample(grants: &Grants) -> Vec<u8> {
    grants
        .watch
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|t| native::observe(t).unwrap_or(3) as u8)
        .collect()
}

// The sender needs an idle recipient and verifiable context. Only the
// guest can decide whether a busy observer meets its workflow criteria.
pub(super) fn available(s: &Entry) -> bool {
    s.observed == 1 && s.observations.iter().all(|v| matches!(v, 1 | 2))
}

pub(super) fn current(store: &Store, s: &Entry) -> bool {
    (s.grants.watch.is_none() && !s.grants.reply)
        || (s.cursor != 0
            && store.running(s)
            && native::observe(&s.target) == Ok(s.observed)
            && sample(&s.grants) == s.observations)
}
