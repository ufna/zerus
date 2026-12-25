//! Schema 1 describes built-in projections. No manifest field supplies text to
//! render, a reader implementation, or an address to open.
use super::{Error, Result, LIMIT};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const SLOT: &str = "overview.metric/1";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub(super) manifest: Manifest,
    pub(super) digest: String,
}

// This field order is also the wire order for canonical SHA-256 digests.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    schema: u32,
    pub id: String,
    version: String,
    requires: Requires,
    contributes: Vec<Contribution>,
    permissions: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Requires {
    extensions: u32,
    features: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Contribution {
    id: String,
    slot: String,
    query: String,
    scope: String,
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn label(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.as_bytes()[0].is_ascii_lowercase()
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Manifest {
    pub fn version(&self) -> Result<[u32; 3]> {
        let mut parts = self.version.split('.');
        let mut version = [0; 3];
        for component in &mut version {
            let digits = parts.next().ok_or(Error::Version)?;
            if (digits.len() > 1 && digits.starts_with('0'))
                || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(Error::Version);
            }
            *component = digits.parse().map_err(|_| Error::Version)?;
        }
        if parts.next().is_some() {
            return Err(Error::Version);
        }
        Ok(version)
    }

    fn validate(&self) -> Result<()> {
        if self.schema != 1 || self.requires.extensions != 1 {
            return Err(Error::Incompatible);
        }
        if self.id.len() > 96
            || !self.id.contains('.')
            || !self.id.split('.').all(label)
            || self.contributes.is_empty()
        {
            return Err(Error::Invalid);
        }
        self.version()?;
        if self.contributes.len() > 4 {
            return Err(Error::Limit);
        }
        let mut ids = BTreeSet::new();
        let mut features = vec![SLOT];
        let mut permissions = Vec::new();
        for item in &self.contributes {
            if item.slot != SLOT || item.scope != "selection" {
                return Err(Error::Incompatible);
            }
            if !label(&item.id) || !ids.insert(&item.id) || features.contains(&item.query.as_str())
            {
                return Err(Error::Invalid);
            }
            permissions.push(match item.query.as_str() {
                "overview.attention/1" => "overview.attention.read/1",
                "overview.active/1" => "overview.active.read/1",
                "overview.all/1" => "overview.all.read/1",
                "overview.offline/1" => "overview.offline.read/1",
                _ => return Err(Error::Incompatible),
            });
            features.push(&item.query);
        }
        if self.requires.features != features {
            return Err(Error::Incompatible);
        }
        if self.permissions != permissions {
            return Err(Error::Permissions);
        }
        Ok(())
    }

    pub(super) fn digest(&self) -> Result<String> {
        self.validate()?;
        Ok(digest(
            &serde_json::to_vec(self).map_err(|_| Error::Invalid)?,
        ))
    }
}

impl Preview {
    pub(super) fn parse(text: &str) -> Result<Self> {
        if text.len() > LIMIT {
            return Err(Error::Limit);
        }
        // Decode the original string into strict structs first. Going through
        // Value would silently collapse duplicate keys. The shape comparison
        // also excludes serde's positional-array representation of structs.
        let manifest: Manifest = serde_json::from_str(text).map_err(|_| Error::Invalid)?;
        let digest = manifest.digest()?;
        if serde_json::from_str::<serde_json::Value>(text).map_err(|_| Error::Invalid)?
            != serde_json::to_value(&manifest).map_err(|_| Error::Invalid)?
        {
            return Err(Error::Invalid);
        }
        Ok(Self { manifest, digest })
    }

    pub(super) fn verify(&self) -> Result<()> {
        if self.manifest.digest()? != self.digest {
            return Err(Error::Storage);
        }
        Ok(())
    }

    pub(super) fn pinned(text: &str, id: &str, expected: &str) -> Result<Self> {
        let package = Self::parse(text)?;
        if package.manifest.id != id || package.digest != expected {
            return Err(Error::Stale);
        }
        Ok(package)
    }
}
