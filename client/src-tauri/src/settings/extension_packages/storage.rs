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

// Reserve the same bounded input budget for each current and rollback
// manifest. The envelope and incident policy have independent space.
const STORE_LIMIT: usize =
    LIMIT * (1 + 2 * MAX_PACKAGES) + zerus_extension_contract::incidents::MAX_INCIDENT_BYTES + 512;

#[derive(Clone)]
pub struct Packages {
    path: PathBuf,
    repository: PathBuf,
    // Checkpoint recovery makes even a read a potential writer. Serialize
    // this profile's bounded background workers before taking the OS lock
    // so a simultaneous report or kit export cannot disable the catalog.
    access: Arc<Mutex<()>>,
}

struct PackageLock(File);

#[cfg(unix)]
impl Drop for PackageLock {
    fn drop(&mut self) {
        // A concurrent fork can keep this file description alive until exec.
        // Release the flock before the next reader enters the profile mutex.
        let _ = self.0.unlock();
    }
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
        if let Some(policy) = &self.incidents {
            policy.validate()?;
        }
        let mut ids = BTreeSet::new();
        let mut boards = BTreeSet::new();
        for package in &self.packages {
            package.check_advisories()?;
            if package
                .board_key
                .as_deref()
                .is_some_and(|id| !super::board::uuid(id) || !boards.insert(id))
                || (super::board::contributed(&package.manifest) && package.board_key.is_none())
            {
                return Err(Error::Storage);
            }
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
        let mut disk = Disk {
            schema: 1,
            snapshot: self.clone(),
            checksum: checksum(&serde_json::to_vec(self).map_err(|_| Error::Storage)?),
        };
        let bytes = serde_json::to_vec(&disk).map_err(|_| Error::Storage)?;
        let versions = self.packages.len()
            + self
                .packages
                .iter()
                .filter(|p| p.previous.is_some())
                .count();
        let package_limit = LIMIT * (1 + versions);
        // Never let packages consume space reserved for future decisions.
        // The checksum covers the full file and has fixed encoded length.
        if bytes.len() > STORE_LIMIT
            || (bytes.len() > package_limit
                && (disk.snapshot.incidents.take().is_none()
                    || serde_json::to_vec(&disk).map_err(|_| Error::Storage)?.len()
                        > package_limit))
        {
            return Err(Error::Limit);
        }
        Ok(bytes)
    }
}

