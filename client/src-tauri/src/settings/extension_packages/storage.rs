use super::{Change, Error, Result, Snapshot, LIMIT, MAX_PACKAGES, MAX_REVISION};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use zerus_client_core::fsx;

mod watch;

#[derive(Clone)]
pub struct Packages {
    path: PathBuf,
    repository: PathBuf,
    // Checkpoint recovery makes even a read a potential writer. Serialize
    // this profile's bounded background workers before taking the OS lock
    // so a simultaneous report or kit export cannot disable the catalog.
    access: Arc<Mutex<()>>,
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

// Keep the deployed v1 bytes unchanged. The checkpoint covers the *whole*
// numbered document, including the current update authority on rollback.
// Revision zero denotes absence only, never a numbered empty package list.
const CHECKPOINT_LIMIT: usize = 512;
const ANCHOR_LEN: usize = 32;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    revision: u64,
    digest: String,
}

impl Head {
    fn new(revision: u64, bytes: &[u8]) -> Self {
        Self {
            revision,
            digest: checksum(bytes),
        }
    }

    fn valid(&self) -> bool {
        if self.revision == 0 {
            return *self == Self::new(0, &[]);
        }
        self.revision <= MAX_REVISION
            && self.digest.len() == 64
            && self
                .digest
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "lowercase")]
enum Checkpoint {
    Adopting(Head),
    Stable(Head),
    Prepared { before: Head, after: Head },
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
fn load(path: &Path, limit: usize) -> Result<Option<Vec<u8>>> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::Storage),
    };
    let size = private_file(&file, limit as u64)?;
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
fn load(path: &Path, limit: usize) -> Result<Option<Vec<u8>>> {
    fsx::read_private_bounded(path, limit).map_err(|_| Error::Storage)
}

impl Snapshot {
    fn validate(&self) -> Result<()> {
        if self.packages.len() > MAX_PACKAGES || !(1..=MAX_REVISION).contains(&self.revision) {
            return Err(Error::Storage);
        }
        let mut ids = BTreeSet::new();
        for package in &self.packages {
            package.check_advisories()?;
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
            if !ids.insert(package.manifest.id())
                || package.digest != package.manifest.declared_digest()?
            {
                return Err(Error::Storage);
            }
            if let Some(old) = &package.previous {
                if old.digest != old.manifest.declared_digest()? {
                    return Err(Error::Invalid);
                }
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
            access: Arc::default(),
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

    // Both readers and writers can finish an interrupted commit. Keep the
    // lock inode stable, and never recreate a missing lock beside evidence.
    fn writer(&self, create: bool) -> Result<Option<File>> {
        let path = self.path.with_extension("lock");
        // A racing reader must not acquire an empty lock between creation
        // and initialization. Publish it already locked and anchored on Unix.
        // Windows opens it without sharing from the instant of creation.
        #[cfg(unix)]
        if create {
            let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::Storage)?)
                .map_err(|_| Error::Storage)?;
            private_file(temp.as_file(), 0)?;
            temp.as_file().try_lock().map_err(|_| Error::Storage)?;
            self.anchor(temp.as_file_mut(), &Head::new(0, &[]))?;
            return temp
                .persist_noclobber(path)
                .map(Some)
                .map_err(|_| Error::Storage);
        }
        let mut options = OpenOptions::new();
        options.create_new(create).read(true).write(true);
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
            if !create && load(&path, ANCHOR_LEN)?.is_none() {
                return Ok(None);
            }
            options.share_mode(0).custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        let file = match options.open(path) {
            Ok(file) => file,
            Err(e) if !create && e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Error::Storage),
        };
        file.try_lock().map_err(|_| Error::Storage)?;
        #[cfg(unix)]
        private_file(&file, ANCHOR_LEN as u64)?;
        #[cfg(not(unix))]
        {
            let metadata = file.metadata().map_err(|_| Error::Storage)?;
            if !metadata.is_file() || metadata.len() > ANCHOR_LEN as u64 {
                return Err(Error::Storage);
            }
            if create {
                let mut file = file;
                self.anchor(&mut file, &Head::new(0, &[]))?;
                return Ok(Some(file));
            }
        }
        Ok(Some(file))
    }

    fn document(&self) -> Result<(Snapshot, Head)> {
        let Some(bytes) = load(&self.path, LIMIT)? else {
            return Ok((Snapshot::default(), Head::new(0, &[])));
        };
        let disk: Disk = serde_json::from_slice(&bytes).map_err(|_| Error::Storage)?;
        disk.snapshot.validate().map_err(|_| Error::Storage)?;
        if disk.snapshot.encode().map_err(|_| Error::Storage)? != bytes {
            return Err(Error::Storage);
        }
        let head = Head::new(disk.snapshot.revision, &bytes);
        Ok((disk.snapshot, head))
    }

