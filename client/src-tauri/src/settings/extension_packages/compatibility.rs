//! Keep authenticated documents intact. Only these IPC projections separate
//! unavailable offers and suppress enabled flags on an older host.
use super::{Catalog, Error, Installed, Manifest, Preview, Result, Snapshot};
use serde::Serialize;
use zerus_extension_contract::{slot_contracts, SlotContract, SlotRequirement, Withdrawal};

#[tauri::command]
pub fn extension_package_contracts() -> &'static [SlotContract] {
    slot_contracts()
}

fn mismatch(manifest: &Manifest) -> Result<Option<SlotRequirement>> {
    Ok(manifest
        .slot_requirements()?
        .into_iter()
        .find(|row| !row.compatible()))
}

pub(super) fn inspect(text: &str) -> Result<Preview> {
    let candidate = Preview::for_catalog(text).map_err(|error| {
        // Expose only host-defined permission constants. Never echo values
        // from the rejected manifest, JSON paths or parser messages.
        if error == zerus_extension_contract::Error::Permissions {
            if let Some(permissions) = serde_json::from_str::<Manifest>(text).ok().and_then(|m| {
                zerus_extension_contract::requirements(m.contributions())
                    .ok()
                    .map(|r| r.permissions)
            }) {
                return Error::Expected { permissions };
            }
        }
        Error::from(error)
    })?;
    if let Some(reason) = mismatch(&candidate.manifest)? {
        return Err(Error::Unsupported(reason));
    }
    Ok(candidate)
}

#[derive(Debug, Serialize)]
struct Unavailable {
    #[serde(flatten)]
    pin: Withdrawal,
    #[serde(flatten)]
    reason: SlotRequirement,
}

#[derive(Debug, Serialize)]
pub struct CatalogView {
    schema: u32,
    kind: &'static str,
    namespace: String,
    pub(super) packages: Vec<Preview>,
    pub(super) withdrawn: Vec<Withdrawal>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unavailable: Vec<Unavailable>,
}

impl TryFrom<Catalog> for CatalogView {
    type Error = Error;

    fn try_from(catalog: Catalog) -> Result<Self> {
        let mut packages = Vec::new();
        let mut unavailable = Vec::new();
        for entry in catalog.packages {
            if let Some(reason) = mismatch(&entry.manifest)? {
                unavailable.push(Unavailable {
                    pin: entry.into(),
                    reason,
                });
            } else {
                packages.push(entry);
            }
        }
        Ok(Self {
            schema: 1,
            kind: "zerus-extension-catalog",
            namespace: catalog.namespace,
            packages,
            withdrawn: catalog.withdrawn,
            unavailable,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Paused {
    #[serde(flatten)]
    reason: SlotRequirement,
    was_enabled: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstalledView {
    #[serde(flatten)]
    item: Installed,
    #[serde(skip_serializing_if = "Option::is_none")]
    incompatible: Option<Paused>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rollback_incompatible: Option<SlotRequirement>,
}

#[derive(Serialize)]
pub struct PackageView {
    revision: u64,
    packages: Vec<InstalledView>,
}

impl Snapshot {
    pub(super) fn project(self) -> Result<PackageView> {
        let mut packages = Vec::with_capacity(self.packages.len());
        for mut item in self.packages {
            let incompatible = mismatch(&item.manifest)?.map(|reason| Paused {
                reason,
                was_enabled: std::mem::take(&mut item.enabled),
            });
            let rollback_incompatible = match &item.previous {
                Some(previous) => mismatch(&previous.manifest)?,
                None => None,
            };
            packages.push(InstalledView {
                item,
                incompatible,
                rollback_incompatible,
            });
        }
        Ok(PackageView {
            revision: self.revision,
            packages,
        })
    }
}
