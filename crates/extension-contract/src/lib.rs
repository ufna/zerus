//! Schema 1 describes built-in projections. A host may show validated IDs
//! and short view titles. A manifest cannot supply code or an address to open.
//!
//! Use [`Preview::parse`] on the original JSON text. Serde decoding is for
//! stored records, which must be rechecked with [`Preview::verify`] or
//! [`Manifest::digest`] before use. This crate performs no I/O.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

mod activity;
pub mod board;
mod catalog;
mod contracts;
mod edition;
mod engine;
pub mod incidents;
mod index;
mod signed;
mod widget;
mod workflow;
pub use activity::{ActivityGroup, ActivityRules, ACTIVITY_KINDS};
pub use catalog::{Catalog, Withdrawal, MAX_CATALOG_BYTES, MAX_CATALOG_PACKAGES, MAX_WITHDRAWALS};
pub use contracts::{
    compatibility, slot_contracts, QueryContract, SlotContract, SlotRequirement,
    BOARD_WORKFLOW_SINCE, TEAM_ENGINE_SINCE, TOOL_PERCENTAGE_SINCE,
};
pub use edition::{
    verify_catalog_target, verify_signed_catalog, CatalogCheckpoint, CatalogEdition,
    MAX_EDITION_SPAN, MAX_EDITION_TIME,
};
pub use engine::{Engine, EngineView};
pub use index::{
    verify_index, verify_index_history, ExtensionIndex, INDEX_PAGE_SIZE, MAX_INDEX_BYTES,
    MAX_INDEX_ITEMS, MAX_INDEX_PAGE_BYTES, MAX_INDEX_PUBLISHERS,
};
pub use signed::{valid_publisher_key, SignedCatalog};
pub use widget::{Widget, WidgetRow, WidgetView};
pub use workflow::{Workflow, WorkflowStage};

pub const MAX_BYTES: usize = 64 << 10;
/// A complete manifest escaped inside a retained Activity projection request
/// plus the bounded selection and checkpoint. Replies keep their own limit.
pub const ACTIVITY_REQUEST_BYTES: usize = 2 * MAX_BYTES + (8 << 10);
pub const MAX_CONTRIBUTIONS: usize = 4;
pub const MAX_ID_BYTES: usize = 96;
const OVERVIEW: &str = "overview.metric/1";
const VIEW: &str = "sessions.view/1";
const INSPECTOR: &str = "session.inspector/1";
const GROUPS: &str = "activity.groups/1";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Error {
    Invalid,
    Incompatible,
    Permissions,
    Version,
    Limit,
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub manifest: Manifest,
    pub digest: String,
}

// This field order is also the wire order for canonical SHA-256 digests.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    schema: u32,
    id: String,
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
    #[serde(
        default,
        deserialize_with = "contracts::present",
        skip_serializing_if = "Option::is_none"
    )]
    minimum: Option<Vec<contracts::Minimum>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Contribution {
    pub id: String,
    pub slot: String,
    pub query: String,
    pub scope: String,
    // Absent rules must stay absent in the canonical bytes of older packages.
    #[serde(
        default,
        deserialize_with = "activity::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub rules: Option<ActivityRules>,
    #[serde(
        default,
        deserialize_with = "workflow::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub workflow: Option<Workflow>,
    #[serde(
        default,
        deserialize_with = "engine::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub engine: Option<Engine>,
    #[serde(
        default,
        deserialize_with = "widget::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub widget: Option<Widget>,
}

/// A host can also derive these declarations for an authoring tool. The
/// manifest must carry the exact same ordered lists, without extra grants.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Requirements<'a> {
    pub features: Vec<&'a str>,
    pub permissions: Vec<&'static str>,
}