    // Bind both records to the profile filename, independent of the location
    // of the data directory. This detects partial restores, not coordinated
    // replacement or deletion of all three files by the account owner.
    fn fingerprint(&self, record: &impl Serialize) -> Result<[u8; ANCHOR_LEN]> {
        let name = self
            .path
            .file_name()
            .ok_or(Error::Storage)?
            .as_encoded_bytes();
        let mut hash = Sha256::new();
        hash.update(name);
        hash.update(b"\n");
        hash.update(serde_json::to_vec(record).map_err(|_| Error::Storage)?);
        Ok(hash.finalize().into())
    }

    fn encode_checkpoint(&self, record: &Checkpoint) -> Result<Vec<u8>> {
        let bytes =
            serde_json::to_vec(&(record, self.fingerprint(record)?)).map_err(|_| Error::Storage)?;
        if bytes.len() > CHECKPOINT_LIMIT {
            return Err(Error::Storage);
        }
        Ok(bytes)
    }

    fn checkpoint(&self) -> Result<Option<Checkpoint>> {
        let path = self.path.with_extension("checkpoint");
        let Some(bytes) = load(&path, CHECKPOINT_LIMIT)? else {
            return Ok(None);
        };
        let (record, _): (Checkpoint, [u8; ANCHOR_LEN]) =
            serde_json::from_slice(&bytes).map_err(|_| Error::Storage)?;
        if self.encode_checkpoint(&record)? != bytes {
            return Err(Error::Storage);
        }
        Ok(Some(record))
    }

    fn save(&self, record: Checkpoint) -> Result<()> {
        fsx::write_private_durable(
            &self.path.with_extension("checkpoint"),
            &self.encode_checkpoint(&record)?,
        )
        .map_err(|_| Error::Storage)
    }

    // A nonempty lock prevents loss of the checkpoint from looking like
    // migration. Pre-checkpoint clients can read v1 but refuse this writer.
    // A torn or unrecognized anchor requires recovery, never a new baseline.
    fn anchor(&self, lock: &mut File, head: &Head) -> Result<()> {
        let bytes = self.fingerprint(head)?;
        lock.rewind()
            .and_then(|()| lock.write_all(&bytes))
            .and_then(|()| lock.sync_all())
            .map_err(|_| Error::Storage)
    }

    fn seal(&self, lock: &mut File, head: &Head) -> Result<()> {
        self.anchor(lock, head)?;
        self.save(Checkpoint::Stable(head.clone()))
    }

    fn reconcile(&self, lock: &mut File, actual: &Head, record: Option<Checkpoint>) -> Result<()> {
        let mut anchor = Vec::new();
        (&mut *lock)
            .take(ANCHOR_LEN as u64 + 1)
            .read_to_end(&mut anchor)
            .map_err(|_| Error::Storage)?;
        let anchored = anchor == self.fingerprint(actual)?;
        match record {
            Some(Checkpoint::Stable(head)) if anchored && head == *actual => return Ok(()),
            // Legacy writers always left an empty lock and a numbered file.
            // An orphaned empty lock alone could mean loss of publisher pins.
            None if anchor.is_empty() && actual.revision > 0 => {
                self.save(Checkpoint::Adopting(actual.clone()))?;
            }
            Some(Checkpoint::Adopting(head))
                if head == *actual && actual.revision > 0 && (anchor.is_empty() || anchored) => {}
            // First valid mutation stopped after explicitly anchoring absence.
            None if anchored && actual.revision == 0 => {}
            Some(Checkpoint::Prepared { before, after })
                if before.valid()
                    && after.valid()
                    && after.revision == before.revision + 1
                    && (*actual == before || *actual == after)
                    && (anchored || anchor == self.fingerprint(&before)?) => {}
            _ => return Err(Error::Storage),
        }
        // A crash may have left a visible rename before its durability barrier.
        // The atomic writer syncs file data before rename. Repeat the final
        // barrier before accepting either exact endpoint, never replay a change.
        #[cfg(unix)]
        File::open(self.path.parent().ok_or(Error::Storage)?)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| Error::Storage)?;
        #[cfg(windows)]
        if actual.revision > 0 {
            use std::os::windows::fs::OpenOptionsExt;
            OpenOptions::new()
                .write(true)
                .custom_flags(0x00200000)
                .open(&self.path)
                .and_then(|file| file.sync_all())
                .map_err(|_| Error::Storage)?;
        }
        self.seal(lock, actual)
    }

    fn open(&self) -> Result<(Option<File>, Snapshot, Head)> {
        self.directory()?;
        let mut lock = self.writer(false)?;
        let (snapshot, head) = self.document()?;
        let record = self.checkpoint()?;
        match &mut lock {
            Some(file) => self.reconcile(file, &head, record)?,
            None if head.revision == 0 && record.is_none() => {}
            None => return Err(Error::Storage),
        }
        Ok((lock, snapshot, head))
    }

    pub(super) fn read(&self) -> Result<Snapshot> {
        let _access = self.access.lock().map_err(|_| Error::Storage)?;
        self.open().map(|(_, snapshot, _)| snapshot)
    }

    pub(super) fn change(&self, change: Change) -> Result<Snapshot> {
        let publisher = change.verified_publisher()?;
        let _review = change
            .recheck_repository(|source, saved| super::repository::recheck(self, source, saved))?;
        // Never hold the package mutex during repository I/O.
        let _access = self.access.lock().map_err(|_| Error::Storage)?;
        let (lock, mut snapshot, before) = self.open()?;
        snapshot.apply(change, publisher)?;
        let bytes = snapshot.encode()?;
        let after = Head::new(snapshot.revision, &bytes);
        // Validate first. If another initializer won, start over from a fresh read.
        let mut lock = match lock {
            Some(lock) => lock,
            None => self.writer(true)?.ok_or(Error::Storage)?,
        };
        self.save(Checkpoint::Prepared {
            before,
            after: after.clone(),
        })?;
        fsx::write_private_durable(&self.path, &bytes).map_err(|_| Error::Storage)?;
        self.seal(&mut lock, &after)?;
        Ok(snapshot)
    }
}

