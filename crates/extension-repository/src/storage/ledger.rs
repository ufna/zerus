//! An independent head in the profile directory detects an older valid
//! checkpoint and loss of the source directory together with its lock.
//! Under the exclusive writer, prepare both exact digests, publish one
//! document and then seal that digest. Never retry a network operation.
use super::*;
use std::io::Seek;
use std::path::PathBuf;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    committed: [u8; 32],
    #[serde(deserialize_with = "Option::deserialize")]
    preparing: Option<[u8; 32]>,
}

fn sync(dir: &Path) -> Result<()> {
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|_| Error::Storage)
}

pub(super) fn replace(dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    let mut pending = tempfile::NamedTempFile::new_in(dir).map_err(|_| Error::Storage)?;
    pending.write_all(data).map_err(|_| Error::Storage)?;
    pending.as_file().sync_all().map_err(|_| Error::Storage)?;
    pending
        .persist(dir.join(name))
        .map_err(|_| Error::Storage)?;
    sync(dir)
}

fn absent(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
}

fn sibling(dir: &Path, suffix: &str) -> Result<PathBuf> {
    let name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Error::Storage)?;
    Ok(dir.with_file_name(format!(".{name}.{suffix}")))
}

fn record(dir: &Path, committed: [u8; 32], preparing: Option<[u8; 32]>) -> Result<()> {
    let head = Head {
        committed,
        preparing,
    };
    let bytes = serde_json::to_vec(&head).map_err(|_| Error::Storage)?;
    let path = sibling(dir, "head")?;
    replace(
        path.parent().ok_or(Error::Storage)?,
        path.file_name()
            .and_then(|n| n.to_str())
            .ok_or(Error::Storage)?,
        &bytes,
    )
}

fn resolve(dir: &Path, current: [u8; 32]) -> Result<()> {
    let data = read(&sibling(dir, "head")?, 512)?;
    let head: Head = serde_json::from_slice(&data).map_err(|_| Error::Storage)?;
    if serde_json::to_vec(&head).map_err(|_| Error::Storage)? != data
        || (current != head.committed && Some(current) != head.preparing)
    {
        return Err(Error::Storage);
    }
    // A previous process may have observed a directory-sync failure
    // after a successful rename. Re-establish durability before use.
    sync(dir)?;
    if head.preparing.is_some() {
        record(dir, current, None)
    } else {
        sync(dir.parent().ok_or(Error::Storage)?)
    }
}

fn encode(state: Option<&State>) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(&Disk {
        schema: 2,
        state: state.cloned(),
        checksum: Disk::checksum(state)?,
    })
    .map_err(|_| Error::Storage)?;
    if bytes.len() > MAX_STATE {
        return Err(Error::Storage);
    }
    Ok(bytes)
}

pub(super) fn publish(dir: &Path, state: Option<&State>) -> Result<()> {
    private_directory(dir)?;
    let data = encode(state)?;
    let before = Sha256::digest(read(&dir.join("state.json"), MAX_STATE)?).into();
    resolve(dir, before)?;
    let after = Sha256::digest(&data).into();
    if before == after {
        return Ok(());
    }
    record(dir, before, Some(after))?;
    replace(dir, "state.json", &data)?;
    record(dir, after, None)
}

// Only a freshly published lock containing this marker may complete
// first-use setup. An empty legacy lock never authorizes a reset.
fn writer(path: &Path, initialize: bool) -> Result<Option<File>> {
    match options().write(true).open(path) {
        Ok(f) => {
            private_file(&f, 1)?;
            lock(&f)?;
            Ok(Some(f))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && initialize => {
            let mut f = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::Storage)?)
                .map_err(|_| Error::Storage)?;
            lock(f.as_file())?;
            f.write_all(b"I").map_err(|_| Error::Storage)?;
            f.as_file().sync_all().map_err(|_| Error::Storage)?;
            f.persist_noclobber(path).map(Some).map_err(|e| {
                if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                    Error::Busy
                } else {
                    Error::Storage
                }
            })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Error::Storage),
    }
}

