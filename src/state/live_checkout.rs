//! A receipt can document a missing checkout for cleanup. Starting work
//! requires the original directory to still exist. Read-only evidence here
//! grants neither trust nor removal. No Git child runs under a spawn fence.
use crate::platform;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DirectoryId {
    pub device: u64,
    pub inode: u64,
    pub birth: Option<(i64, u32)>,
}
const EXPECTED: &str = "HGS_EXPECT_LAUNCH_DIRECTORY_V1";

impl DirectoryId {
    /// A refusal-only constraint on the original detached launch. Never
    /// provides a path, chooses a session or grants permission.
    pub fn guard_launch(&self, command: &mut std::process::Command) -> io::Result<()> {
        command.env(EXPECTED, serde_json::to_string(self)?);
        Ok(())
    }

    /// Validate before child trust preparation and retain the same constraint
    /// for the final check immediately before the terminal is created.
    pub fn check_preparation(path: &Path) -> bool {
        std::env::var_os(EXPECTED)
            .is_none_or(|value| Self::launch_matches(path, value.as_encoded_bytes()))
    }

    pub fn check_launch(path: &Path) -> bool {
        let Some(expected) = std::env::var_os(EXPECTED) else {
            return true;
        };
        std::env::remove_var(EXPECTED);
        Self::launch_matches(path, expected.as_encoded_bytes())
    }

    fn launch_matches(path: &Path, expected: &[u8]) -> bool {
        serde_json::from_slice::<Self>(expected)
            .is_ok_and(|id| Self::capture(path).ok() == Some(Some(id)))
    }

    pub fn capture(path: &Path) -> io::Result<Option<Self>> {
        match Self::present(path) {
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(None)
            }
            result => result,
        }
    }

    fn present(path: &Path) -> io::Result<Option<Self>> {
        if platform::canonical(path)?.as_path() != path {
            return Ok(None);
        }
        let file = platform::no_follow(
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NONBLOCK),
        )
        .open(path)?;
        let (id, meta) = platform::FileIdentity::with_metadata(&file)?;
        let (current, _) = platform::FileIdentity::at(path)?;
        if !meta.is_dir() || (id.device, id.inode) != (current.device, current.inode) {
            return Ok(None);
        }
        let birth = meta
            .created()
            .ok()
            .and_then(|at| match at.duration_since(UNIX_EPOCH) {
                Ok(d) => i64::try_from(d.as_secs())
                    .ok()
                    .map(|seconds| (seconds, d.subsec_nanos())),
                Err(e) => {
                    let d = e.duration();
                    let seconds = i64::try_from(d.as_secs()).ok()?.checked_neg()?;
                    if d.subsec_nanos() == 0 {
                        Some((seconds, 0))
                    } else {
                        Some((seconds.checked_sub(1)?, 1_000_000_000 - d.subsec_nanos()))
                    }
                }
            });

        Ok(Some(Self {
            device: id.device,
            inode: id.inode,
            birth,
        }))
    }

    pub fn matches_owner(&self, owner: &Value) -> bool {
        // Original v1 records can lack this field. Never ignore a malformed
        // or contradictory field, including a partial identity with no birth.
        owner
            .get("checkout_object")
            .is_none_or(|value| *value == serde_json::json!(self))
    }
}