fn lock_open_error(error: std::io::Error) -> Error {
    // Win32 exclusive opens may refuse a second handle before try_lock.
    if cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33)) {
        Error::Busy
    } else {
        Error::Storage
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
    fn writer(&self, create: bool) -> Result<Option<PackageLock>> {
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
                .map(|file| Some(PackageLock(file)))
                .map_err(|_| Error::Storage);
        }
        #[cfg(unix)]
        let opened = {
            use std::os::unix::fs::OpenOptionsExt;
            OpenOptions::new()
                .read(true)
                .write(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)
        };
        #[cfg(windows)]
        let opened = fsx::open_private_lock(&path, create);
        let file = match opened {
            Ok(file) => file,
            Err(e) if !create && e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(lock_open_error(e)),
        };
        // Only a definite refusal before admission can mean busy. A later
        // SQLite, checkpoint or commit error might have an unknown outcome.
        file.try_lock().map_err(|e| match e {
            std::fs::TryLockError::WouldBlock => Error::Busy,
            std::fs::TryLockError::Error(_) => Error::Storage,
        })?;
        let lock = PackageLock(file);
        #[cfg(unix)]
        private_file(&lock.0, ANCHOR_LEN as u64)?;
        #[cfg(not(unix))]
        {
            let metadata = lock.0.metadata().map_err(|_| Error::Storage)?;
            if !metadata.is_file() || metadata.len() > ANCHOR_LEN as u64 {
                return Err(Error::Storage);
            }
            if create {
                let mut lock = lock;
                self.anchor(&mut lock.0, &Head::new(0, &[]))?;
                return Ok(Some(lock));
            }
        }
        Ok(Some(lock))
    }

    fn document(&self) -> Result<(Snapshot, Head)> {
        let Some(bytes) = load(&self.path, STORE_LIMIT)? else {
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

    // A cheap cancellation signal only. Never grants access or substitutes
    // for the locked full checks before and after a retained Activity read.
    pub(super) fn watch_revision(&self, revision: u64) -> bool {
        matches!(self.checkpoint(), Ok(Some(Checkpoint::Stable(head))) if head.revision == revision)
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

    fn open(&self) -> Result<(Option<PackageLock>, Snapshot, Head)> {
        // Keep the existing package and incident protocol stable.
        self.open_with_contention().map_err(|e| match e {
            Error::Busy => Error::Storage,
            error => error,
        })
    }

    fn open_with_contention(&self) -> Result<(Option<PackageLock>, Snapshot, Head)> {
        self.directory()?;
        let mut lock = self.writer(false)?;
        let (snapshot, head) = self.document()?;
        let record = self.checkpoint()?;
        match &mut lock {
            Some(lock) => self.reconcile(&mut lock.0, &head, record)?,
            None if head.revision == 0 && record.is_none() => {}
            None => return Err(Error::Storage),
        }
        Ok((lock, snapshot, head))
    }

    // Keep the installation locked through admission and the one SQLite
    // transaction, including reads. A disable/remove cannot race the request.
    pub(super) fn board(&self, text: &str) -> Result<serde_json::Value> {
        self.board_request(text, false)
    }

    pub(super) fn live_directory(&self) -> Result<&Path> {
        if self.path.file_name() != Some(std::ffi::OsStr::new("extension-packages-v1.json")) {
            return Err(Error::Permissions);
        }
        self.directory()?;
        self.path.parent().ok_or(Error::Storage)
    }

    // Serialize board access with cross-process package changes.
    pub(super) fn with_board<T>(
        &self,
        read: impl FnOnce(&Path, &Snapshot) -> Result<T>,
    ) -> Result<T> {
        let dir = self.live_directory()?;
        let _access = self.access.lock().map_err(|_| Error::Storage)?;
        let (_lock, snapshot, _) = self.open_with_contention()?;
        read(dir, &snapshot)
    }

    pub(super) fn board_request(&self, text: &str, window: bool) -> Result<serde_json::Value> {
        let request =
            zerus_extension_contract::board::Request::parse(text).map_err(|_| Error::Invalid)?;
        self.with_board(|dir, snapshot| super::board::execute(&request, dir, snapshot, window))
    }

    // A name hint and missing-board check for a read-only archive. No
    // authority is derived from these names. Do not repair the checkpoint.
    pub(super) fn archive_inventory(
        &self,
    ) -> Result<(String, std::collections::BTreeMap<String, String>)> {
        let (snapshot, head) = self.document()?;
        if snapshot.revision == 0
            && (self.checkpoint()?.is_some()
                || self
                    .path
                    .with_extension("lock")
                    .try_exists()
                    .map_err(|_| Error::Storage)?)
        {
            return Err(Error::Storage);
        }
        let keys = snapshot
            .packages
            .into_iter()
            .filter_map(|p| p.board_key.map(|key| (key, p.manifest.id().to_owned())))
            .collect();
        Ok((head.digest, keys))
    }

    pub(super) fn retire_planners(&self) -> Result<()> {
        let dir = self.live_directory()?;
        let _access = self.access.try_lock().map_err(|_| Error::Busy)?;
        let (_lock, snapshot, _) = self.open_with_contention()?;
        // At most MAX_PACKAGES independent databases. A damaged board
        // must never prevent deactivation of another installation.
        let mut outcome = Ok(());
        for key in snapshot
            .packages
            .iter()
            .filter_map(|p| p.board_key.as_deref())
        {
            if let Err(error) = super::board::retire(dir, key) {
                if outcome != Err(Error::Busy) {
                    outcome = Err(error);
                }
            }
        }
        outcome
    }

    pub(super) fn read(&self) -> Result<Snapshot> {
        let _access = self.access.lock().map_err(|_| Error::Storage)?;
        self.open().map(|(_, snapshot, _)| snapshot)
    }

    pub(super) fn change(&self, change: Change) -> Result<Snapshot> {
        let publisher = change.verified_publisher()?;
        let review = change.recheck_repository(|source, saved, managed| {
            super::repository::recheck(self, source, saved, managed)
        })?;
        // Never hold the package mutex during network I/O.
        self.commit(
            |snapshot| {
                // Publication is serialized with board leases. Never orphan
                // a queued or admitted build by replacing the installation.
                if matches!(
                    change.action,
                    super::Action::Disable
                        | super::Action::Update
                        | super::Action::Remove
                        | super::Action::Rollback
                ) {
                    if let Some(key) = snapshot
                        .packages
                        .iter()
                        .find(|p| p.manifest.id() == change.id && p.enabled)
                        // A missing workspace or incident policy freezes the
                        // queue already. Keep containment and removal available.
                        .filter(|p| {
                            p.manifest
                                .contributions()
                                .iter()
                                .any(|c| c.query == zerus_extension_contract::board::WORKSPACE)
                        })
                        .filter(|p| !snapshot.blocked(&p.manifest, &p.digest))
                        .and_then(|p| p.board_key.as_deref())
                    {
                        match super::board::ensure_removable(
                            self.path.parent().ok_or(Error::Storage)?,
                            key,
                        ) {
                            // An unreadable database must not prevent disabling
                            // an extension. Never repair it or infer job success.
                            Err(Error::Storage)
                                if matches!(change.action, super::Action::Disable) => {}
                            other => other?,
                        }
                    }
                }
                snapshot.apply(change, publisher)
            },
            |_| {
                if let Some(review) = &review {
                    review.authorize_commit().map_err(|_| Error::Repository)?;
                }
                Ok(())
            },
        )
    }

    pub(super) fn apply_policy(
        &self,
        revision: u64,
        policy: super::incidents::Policy,
    ) -> Result<Snapshot> {
        self.commit(
            |s| s.admit(revision, policy),
            |s| s.incidents.as_ref().ok_or(Error::Storage)?.check_time(),
        )
    }

    fn commit(
        &self,
        apply: impl FnOnce(&mut Snapshot) -> Result<()>,
        authorize: impl FnOnce(&Snapshot) -> Result<()>,
    ) -> Result<Snapshot> {
        let _access = self.access.lock().map_err(|_| Error::Storage)?;
        let (lock, mut snapshot, before) = self.open()?;
        let existing: BTreeSet<_> = snapshot
            .packages
            .iter()
            .filter_map(|p| p.board_key.clone())
            .collect();
        apply(&mut snapshot)?;
        let bytes = snapshot.encode()?;
        let after = Head::new(snapshot.revision, &bytes);
        // Validate first. If another initializer won, start over from a fresh read.
        let mut lock = match lock {
            Some(lock) => lock,
            None => self.writer(true)?.ok_or(Error::Storage)?,
        };
        authorize(&snapshot)?;
        for key in snapshot
            .packages
            .iter()
            .filter_map(|p| p.board_key.as_ref())
            .filter(|k| !existing.contains(*k))
        {
            super::board::provision(self.path.parent().ok_or(Error::Storage)?, key)?;
        }
        self.save(Checkpoint::Prepared {
            before,
            after: after.clone(),
        })?;
        fsx::write_private_durable(&self.path, &bytes).map_err(|_| Error::Storage)?;
        self.seal(&mut lock.0, &after)?;
        Ok(snapshot)
    }
}

#[cfg(test)]
mod checkpoint_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_inherited_descriptor_cannot_extend_the_package_lock() {
        let dir = super::super::tests::ProfileDir::new();
        let store = Packages::new(dir.path(), false);
        for create in [true, false] {
            let lock = store.writer(create).unwrap().unwrap();
            // A duplicate shares the open file description just like fork.
            let inherited = lock.0.try_clone().unwrap();
            assert!(matches!(store.writer(false), Err(Error::Busy)));
            drop(lock);
            assert!(store.writer(false).unwrap().is_some());
            drop(inherited);
        }
    }

    fn document(revision: u64) -> (Head, Vec<u8>) {
        let bytes = Snapshot {
            incidents: None,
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
            let dir = super::super::tests::ProfileDir::new();
            let store = Packages::new(dir.path(), false);
            store.directory().unwrap();
            let mut lock = store.writer(true).unwrap().unwrap();
            store
                .anchor(&mut lock.0, if advanced { &after } else { &before })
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
        let dir = super::super::tests::ProfileDir::new();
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
        store.anchor(&mut lock.0, &first).unwrap();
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