#[cfg(test)]
mod checkpoint_tests {
    use super::*;

    fn document(revision: u64) -> (Head, Vec<u8>) {
        let bytes = Snapshot {
            revision,
            packages: vec![],
        }
        .encode()
        .unwrap();
        (Head::new(revision, &bytes), bytes)
    }

    #[test]
    fn interrupted_writes_seal_only_the_observed_endpoint_and_never_replay() {
        let (before, old) = document(MAX_REVISION - 1);
        let (after, new) = document(MAX_REVISION);
        for (published, advanced) in [(false, false), (true, false), (true, true), (false, true)] {
            let dir = tempfile::tempdir().unwrap();
            let store = Packages::new(dir.path(), false);
            store.directory().unwrap();
            let mut lock = store.writer(true).unwrap().unwrap();
            store
                .anchor(&mut lock, if advanced { &after } else { &before })
                .unwrap();
            store
                .save(Checkpoint::Prepared {
                    before: before.clone(),
                    after: after.clone(),
                })
                .unwrap();
            fsx::write_private_durable(&store.path, if published { &new } else { &old }).unwrap();
            assert_eq!(store.read().unwrap_err(), Error::Storage);
            drop(lock);
            if advanced && !published {
                assert_eq!(store.read().unwrap_err(), Error::Storage);
                assert!(matches!(
                    store.checkpoint().unwrap(),
                    Some(Checkpoint::Prepared { .. })
                ));
                continue;
            }
            let observed = if published { &after } else { &before };
            assert_eq!(store.read().unwrap().revision, observed.revision);
            assert!(
                matches!(store.checkpoint().unwrap(), Some(Checkpoint::Stable(head)) if &head == observed)
            );
            fsx::write_private_durable(&store.path, if published { &old } else { &new }).unwrap();
            assert_eq!(store.read().unwrap_err(), Error::Storage);
        }
    }

    #[test]
    fn first_prepare_can_settle_absence_but_later_loss_or_wrong_bytes_cannot() {
        let dir = tempfile::tempdir().unwrap();
        let store = Packages::new(dir.path(), false);
        store.directory().unwrap();
        let empty = Head::new(0, &[]);
        let (first, bytes) = document(1);
        let lock = store.writer(true).unwrap().unwrap();
        store
            .save(Checkpoint::Prepared {
                before: empty,
                after: first.clone(),
            })
            .unwrap();
        drop(lock);
        assert_eq!(store.read().unwrap().revision, 0);
        assert!(!store.path.exists());
        assert!(
            matches!(store.checkpoint().unwrap(), Some(Checkpoint::Stable(head)) if head.revision == 0)
        );

        let mut lock = store.writer(false).unwrap().unwrap();
        store.anchor(&mut lock, &first).unwrap();
        store
            .save(Checkpoint::Prepared {
                before: first,
                after: Head::new(2, b"other"),
            })
            .unwrap();
        drop(lock);
        assert_eq!(store.read().unwrap_err(), Error::Storage);
        fsx::write_private_durable(&store.path, &document(2).1).unwrap();
        assert_eq!(store.read().unwrap_err(), Error::Storage);
        fsx::write_private_durable(&store.path, &bytes).unwrap();
        assert_eq!(store.read().unwrap().revision, 1);
    }
}