type Result<T> = std::result::Result<T, String>;
pub(crate) struct Pin {
    path: PathBuf,
    file: File,
    version: (u64, u64, u64, i64, i64, i64, i64),
    bytes: Option<Vec<u8>>,
    link: Option<(PathBuf, PathBuf)>,
}
fn version(m: &std::fs::Metadata) -> (u64, u64, u64, i64, i64, i64, i64) {
    (
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )
}
impl Pin {
    pub fn open(path: &Path, directory: bool) -> Result<Self> {
        if platform::canonical(path).map_err(|e| e.to_string())? != path {
            return Err("Owned path is no longer its canonical object".into());
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(
                libc::O_NOFOLLOW | libc::O_NONBLOCK | if directory { libc::O_DIRECTORY } else { 0 },
            )
            .open(path)
            .map_err(|e| e.to_string())?;
        let m = file.metadata().map_err(|e| e.to_string())?;
        if if directory {
            !m.is_dir()
        } else {
            !m.is_file() || m.len() > 16384
        } {
            return Err("Ownership object has an unexpected type or size".into());
        }
        let bytes = if directory {
            None
        } else {
            let mut b = Vec::new();
            (&file)
                .take(16385)
                .read_to_end(&mut b)
                .map_err(|e| e.to_string())?;
            Some(b)
        };
        let pin = Self {
            path: path.into(),
            file,
            version: version(&m),
            bytes,
            link: None,
        };
        if !pin.current() {
            return Err("Ownership changed during its read".into());
        }
        Ok(pin)
    }
    /// Hold the directory and both sides of the Git and owner links.
    /// The caller has already checked the private ownership receipt. Compare
    /// that exact evidence again through the pinned files. The last check at
    /// spawn can now run without spawning Git or taking a repository lock.
    pub fn checkout(
        state: &Path,
        owner: &Value,
        initial_branch: Option<&str>,
    ) -> Result<Vec<Self>> {
        let path = |key: &str| {
            owner[key]
                .as_str()
                .map(Path::new)
                .ok_or("Missing checkout identity")
        };
        let folder = path("path")?;
        let common = path("common_dir")?;
        let metadata = path("metadata")?;
        let state = platform::canonical(state).map_err(|e| e.to_string())?;
        let receipt = super::worktree_lifecycle::receipt_path_in(&state, common, folder);
        let folder_pin = Self::open(folder, true)?;
        let mut git = Self::open(&folder.join(".git"), false)?;
        let entry = Self::open(metadata, true)?;
        let mut backlink = Self::open(&metadata.join("gitdir"), false)?;
        let mut shared = Self::open(&metadata.join("commondir"), false)?;
        let private = Self::open(&receipt, false)?;
        let marker = Self::open(&metadata.join("zerus-owner.json"), false)?;
        if !DirectoryId::capture(folder)
            .map_err(|e| e.to_string())?
            .is_some_and(|id| id.matches_owner(owner))
            || !git.links_to(folder, "gitdir: ", metadata)
            || !backlink.links_to(metadata, "", &folder.join(".git"))
            || !shared.links_to(metadata, "", common)
            || ![&private, &marker].iter().all(|p| {
                serde_json::from_slice::<Value>(p.bytes.as_deref().unwrap_or_default())
                    .as_ref()
                    .ok()
                    == Some(owner)
            })
        {
            return Err("Checkout ownership changed".into());
        }
        let mut pins = vec![folder_pin, git, entry, backlink, shared, private, marker];
        if let Some(branch) = initial_branch {
            let head = Self::open(&metadata.join("HEAD"), false)?;
            if owner["branch"] != branch
                || head.line() != Some(format!("ref: refs/heads/{branch}").as_str())
            {
                return Err("Checkout branch changed".into());
            }
            pins.push(head);
        }
        if !pins.iter().all(Self::current) {
            return Err("Checkout changed while pinning ownership".into());
        }
        Ok(pins)
    }

    fn line(&self) -> Option<&str> {
        let text = std::str::from_utf8(self.bytes.as_deref()?).ok()?;
        Some(text.strip_suffix('\n').unwrap_or(text))
    }

    fn links_to(&mut self, base: &Path, prefix: &str, target: &Path) -> bool {
        let Some(value) = self
            .line()
            .and_then(|line| line.strip_prefix(prefix))
            .filter(|s| !s.is_empty())
        else {
            return false;
        };
        // Git's link bytes can stay unchanged while a parent alias moves.
        self.link = Some((base.join(value), target.into()));
        self.current()
    }

    pub fn current(&self) -> bool {
        if self
            .link
            .as_ref()
            .is_some_and(|(path, target)| platform::canonical(path).as_ref().ok() != Some(target))
            || platform::canonical(&self.path).as_ref().ok() != Some(&self.path)
        {
            return false;
        }
        let Ok(m) = std::fs::symlink_metadata(&self.path) else {
            return false;
        };
        // Directory content changes are ordinary; only replacement matters.
        if self.bytes.is_none() {
            return m.is_dir() && (m.dev(), m.ino()) == (self.version.0, self.version.1);
        }
        if version(&m) != self.version
            || !self
                .file
                .metadata()
                .is_ok_and(|m| version(&m) == self.version)
        {
            return false;
        }
        let mut bytes = Vec::new();
        use std::os::unix::fs::FileExt;
        let mut buf = [0; 16385];
        if let Ok(n) = self.file.read_at(&mut buf, 0) {
            bytes.extend_from_slice(&buf[..n]);
        } else {
            return false;
        }
        self.bytes.as_ref() == Some(&bytes)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_retargeted_alias_invalidates_an_unchanged_git_link() {
        let temp = tempfile::tempdir().unwrap();
        let root = platform::canonical(temp.path()).unwrap();
        let alias = root.join("alias");
        let target = root.join("metadata");
        std::fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        let path = root.join(".git");
        std::fs::write(&path, "gitdir: alias\n").unwrap();
        let mut git = Pin::open(&path, false).unwrap();
        assert!(git.links_to(&root, "gitdir: ", &target));
        std::fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        assert!(!git.current());
    }
    #[test]
    fn missing_replaced_or_rewritten_ownership_objects_invalidate_the_pin() {
        let temp = tempfile::tempdir().unwrap();
        let root = platform::canonical(temp.path()).unwrap();
        let path = root.join("owner.json");
        std::fs::write(&path, b"owner-1").unwrap();
        let pin = Pin::open(&path, false).unwrap();
        assert!(pin.current());
        std::fs::rename(&path, root.join("original.json")).unwrap();
        std::fs::write(&path, b"owner-1").unwrap();
        assert!(!pin.current());
        let pin = Pin::open(&path, false).unwrap();
        std::fs::write(&path, b"owner-2").unwrap();
        assert!(!pin.current());
        let pin = Pin::open(&path, false).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(!pin.current());
        assert!(Pin::open(&path, false).is_err());
    }
    #[test]
    fn launch_evidence_matches_the_original_directory_only() {
        let temp = tempfile::tempdir().unwrap();
        let root = platform::canonical(temp.path()).unwrap();
        let path = root.join("source");
        std::fs::create_dir(&path).unwrap();
        let mut command = std::process::Command::new("hgs");
        DirectoryId::capture(&path)
            .unwrap()
            .unwrap()
            .guard_launch(&mut command)
            .unwrap();
        let (_, expected) = command.get_envs().next().unwrap();
        let bytes = expected.unwrap().as_encoded_bytes();
        assert!(DirectoryId::launch_matches(&path, bytes));
        assert!(!DirectoryId::launch_matches(&path, b"null"));
        std::fs::rename(&path, root.join("moved")).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(!DirectoryId::launch_matches(&path, bytes));
    }

    #[test]
    fn replacing_the_checkout_directory_is_refused_but_ordinary_edits_are_allowed() {
        let temp = tempfile::tempdir().unwrap();
        let root = platform::canonical(temp.path()).unwrap();
        let path = root.join("checkout");
        std::fs::create_dir(&path).unwrap();
        let pin = Pin::open(&path, true).unwrap();
        std::fs::write(path.join("file"), b"edit").unwrap();
        assert!(pin.current());
        std::fs::rename(&path, root.join("old-checkout")).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(!pin.current());
    }
}