pub fn requirements(items: &[Contribution]) -> Result<Requirements<'_>> {
    if items.is_empty() {
        return Err(Error::Invalid);
    }
    if items.len() > MAX_CONTRIBUTIONS {
        return Err(Error::Limit);
    }
    let mut ids = BTreeSet::new();
    let mut features = Vec::new();
    let mut queries = Vec::new();
    let mut permissions = Vec::new();
    for item in items {
        if item.scope != "selection" {
            return Err(Error::Incompatible);
        }
        let query = item.query.as_str();
        let slot = item.slot.as_str();
        if !label(&item.id) || !ids.insert(&item.id) || queries.contains(&query) {
            return Err(Error::Invalid);
        }
        let permission = contracts::lookup(slot, query)?.1.permission;
        match (query, &item.rules) {
            (GROUPS, Some(rules)) => rules.validate()?,
            (GROUPS, None) | (_, Some(_)) => return Err(Error::Invalid),
            (_, None) => {}
        }
        match (query, &item.widget) {
            (Widget::QUERY, Some(widget)) => widget.validate()?,
            (Widget::QUERY, None) | (_, Some(_)) => return Err(Error::Invalid),
            (_, None) => {}
        }
        if let Some(workflow) = &item.workflow {
            if query != board::WORKSPACE {
                return Err(Error::Invalid);
            }
            if let Some(engine) = &item.engine {
                engine.validate(workflow)?;
            } else {
                workflow.validate()?;
            }
        } else if item.engine.is_some() {
            return Err(Error::Invalid);
        }
        if !features.contains(&slot) {
            features.push(slot);
        }
        if !permissions.contains(&permission) {
            permissions.push(permission);
        }
        queries.push(query);
    }
    features.extend(queries);
    Ok(Requirements {
        features,
        permissions,
    })
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn label(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.as_bytes()[0].is_ascii_lowercase()
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn version_parts(text: &str) -> Result<[u32; 3]> {
    let mut parts = text.split('.');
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

impl Manifest {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn contributions(&self) -> &[Contribution] {
        &self.contributes
    }

    pub fn version(&self) -> Result<[u32; 3]> {
        version_parts(&self.version)
    }

    pub fn validate(&self) -> Result<()> {
        if self
            .slot_requirements()?
            .iter()
            .all(SlotRequirement::compatible)
        {
            Ok(())
        } else {
            Err(Error::Incompatible)
        }
    }

    fn validate_declarations(&self) -> Result<()> {
        if self.schema != 1 || self.requires.extensions != 1 {
            return Err(Error::Incompatible);
        }
        if self.id.len() > MAX_ID_BYTES || !self.id.contains('.') || !self.id.split('.').all(label)
        {
            return Err(Error::Invalid);
        }
        self.version()?;
        let derived = requirements(&self.contributes)?;
        if self.requires.features != derived.features {
            return Err(Error::Incompatible);
        }
        if self.permissions != derived.permissions {
            return Err(Error::Permissions);
        }
        Ok(())
    }

    /// Compact schema-order JSON. A value map may reorder keys.
    pub fn canonical_json(&self) -> Result<Vec<u8>> {
        self.validate()?;
        serde_json::to_vec(self).map_err(|_| Error::Invalid)
    }

    /// Verify the schema, all grants and version constraints, but permit a
    /// higher minor for inert storage and catalog signing. Never authorizes use.
    pub fn declared_digest(&self) -> Result<String> {
        self.slot_requirements()?;
        Ok(digest(
            &serde_json::to_vec(self).map_err(|_| Error::Invalid)?,
        ))
    }

    pub fn digest(&self) -> Result<String> {
        Ok(digest(&self.canonical_json()?))
    }
}

impl Preview {
    fn decode(text: &str) -> Result<Manifest> {
        if text.len() > MAX_BYTES {
            return Err(Error::Limit);
        }
        // Decode the original string into strict structs first. Going through
        // Value would silently collapse duplicate keys. The shape comparison
        // also excludes serde's positional-array representation of structs.
        let manifest: Manifest = serde_json::from_str(text).map_err(|_| Error::Invalid)?;
        if serde_json::from_str::<serde_json::Value>(text).map_err(|_| Error::Invalid)?
            != serde_json::to_value(&manifest).map_err(|_| Error::Invalid)?
        {
            return Err(Error::Invalid);
        }
        Ok(manifest)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let manifest = Self::decode(text)?;
        let digest = manifest.digest()?;
        Ok(Self { manifest, digest })
    }

    /// Catalogs can carry an authenticated, non-runnable offer. Always
    /// validate the individual package against this host before admission.
    pub fn for_catalog(text: &str) -> Result<Self> {
        let manifest = Self::decode(text)?;
        let digest = manifest.declared_digest()?;
        Ok(Self { manifest, digest })
    }

    pub fn verify(&self) -> Result<()> {
        if self.manifest.digest()? != self.digest {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
