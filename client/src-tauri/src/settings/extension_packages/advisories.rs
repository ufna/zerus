//! An advisory follows the bytes it describes, not the package name. It is
//! independent of the update floor. Viewing a file never commits an edition.
use super::{Error, Installed, Publisher, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Notice {
    pub(super) digest: String,
    sequence: u32,
}

impl Installed {
    pub(super) fn withdrawn(&self) -> bool {
        self.advisories
            .iter()
            .any(|notice| notice.digest == self.digest)
    }

    fn copy_manifest(&self, digest: &str) -> Option<&super::Manifest> {
        if self.digest == digest {
            return Some(&self.manifest);
        }
        self.previous
            .as_ref()
            .filter(|p| p.digest == digest)
            .map(|p| &p.manifest)
    }

    pub(super) fn check_advisories(&self) -> Result<()> {
        if self.advisories.len() > 2
            || (!self.advisories.is_empty() && self.publisher_key.is_none())
            || self
                .advisories
                .iter()
                .any(|n| n.sequence == 0 || self.copy_manifest(&n.digest).is_none())
            || self
                .advisories
                .windows(2)
                .any(|pair| pair[0].digest == pair[1].digest)
        {
            return Err(Error::Storage);
        }
        Ok(())
    }

    // Only called with verified catalog data under the package writer, after
    // checking the installed key, revision, current digest and edition floor.
    pub(super) fn record_notice(&mut self, publisher: &Publisher, digest: &str) -> Result<bool> {
        let Some(edition) = &publisher.edition else {
            return Ok(false);
        };
        let Some(manifest) = self.copy_manifest(digest) else {
            return Ok(false);
        };
        let [major, minor, patch] = manifest.version()?;
        let version = format!("{major}.{minor}.{patch}");
        if !publisher
            .withdrawn
            .iter()
            .any(|pin| pin.id == manifest.id() && pin.version == version && pin.digest == digest)
        {
            return Ok(false);
        }
        if let Some(notice) = self.advisories.iter_mut().find(|n| n.digest == digest) {
            if notice.sequence >= edition.sequence {
                return Ok(false);
            }
            notice.sequence = edition.sequence;
        } else {
            self.advisories.push(Notice {
                digest: digest.to_owned(),
                sequence: edition.sequence,
            });
        }
        Ok(true)
    }
}
