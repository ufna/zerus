//! A kit contains only the reviewed profile and current manifests, in pin
//! order. The private store verifies the manifest digests before returning.
use super::{Error, Manifest, Packages, Result, LIMIT, WORK};
use serde::Serialize;
use serde_json::Value;
use zerus_client_core::settings::Settings;

const KIT_LIMIT: usize = 1 << 20;

#[derive(Serialize)]
struct Kit<'a> {
    schema: u8,
    kind: &'static str,
    profile: &'a Value,
    packages: Vec<&'a Manifest>,
}

impl Packages {
    pub(in crate::settings) fn kit_for_export(
        &self,
        settings: &Settings,
        requested: &str,
        revision: u64,
    ) -> Result<Vec<u8>> {
        let _permit = WORK.try_acquire().map_err(|_| Error::Limit)?;
        // This verifies the saved selection and enforces the 16 KiB bound on
        // both the request and its formatted profile, including UTF-8 bytes.
        let selected = settings
            .extension_profile_for_export(requested)
            .ok_or(Error::Invalid)?;
        let profile: Value = serde_json::from_slice(&selected).map_err(|_| Error::Invalid)?;
        if profile["schema"] != 2 {
            return Err(Error::Invalid);
        }
        let pins = profile["packages"].as_array().ok_or(Error::Invalid)?;
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(Error::Stale);
        }
        let mut packages = Vec::with_capacity(pins.len());
        for pin in pins {
            let installed = snapshot
                .packages
                .iter()
                .find(|item| pin["id"] == item.manifest.id())
                .ok_or(Error::Stale)?;
            // A v1 kit cannot preserve the publisher's signature.
            if installed.publisher_key.is_some() {
                return Err(Error::Publisher);
            }
            let raw = installed.manifest.canonical_json()?;
            if raw.len() > LIMIT {
                return Err(Error::Limit);
            }
            let manifest: Value = serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
            if pin["digest"] != installed.digest
                || pin["version"] != manifest["version"]
                || pin["permissions"] != manifest["permissions"]
            {
                return Err(Error::Stale);
            }
            packages.push(&installed.manifest);
        }
        let mut bytes = serde_json::to_vec(&Kit {
            schema: 1,
            kind: "zerus.extension-kit",
            profile: &profile,
            packages,
        })
        .map_err(|_| Error::Invalid)?;
        bytes.push(b'\n');
        if bytes.len() > KIT_LIMIT {
            return Err(Error::Limit);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
