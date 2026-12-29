//! Portable profiles name package versions. A reference grants no access to
//! the package store and never carries an installable manifest.
use super::{Settings, LIST, WITH_PACKAGES};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const V1_BYTES: usize = 8 << 10;
const V2_BYTES: usize = 16 << 10;

// Keep this closed list aligned with the package contract. The desktop tests
// exercise its real manifest validator without introducing it into core.
const PERMISSIONS: &[&str] = &[
    "overview.attention.read/1",
    "overview.active.read/1",
    "overview.all.read/1",
    "overview.offline.read/1",
    "sessions.view.render/1",
    "session.progress.render/1",
    "session.subagents.render/1",
    "activity.breakdown.render/1",
    "activity.groups.render/1",
    "activity.counts.render/1",
    "teams.progress.render/1",
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Library {
    schema: u8,
    profiles: Vec<Profile>,
}

// The UI owns validation of the current control inventory and permutations.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Profile {
    schema: u8,
    name: String,
    extensions: BTreeMap<String, bool>,
    launchers: BTreeMap<String, bool>,
    options: BTreeMap<String, Value>,
    launcher_order: Option<Vec<String>>,
    plan_order: Vec<String>,
    overview: Overview,
    packages: Vec<ExtensionPackageRef>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Overview {
    order: Vec<String>,
    wide: BTreeMap<String, bool>,
    hidden: BTreeMap<String, bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionPackageRef {
    pub id: String,
    pub version: String,
    pub digest: String,
    pub permissions: Vec<String>,
}

impl ExtensionPackageRef {
    /// Validate the portable envelope and package pins without opening any
    /// settings store. Layout compatibility remains a desktop concern.
    pub fn from_profile(text: &str) -> Option<Vec<Self>> {
        if text.len() > V2_BYTES {
            return None;
        }
        let profile: Profile = serde_json::from_str(text).ok()?;
        let original: Value = serde_json::from_str(text).ok()?;
        (profile.valid() && original == serde_json::to_value(&profile).ok()?)
            .then_some(profile.packages)
    }

    pub fn valid(&self) -> bool {
        let label = |s: &str| {
            (1..=40).contains(&s.len())
                && s.as_bytes()[0].is_ascii_lowercase()
                && !s.ends_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        let mut permissions = BTreeSet::new();
        self.id.len() <= 96
            && self.id.contains('.')
            && self.id.split('.').all(label)
            && self.version.split('.').count() == 3
            && self
                .version
                .split('.')
                .all(|part| part.parse::<u32>().is_ok_and(|n| n.to_string() == part))
            && self.digest.len() == 64
            && self
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && (1..=4).contains(&self.permissions.len())
            && self
                .permissions
                .iter()
                .all(|p| PERMISSIONS.contains(&p.as_str()) && permissions.insert(p))
    }
}

impl Profile {
    fn valid(&self) -> bool {
        let mut ids = BTreeSet::new();
        self.schema == 2
            && !self.name.trim().is_empty()
            && self.options.values().all(|v| v.is_boolean() || v.is_u64())
            && (1..=16).contains(&self.packages.len())
            && self.packages.iter().all(|p| p.valid() && ids.insert(&p.id))
    }
}

pub(super) fn library(text: &str) -> Option<Value> {
    let data: Library = serde_json::from_str(text).ok()?;
    let mut names = BTreeSet::new();
    if data.schema != 2 || data.profiles.len() > 12 {
        return None;
    }
    for profile in &data.profiles {
        if !profile.valid() || !names.insert(&profile.name) {
            return None;
        }
    }
    // Exclude positional arrays in place of objects and missing null fields.
    let original = serde_json::from_str::<Value>(text).ok()?;
    (original == serde_json::to_value(&data).ok()?).then_some(original)
}

impl Settings {
    /// Export the selected profile alone, using only the library belonging
    /// to its requested schema. All sizes include the final line break.
    pub fn extension_profile_for_export(&self, requested: &str) -> Option<Vec<u8>> {
        if requested.len() > V2_BYTES {
            return None;
        }
        let selection: Value = serde_json::from_str(requested).ok()?;
        let (saved, limit) = match selection["schema"].as_u64()? {
            1 if requested.len() <= V1_BYTES && selection.get("packages").is_none() => {
                let saved: Value = serde_json::from_str(&self.text(LIST)).ok()?;
                (saved, V1_BYTES)
            }
            2 => {
                // Recheck the requested object before comparing decoded values.
                serde_json::from_str::<Profile>(requested).ok()?;
                (library(&self.text(WITH_PACKAGES))?, V2_BYTES)
            }
            _ => return None,
        };
        let profiles = saved["profiles"].as_array()?;
        if saved["schema"] != selection["schema"]
            || profiles.len() > 12
            || !selection["name"].is_string()
            || !profiles.contains(&selection)
        {
            return None;
        }
        let mut bytes = serde_json::to_vec_pretty(&selection).ok()?;
        bytes.push(b'\n');
        (bytes.len() <= limit).then_some(bytes)
    }
}
