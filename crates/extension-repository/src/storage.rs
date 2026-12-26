//! Each fixture or saved source uses one non-blocking writer and one
//! atomic checkpoint for repository metadata and publisher history.
use super::{Error, Result};
use crate::metadata::History;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use zerus_extension_contract::CatalogCheckpoint;

const MAX_STATE: usize = 768 << 10;

pub(super) fn private_directory(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path).map_err(|_| Error::Storage)?;
    if !path.is_absolute() || !m.is_dir() {
        return Err(Error::Storage);
    }
    permissions(&m)
}

#[cfg(unix)]
fn permissions(m: &fs::Metadata) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid takes no arguments and returns the effective user ID.
    if m.uid() == unsafe { libc::geteuid() }
        && m.mode() & 0o077 == 0
        && (m.is_dir() || m.nlink() == 1)
    {
        Ok(())
    } else {
        Err(Error::Storage)
    }
}

#[cfg(not(unix))]
fn permissions(_: &fs::Metadata) -> Result<()> {
    Err(Error::Unavailable)
}

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options
}

fn private_file(file: &File, max: usize) -> Result<()> {
    let m = file.metadata().map_err(|_| Error::Storage)?;
    if !m.is_file() || m.len() > max as u64 {
        return Err(Error::Storage);
    }
    permissions(&m)
}

pub(super) fn read(path: &Path, max: usize) -> Result<Vec<u8>> {
    let file = options().open(path).map_err(|_| Error::Storage)?;
    private_file(&file, max)?;
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Storage)?;
    if bytes.len() > max {
        return Err(Error::Storage);
    }
    Ok(bytes)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct State {
    pub source: [u8; 32],
    pub history: History,
    #[serde(deserialize_with = "Option::deserialize")]
    last: Option<(u32, [u8; 32])>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Disk {
    schema: u32,
    #[serde(deserialize_with = "Option::deserialize")]
    state: Option<State>,
    checksum: String,
}

fn lock(file: &File) -> Result<()> {
    file.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => Error::Busy,
        _ => Error::Storage,
    })
}

fn existing_writer(path: &Path) -> Result<Option<File>> {
    match options().write(true).open(path) {
        Ok(file) => {
            private_file(&file, 0)?;
            lock(&file)?;
            Ok(Some(file))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Error::Storage),
    }
}

fn create_writer(path: &Path) -> Result<File> {
    // Publish a locked sentinel. Otherwise a racing first reader could
    // acquire it before the creator initializes state.json.
    let temp = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::Storage)?)
        .map_err(|_| Error::Storage)?;
    private_file(temp.as_file(), 0)?;
    lock(temp.as_file())?;
    temp.persist_noclobber(path).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            Error::Busy
        } else {
            Error::Storage
        }
    })
}

fn writer_lock(path: &Path) -> Result<(File, bool)> {
    match existing_writer(path)? {
        Some(file) => Ok((file, false)),
        None => Ok((create_writer(path)?, true)),
    }
}

impl State {
    pub fn writer(dir: &Path, source: [u8; 32]) -> Result<(File, Self)> {
        private_directory(dir)?;
        let (file, new) = writer_lock(&dir.join("writer.lock"))?;
        let missing = matches!(fs::symlink_metadata(dir.join("state.json")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound);
        let state = if new && missing {
            let state = Self {
                source,
                history: History::default(),
                last: None,
            };
            state.save(dir)?;
            state
        } else {
            Self::load(dir, source)?
        };
        Ok((file, state))
    }

    pub fn load(dir: &Path, source: [u8; 32]) -> Result<Self> {
        Disk::read(dir)?
            .filter(|s| s.source == source)
            .ok_or(Error::Storage)
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        Disk::save(dir, Some(self))
    }

    pub fn checkpoint(&self) -> Option<CatalogCheckpoint> {
        self.last
            .map(|(sequence, sha256)| CatalogCheckpoint { sequence, sha256 })
    }
    pub fn accept(&mut self, sequence: u32, sha256: [u8; 32]) {
        self.last = Some((sequence, sha256));
    }
}

impl Disk {
    fn read(dir: &Path) -> Result<Option<State>> {
        private_directory(dir)?;
        let data = read(&dir.join("state.json"), MAX_STATE)?;
        let disk: Disk = serde_json::from_slice(&data).map_err(|_| Error::Storage)?;
        if disk.schema != 1
            || disk
                .state
                .as_ref()
                .and_then(|s| s.last)
                .is_some_and(|(sequence, _)| sequence == 0)
            || disk.checksum != Self::checksum(disk.state.as_ref())?
            || serde_json::to_vec(&disk).map_err(|_| Error::Storage)? != data
        {
            return Err(Error::Storage);
        }
        Ok(disk.state)
    }

    fn checksum(state: Option<&State>) -> Result<String> {
        let bytes = serde_json::to_vec(&state).map_err(|_| Error::Storage)?;
        Ok(hex::encode(Sha256::digest(bytes)))
    }

    fn save(dir: &Path, state: Option<&State>) -> Result<()> {
        private_directory(dir)?;
        let bytes = serde_json::to_vec(&Disk {
            schema: 1,
            state: state.cloned(),
            checksum: Self::checksum(state)?,
        })
        .map_err(|_| Error::Storage)?;
        if bytes.len() > MAX_STATE {
            return Err(Error::Storage);
        }
        let mut pending = tempfile::NamedTempFile::new_in(dir).map_err(|_| Error::Storage)?;
        pending.write_all(&bytes).map_err(|_| Error::Storage)?;
        pending.as_file().sync_all().map_err(|_| Error::Storage)?;
        pending
            .persist(dir.join("state.json"))
            .map_err(|_| Error::Storage)?;
        File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(|_| Error::Storage)
    }
}

pub(super) fn clear(dir: &Path) -> Result<()> {
    Disk::save(dir, None)
}

/// Keep the lock in the application-owned parent. Either missing half of
/// an initialized store is a recovery error, never a new unpinned source.
pub(super) fn binding(dir: &Path, initialize: bool) -> Result<Option<(File, Option<State>)>> {
    let parent = dir.parent().ok_or(Error::Storage)?;
    let name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Error::Storage)?;
    let witness = parent.join(format!(".{name}.writer.lock"));
    validate_parent(parent)?;
    if let Some(writer) = existing_writer(&witness)? {
        let state = Disk::read(dir)?;
        if state.as_ref().is_some_and(|s| s.last.is_none()) {
            return Err(Error::Storage);
        }
        return Ok(Some((writer, state)));
    }
    if !matches!(fs::symlink_metadata(dir), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        return Err(Error::Storage);
    }
    if !initialize {
        return Ok(None);
    }
    let writer = create_writer(&witness)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .map_err(|_| Error::Storage)?;
    }
    clear(dir)?;
    File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|_| Error::Storage)?;
    Ok(Some((writer, None)))
}

#[cfg(unix)]
fn validate_parent(parent: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let info = fs::symlink_metadata(parent).map_err(|_| Error::Storage)?;
    // SAFETY: geteuid takes no arguments and returns the effective user ID.
    if !parent.is_absolute()
        || !info.is_dir()
        || info.uid() != unsafe { libc::geteuid() }
        || info.mode() & 0o022 != 0
    {
        return Err(Error::Storage);
    }
    Ok(())
}

#[cfg(not(unix))]
fn validate_parent(_: &Path) -> Result<()> {
    Err(Error::Unavailable)
}

#[cfg(all(test, unix))]
mod tests;
