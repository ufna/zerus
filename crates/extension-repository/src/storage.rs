//! One private fixture generation, one non-blocking writer and one atomic
//! checkpoint for repository metadata and publisher history.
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

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct State {
    source: [u8; 32],
    pub history: History,
    #[serde(deserialize_with = "Option::deserialize")]
    last: Option<(u32, [u8; 32])>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Disk {
    schema: u32,
    state: State,
    checksum: String,
}

fn lock(file: &File) -> Result<()> {
    file.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => Error::Busy,
        _ => Error::Storage,
    })
}

fn writer_lock(path: &Path) -> Result<(File, bool)> {
    match options().write(true).open(path) {
        Ok(file) => {
            private_file(&file, 0)?;
            lock(&file)?;
            Ok((file, false))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Publish a locked sentinel. Otherwise a racing first reader
            // could acquire it before the creator initializes state.json.
            let temp = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::Storage)?)
                .map_err(|_| Error::Storage)?;
            private_file(temp.as_file(), 0)?;
            lock(temp.as_file())?;
            let file = temp.persist_noclobber(path).map_err(|e| {
                if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                    Error::Busy
                } else {
                    Error::Storage
                }
            })?;
            Ok((file, true))
        }
        Err(_) => Err(Error::Storage),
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
        private_directory(dir)?;
        let data = read(&dir.join("state.json"), MAX_STATE)?;
        let disk: Disk = serde_json::from_slice(&data).map_err(|_| Error::Storage)?;
        if disk.schema != 1
            || disk.state.source != source
            || disk.state.last.is_some_and(|(sequence, _)| sequence == 0)
            || disk.checksum != disk.state.checksum()?
        {
            return Err(Error::Storage);
        }
        Ok(disk.state)
    }

    fn checksum(&self) -> Result<String> {
        let bytes = serde_json::to_vec(self).map_err(|_| Error::Storage)?;
        Ok(hex::encode(Sha256::digest(bytes)))
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        private_directory(dir)?;
        let bytes = serde_json::to_vec(&Disk {
            schema: 1,
            state: Self {
                source: self.source,
                history: self.history.clone(),
                last: self.last,
            },
            checksum: self.checksum()?,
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

    pub fn checkpoint(&self) -> Option<CatalogCheckpoint> {
        self.last
            .map(|(sequence, sha256)| CatalogCheckpoint { sequence, sha256 })
    }
    pub fn accept(&mut self, sequence: u32, sha256: [u8; 32]) {
        self.last = Some((sequence, sha256));
    }
}

#[cfg(all(test, unix))]
mod tests;