fn finish_initialization(dir: &Path, file: &mut File) -> Result<()> {
    let mut marker = Vec::new();
    file.rewind()
        .and_then(|_| file.take(2).read_to_end(&mut marker))
        .map_err(|_| Error::Storage)?;
    if marker.is_empty() {
        return Ok(());
    }
    if marker != b"I" {
        return Err(Error::Storage);
    }
    let parent = dir.parent().ok_or(Error::Storage)?;
    sync(parent)?;
    #[cfg(unix)]
    if absent(dir) {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .map_err(|_| Error::Storage)?;
    }
    private_directory(dir)?;
    let path = dir.join("state.json");
    let empty = encode(None)?;
    if absent(&path) {
        replace(dir, "state.json", &empty)?;
    }
    if read(&path, MAX_STATE)? != empty {
        return Err(Error::Storage);
    }
    let id = Sha256::digest(empty).into();
    if absent(&sibling(dir, "head")?) {
        record(dir, id, None)?;
    }
    resolve(dir, id)?;
    file.set_len(0)
        .and_then(|_| file.sync_all())
        .map_err(|_| Error::Storage)
}

pub(super) fn open(dir: &Path, initialize: bool) -> Result<Option<(File, Option<State>)>> {
    validate_parent(dir.parent().ok_or(Error::Storage)?)?;
    let witness = sibling(dir, "writer.lock")?;
    let head = sibling(dir, "head")?;
    if absent(&witness) && (!absent(dir) || !absent(&head)) {
        return Err(Error::Storage);
    }
    let Some(mut writer) = writer(&witness, initialize)? else {
        return Ok(None);
    };
    finish_initialization(dir, &mut writer)?;
    private_directory(dir)?;
    let data = read(&dir.join("state.json"), MAX_STATE)?;
    let mut state = Disk::decode(&data)?;
    if state.as_ref().is_some_and(|s| s.last.is_none()) {
        return Err(Error::Storage);
    }
    let digest = Sha256::digest(&data).into();
    let legacy = data.starts_with(b"{\"schema\":1,");
    if legacy && absent(&head) {
        record(dir, digest, None)?;
    }
    resolve(dir, digest)?;
    if legacy {
        if let Some(s) = state.as_mut() {
            s.enroll(dir)?;
        } else {
            publish(dir, None)?;
        }
    }
    if state.as_ref().is_some_and(|s| s.enrollment.is_none()) {
        return Err(Error::Storage);
    }
    Ok(Some((writer, state)))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn interrupted_setup_and_prepared_publications_reconcile_only_exact_bytes() {
        let temp = tempfile::tempdir().unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let dir = temp.path().join("store");
        drop(writer(&sibling(&dir, "writer.lock").unwrap(), true).unwrap());
        let (guard, state) = open(&dir, false).unwrap().unwrap();
        assert!(state.is_none());
        let old = encode(None).unwrap();
        let mut next = State {
            source: [2; 32],
            enrollment: Some([3; 16]),
            history: History::default(),
            last: None,
        };
        next.accept(42, [9; 32]);
        let new = encode(Some(&next)).unwrap();
        let prepare = || {
            record(
                &dir,
                Sha256::digest(&old).into(),
                Some(Sha256::digest(&new).into()),
            )
            .unwrap()
        };
        prepare();
        drop(guard);
        let (guard, state) = open(&dir, false).unwrap().unwrap();
        assert!(state.is_none());
        prepare();
        replace(&dir, "state.json", &new).unwrap();
        drop(guard);
        let (guard, state) = open(&dir, false).unwrap().unwrap();
        assert_eq!(state.unwrap().checkpoint().unwrap().sequence, 42);
        replace(&dir, "state.json", &old).unwrap();
        drop(guard);
        assert!(matches!(open(&dir, true), Err(Error::Storage)));
    }

    #[test]
    fn legacy_checkpoint_is_upgraded_once_and_reenrolling_changes_the_revision() {
        let temp = tempfile::tempdir().unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let dir = temp.path().join("store");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        drop(create_writer(&sibling(&dir, "writer.lock").unwrap()).unwrap());
        let mut state = State {
            source: [7; 32],
            enrollment: None,
            history: History::default(),
            last: None,
        };
        state.accept(40, [1; 32]);
        Disk::save(&dir, Some(&state)).unwrap();
        let (guard, first) = open(&dir, false).unwrap().unwrap();
        let first = first.unwrap().revision().unwrap();
        drop(guard);
        let (guard, reopened) = open(&dir, false).unwrap().unwrap();
        assert_eq!(reopened.unwrap().revision().unwrap(), first);
        clear(&dir).unwrap();
        state.enroll(&dir).unwrap();
        assert_ne!(state.revision().unwrap(), first);
        drop(guard);
    }
}
