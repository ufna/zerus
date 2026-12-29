//! A placement policy for the existing blank-session operation. Only the
//! host selects the sibling, branch and commit. No Git data enters the guest.
use super::storage;
use crate::state::{
    live_checkout::{DirectoryId, Pin},
    worktree_requests, worktrees,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Worktree {
    pub folder: String,
    pub branch: String,
    pub base: String,
    pub common: String,
    common_directory: DirectoryId,
    parent_directory: DirectoryId,
}

fn identity(path: &Path) -> Option<DirectoryId> {
    if path.canonicalize().ok()? != path {
        return None;
    }
    DirectoryId::capture(path).ok()?
}

fn git(path: &Path, args: &[&str]) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    String::from_utf8(worktrees::git(path, args, deadline).ok()?).ok()
}

pub(crate) struct Checkout {
    pub directory: DirectoryId,
    pub pins: Vec<Pin>,
    pub owner: serde_json::Value,
}

impl Worktree {
    pub fn prepare(source: &str, token: Uuid) -> Option<Self> {
        let path = Path::new(source);
        let parent = path.parent()?;
        let parent_directory = identity(parent)?;
        let branch = format!("work-{:.8}", token.to_string());
        let folder = format!("{source}-{branch}");
        if !Path::new(&folder)
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return None;
        }
        // Bounded local metadata only. Require the exact repository
        // root to avoid silently changing the meaning of a subfolder.
        let output = git(
            path,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-common-dir",
                "--show-ref-format",
                "--verify",
                "HEAD^{commit}",
            ],
        )?;
        let mut lines = output.strip_suffix('\n')?.split('\n');
        if lines.next()? != source {
            return None;
        }
        let common = lines.next()?.to_owned();
        // The spawn fence holds the new loose ref through exec. Never
        // offer an effect on a repository where it cannot do that.
        if lines.next()? != "files" {
            return None;
        }
        let base = lines.next()?.to_owned();
        if lines.next().is_some() {
            return None;
        }
        let common_directory = identity(Path::new(&common))?;
        let reference = format!("refs/heads/{branch}");
        if !git(
            path,
            &[
                "for-each-ref",
                "--count=1",
                "--format=%(refname)",
                &reference,
            ],
        )?
        .is_empty()
        {
            return None;
        }
        Some(Self {
            folder,
            branch,
            base,
            common,
            common_directory,
            parent_directory,
        })
    }

    pub fn valid(&self, source: &str, token: Uuid) -> bool {
        source != "/"
            && self.branch == format!("work-{:.8}", token.to_string())
            && self.folder == format!("{source}-{}", self.branch)
            && Path::new(&self.common).is_absolute()
            && matches!(self.base.len(), 40 | 64)
            && self
                .base
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            && !self.base.bytes().all(|c| c == b'0')
    }

    pub fn pins(&self) -> Option<[Pin; 2]> {
        let common = Path::new(&self.common);
        let parent = Path::new(&self.folder).parent()?;
        let pins = [Pin::open(common, true).ok()?, Pin::open(parent, true).ok()?];
        (identity(common)? == self.common_directory
            && identity(parent)? == self.parent_directory
            && pins.iter().all(Pin::current))
        .then_some(pins)
    }

    /// The branch is new. Never copy uncommitted changes or resolve a moving
    /// ref at checkout time. Use the original receipt protocol with a private
    /// request UUID independent of the public token and launch ID.
    pub fn arguments(&self, source: &str, request: Uuid) -> Vec<String> {
        [
            "--path",
            source,
            "--common-dir",
            &self.common,
            "--branch",
            &self.branch,
            "--base",
            &self.base,
            "--destination",
            &self.folder,
            "--request-id",
            &request.to_string(),
            "--json",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    /// Reopen the original request by UUID, never by folder name. The owner
    /// in that receipt must still match both the private and Git copies.
    /// Later work may legitimately change the branch or advance HEAD.
    pub fn checkout(&self, source: &str, request: Uuid, initial: bool) -> Option<Checkout> {
        let mut pins = Vec::from(self.pins()?);
        let id = request.to_string();
        let receipt = worktree_requests::original_receipt(&id).ok()??;
        let args = serde_json::to_vec(&self.arguments(source, request)).ok()?;
        let fingerprint = format!("{:x}", Sha256::digest(args));
        let owner = &receipt["creation_owner"];
        if receipt["schema"] != 1
            || receipt["status"] != "created"
            || receipt["request_id"] != id
            || receipt["fingerprint"] != fingerprint
            || receipt["managed_cleanup"] != true
            || receipt["effects_started"] != true
            || receipt["path"] != self.folder
            || receipt["common_dir"] != self.common
            || receipt["branch"] != self.branch
            || receipt["head"] != self.base
            || receipt["base"] != self.base
            || owner["version"] != 1
            || owner["common_dir"] != self.common
            || owner["path"] != self.folder
            || owner["head"] != self.base
            || owner["branch"] != self.branch
            || !owner["id"].as_str().is_some_and(|s| {
                Uuid::parse_str(s).is_ok_and(|v| !v.is_nil() && v.to_string() == s)
            })
        {
            return None;
        }
        let path = Path::new(&self.folder);
        let directory = identity(path)?;
        if owner["checkout_object"] != serde_json::json!(directory) {
            return None;
        }
        pins.extend(
            Pin::checkout(
                &storage::root(),
                owner,
                initial.then_some(self.branch.as_str()),
            )
            .ok()?,
        );
        if initial {
            // Hold the newly written ref as well as HEAD through the final
            // spawn guard. A repack or a branch move here needs review.
            let reference = Path::new(&self.common)
                .join("refs/heads")
                .join(&self.branch);
            pins.push(Pin::open(&reference, false).ok()?);
            if git(path, &["rev-parse", "--verify", "HEAD^{commit}"])?.strip_suffix('\n')?
                != self.base
            {
                return None;
            }
        }
        pins.iter().all(Pin::current).then(|| Checkout {
            directory,
            pins,
            owner: owner.clone(),
        })
    }
}
