use super::{Change, Error, Result, Snapshot, LIMIT, MAX_PACKAGES, MAX_REVISION};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};
use zerus_client_core::fsx;

#[derive(Clone)]
pub struct Packages {
    path: PathBuf,
    repository: PathBuf,
}

// The checksum covers activation and rollback state too. It detects accidental
// corruption. Verifying a catalog at write time is separate from local storage.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Disk {
    schema: u8,
    snapshot: Snapshot,
    checksum: String,
}

pub(super) fn checksum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(unix)]
fn private_file(file: &File, limit: u64) -> Result<u64> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().map_err(|_| Error::Storage)?;
    if !m.is_file()
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
        || m.nlink() != 1
        || m.len() > limit
    {
        return Err(Error::Storage);
    }
    Ok(m.len())
}

// Keep the opened inode for the entire read. O_NONBLOCK also handles a FIFO
// substituted between directory inspection and open without tying up a worker.
#[cfg(unix)]
fn load(path: &Path) -> Result<Option<Vec<u8>>> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::Storage),
    };
    let size = private_file(&file, LIMIT as u64)?;
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Storage)?;
    if bytes.len() as u64 != size {
        return Err(Error::Storage);
    }
    Ok(Some(bytes))
}

#[cfg(not(unix))]
fn load(path: &Path) -> Result<Option<Vec<u8>>> {
    fsx::read_private_bounded(path, LIMIT).map_err(|_| Error::Storage)
}

impl Snapshot {
    fn validate(&self) -> Result<()> {
        if self.packages.len() > MAX_PACKAGES || !(1..=MAX_REVISION).contains(&self.revision) {
            return Err(Error::Storage);
        }
        let mut ids = BTreeSet::new();
        for package in &self.packages {
            if package
                .publisher_sequence
                .is_some_and(|n| n == 0 || package.publisher_key.is_none())
            {
                return Err(Error::Storage);
            }
            if let Some(key) = &package.publisher_key {
                if !zerus_extension_contract::valid_publisher_key(key)
                    || package.manifest.id().starts_with("studio.")
                    || package.manifest.id().starts_with("zerus.")
                {
                    return Err(Error::Storage);
                }
            }
            if !ids.insert(package.manifest.id()) || package.digest != package.manifest.digest()? {
                return Err(Error::Storage);
            }
            if let Some(old) = &package.previous {
                old.verify()?;
                if old.manifest.id() != package.manifest.id()
                    || old.manifest.version()? >= package.manifest.version()?
                {
                    return Err(Error::Storage);
                }
            }
        }
        Ok(())
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        let disk = Disk {
            schema: 1,
            snapshot: self.clone(),
            checksum: checksum(&serde_json::to_vec(self).map_err(|_| Error::Storage)?),
        };
        let bytes = serde_json::to_vec(&disk).map_err(|_| Error::Storage)?;
        if bytes.len() > LIMIT {
            return Err(Error::Limit);
        }
        Ok(bytes)
    }
}

impl Packages {
    pub fn new(dir: &Path, replay: bool) -> Self {
        let name = if replay {
            "extension-packages-replay-v1.json"
        } else {
            "extension-packages-v1.json"
        };
        Self {
            path: dir.join(name),
            repository: dir.join(if replay {
                "extension-repository-replay-v1"
            } else {
                "extension-repository-v1"
            }),
        }
    }

    pub(super) fn repository_store(&self) -> zerus_extension_repository::Result<&Path> {
        self.directory()
            .map_err(|_| zerus_extension_repository::Error::Storage)?;
        Ok(&self.repository)
    }

    fn directory(&self) -> Result<()> {
        let dir = self.path.parent().ok_or(Error::Storage)?;
        let metadata = fs::symlink_metadata(dir).map_err(|_| Error::Storage)?;
        if !dir.is_absolute() || !metadata.is_dir() {
            return Err(Error::Storage);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o022 != 0 {
                return Err(Error::Storage);
            }
        }
        #[cfg(windows)]
        fsx::ensure_private_dir(dir).map_err(|_| Error::Storage)?;
        Ok(())
    }

    // Lock a stable sibling. The actual document is replaced at each commit.
    // Contention fails closed, without parking a background thread indefinitely.
    fn writer(&self) -> Result<File> {
        self.directory()?;
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        let file = options
            .open(self.path.with_extension("lock"))
            .map_err(|_| Error::Storage)?;
        #[cfg(unix)]
        private_file(&file, 0)?;
        #[cfg(not(unix))]
        {
            let metadata = file.metadata().map_err(|_| Error::Storage)?;
            if !metadata.is_file() || metadata.len() != 0 {
                return Err(Error::Storage);
            }
        }
        file.try_lock().map_err(|_| Error::Storage)?;
        Ok(file)
    }

    pub(super) fn read(&self) -> Result<Snapshot> {
        self.directory()?;
        let Some(bytes) = load(&self.path)? else {
            return Ok(Snapshot::default());
        };
        let disk: Disk = serde_json::from_slice(&bytes).map_err(|_| Error::Storage)?;
        disk.snapshot.validate().map_err(|_| Error::Storage)?;
        if disk.snapshot.encode().map_err(|_| Error::Storage)? != bytes {
            return Err(Error::Storage);
        }
        Ok(disk.snapshot)
    }

    pub(super) fn change(&self, change: Change) -> Result<Snapshot> {
        let publisher = change.verified_publisher()?;
        let _review = change
            .recheck_repository(|source, saved| super::repository::recheck(self, source, saved))?;
        let _guard = self.writer()?;
        let mut snapshot = self.read()?;
        snapshot.apply(change, publisher)?;
        fsx::write_private_durable(&self.path, &snapshot.encode()?).map_err(|_| Error::Storage)?;
        Ok(snapshot)
    }
}
