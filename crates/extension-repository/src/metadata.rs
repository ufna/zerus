//! One consistent-snapshot TUF repository and an exact delegated target.
//! Database verifies each role's signatures. This layer supplies the download
//! bindings and rollback checks across independent, short-lived databases.

use crate::{transport::MAX_METADATA, Error, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use tuf::{
    crypto::HashAlgorithm,
    metadata::{
        Metadata, MetadataDescription, MetadataPath, RawSignedMetadata, SnapshotMetadata,
        TargetPath,
    },
    pouf::Pouf1,
    Database,
};
use zerus_extension_contract::MAX_CATALOG_BYTES;

const MAX_ROOTS: usize = 8;
const MAX_ROLES: usize = 64;
const MAX_NAME: usize = 128;
const CATALOG: &str = "orbit/catalog.json";

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct History {
    // Replay these from the independent bootstrap, never trust a cached key.
    roots: Vec<String>,
    // Require explicit null for an unobserved role. A lost field must not
    // silently clear the corresponding version check.
    #[serde(deserialize_with = "Option::deserialize")]
    timestamp: Option<Pin>,
    snapshot_version: u32,
    #[serde(deserialize_with = "Option::deserialize")]
    snapshot: Option<Pin>,
    roles: BTreeMap<String, u32>,
    #[serde(deserialize_with = "Option::deserialize")]
    targets: Option<Pin>,
    #[serde(deserialize_with = "Option::deserialize")]
    orbit: Option<Pin>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    version: u32,
    sha256: [u8; 32],
}

#[derive(Debug)]
pub(crate) struct Target {
    pub length: usize,
    pub sha256: [u8; 32],
}

impl Pin {
    fn advance<M: Metadata>(
        previous: &Option<Self>,
        version: u32,
        raw: &RawSignedMetadata<Pouf1, M>,
    ) -> Result<Self> {
        let sha256 = Sha256::digest(raw.as_bytes()).into();
        if previous.as_ref().is_some_and(|last| {
            version < last.version || (version == last.version && sha256 != last.sha256)
        }) {
            return Err(Error::Metadata);
        }
        Ok(Self { version, sha256 })
    }
}

impl History {
    fn check(&self) -> Result<()> {
        if self.roots.len() > MAX_ROOTS
            || self.roots.iter().any(|r| r.len() > MAX_METADATA)
            || self.roles.len() > MAX_ROLES
            || self.roles.keys().any(|name| name.len() > MAX_NAME)
        {
            return Err(Error::Limits);
        }
        let exceeds = |pin: &Option<Pin>, ceiling: u32| {
            pin.as_ref()
                .is_some_and(|p| p.version == 0 || p.version > ceiling)
        };
        if self.timestamp.is_some() != (self.snapshot_version != 0)
            || self.timestamp.as_ref().is_some_and(|p| p.version == 0)
            || exceeds(&self.snapshot, self.snapshot_version)
            || self.snapshot.is_some() != self.roles.contains_key("targets")
            || (self.snapshot.is_none() && !self.roles.is_empty())
            || self.roles.values().any(|version| *version == 0)
            || exceeds(&self.targets, *self.roles.get("targets").unwrap_or(&0))
            || exceeds(&self.orbit, *self.roles.get("orbit").unwrap_or(&0))
            || (self.orbit.is_some() && self.targets.is_none())
        {
            return Err(Error::Metadata);
        }
        Ok(())
    }

    fn record_snapshot(
        &mut self,
        snapshot: &SnapshotMetadata,
        raw: &RawSignedMetadata<Pouf1, SnapshotMetadata>,
    ) -> Result<()> {
        if snapshot.meta().len() > MAX_ROLES {
            return Err(Error::Limits);
        }
        let mut roles = BTreeMap::new();
        for (role, description) in snapshot.meta() {
            let name = role.to_string();
            if name.len() > MAX_NAME {
                return Err(Error::Limits);
            }
            roles.insert(name, description.version());
        }
        if !roles.contains_key("targets")
            || self
                .roles
                .iter()
                .any(|(role, last)| roles.get(role) < Some(last))
        {
            return Err(Error::Metadata);
        }
        self.snapshot = Some(Pin::advance(&self.snapshot, snapshot.version(), raw)?);
        self.roles = roles;
        Ok(())
    }
}

fn bounded<M: Metadata>(bytes: Vec<u8>) -> Result<RawSignedMetadata<Pouf1, M>> {
    if bytes.len() > MAX_METADATA {
        return Err(Error::Limits);
    }
    Ok(RawSignedMetadata::new(bytes))
}

fn described<M: Metadata>(
    fetch: &mut impl FnMut(&str) -> Result<Option<Vec<u8>>>,
    role: &str,
    expected: &MetadataDescription<M>,
) -> Result<RawSignedMetadata<Pouf1, M>> {
    if expected
        .length()
        .is_some_and(|length| length > MAX_METADATA)
    {
        return Err(Error::Limits);
    }
    let path = format!("/metadata/{}.{role}.json", expected.version());
    let raw = bounded(fetch(&path)?.ok_or(Error::Metadata)?)?;
    let bytes = raw.as_bytes();
    if expected
        .length()
        .is_some_and(|length| length != bytes.len())
    {
        return Err(Error::Metadata);
    }
    for (algorithm, hash) in expected.hashes() {
        let matches = match algorithm {
            HashAlgorithm::Sha256 => &Sha256::digest(bytes)[..] == hash.value(),
            HashAlgorithm::Sha512 => &sha2::Sha512::digest(bytes)[..] == hash.value(),
            _ => false,
        };
        if !matches {
            return Err(Error::Metadata);
        }
    }
    Ok(raw)
}

fn roots(
    state: &mut History,
    bootstrap: &[u8],
    fetch: &mut impl FnMut(&str) -> Result<Option<Vec<u8>>>,
) -> Result<Database<Pouf1>> {
    state.check()?;
    if bootstrap.len() > MAX_METADATA {
        return Err(Error::Limits);
    }
    let root = RawSignedMetadata::new(bootstrap.to_vec());
    let mut db = Database::from_trusted_root(&root).map_err(|_| Error::Metadata)?;
    for cached in &state.roots {
        db.update_root(&bounded(cached.as_bytes().to_vec())?)
            .map_err(|_| Error::Metadata)?;
    }
    loop {
        let next = db
            .trusted_root()
            .version()
            .checked_add(1)
            .ok_or(Error::Limits)?;
        let Some(bytes) = fetch(&format!("/metadata/{next}.root.json"))? else {
            return Ok(db);
        };
        if state.roots.len() == MAX_ROOTS {
            return Err(Error::Limits);
        }
        let root = bounded(bytes)?;
        db.update_root(&root).map_err(|_| Error::Metadata)?;
        let text = std::str::from_utf8(root.as_bytes()).map_err(|_| Error::Metadata)?;
        state.roots.push(text.to_owned());
    }
}

pub(crate) fn resolve(
    state: &mut History,
    bootstrap: &[u8],
    fetch: &mut impl FnMut(&str) -> Result<Option<Vec<u8>>>,
) -> Result<Target> {
    let now = Utc::now();
    let mut db = roots(state, bootstrap, fetch)?;
    if !db.trusted_root().consistent_snapshot() || db.trusted_root().expires() <= &now {
        return Err(Error::Metadata);
    }

    // Advance each floor only after that role is verified. Later failures
    // must not allow replay of earlier timestamps or snapshot descriptions.
    let raw = bounded(fetch("/metadata/timestamp.json")?.ok_or(Error::Metadata)?)?;
    let timestamp = db
        .update_timestamp(&now, &raw)
        .map_err(|_| Error::Metadata)?
        .ok_or(Error::Metadata)?;
    if timestamp.snapshot().version() < state.snapshot_version {
        return Err(Error::Metadata);
    }
    state.timestamp = Some(Pin::advance(&state.timestamp, timestamp.version(), &raw)?);
    state.snapshot_version = timestamp.snapshot().version();
    let raw = described(fetch, "snapshot", timestamp.snapshot())?;
    db.update_snapshot(&now, &raw)
        .map_err(|_| Error::Metadata)?;
    let snapshot = db.trusted_snapshot().ok_or(Error::Metadata)?;
    if snapshot.version() != state.snapshot_version || snapshot.expires() <= &now {
        return Err(Error::Metadata);
    }
    state.record_snapshot(snapshot, &raw)?;

    let top = MetadataPath::targets();
    let expected = snapshot.meta().get(&top).ok_or(Error::Metadata)?;
    let raw = described(fetch, "targets", expected)?;
    db.update_targets(&now, &raw).map_err(|_| Error::Metadata)?;
    let targets = db.trusted_targets().ok_or(Error::Metadata)?;
    state.targets = Some(Pin::advance(&state.targets, targets.version(), &raw)?);

    // A direct top-level target cannot replace the publisher's delegation.
    let orbit = MetadataPath::new("orbit").map_err(|_| Error::Metadata)?;
    let path = TargetPath::new(CATALOG).map_err(|_| Error::Metadata)?;
    let [role] = targets.delegations().roles().as_slice() else {
        return Err(Error::Delegation);
    };
    if targets.targets().contains_key(&path)
        || role.name() != &orbit
        || !role.terminating()
        || role.paths().len() != 1
        || !role.paths().contains(&path)
    {
        return Err(Error::Delegation);
    }
    let expected = db
        .trusted_snapshot()
        .and_then(|s| s.meta().get(&orbit))
        .ok_or(Error::Metadata)?;
    let raw = described(fetch, "orbit", expected)?;
    db.update_delegated_targets(&now, &top, &orbit, &raw)
        .map_err(|_| Error::Metadata)?;
    let delegated = db
        .trusted_delegations()
        .get(&orbit)
        .ok_or(Error::Metadata)?;
    state.orbit = Some(Pin::advance(&state.orbit, delegated.version(), &raw)?);
    let target = db
        .target_description_with_start_time(&now, &path)
        .map_err(|_| Error::Delegation)?;
    let length = usize::try_from(target.length()).map_err(|_| Error::Limits)?;
    if length > MAX_CATALOG_BYTES {
        return Err(Error::Limits);
    }
    let sha256 = target
        .hashes()
        .get(&HashAlgorithm::Sha256)
        .and_then(|value| value.value().try_into().ok())
        .ok_or(Error::Metadata)?;
    Ok(Target { length, sha256 })
}

#[cfg(test)]
mod tests;
