//! User trust belongs to one active installation and one exact manifest.
//! Only the native chooser can select the file. No executable bytes or
//! complete manifests are kept here and reading settings never starts a kit.
use super::*;

pub(super) fn path(root: &Path, req: &Value) -> PathBuf {
    // The operator also removes this file on explicit removal. A later
    // installation has a fresh generation even for the same program.
    let generation = req["generation"].as_str().unwrap();
    root.join(format!("local-tool-{generation}.json"))
}

pub(super) struct Trust {
    file: fs::File,
    pub list: PathBuf,
    pub digest: String,
    pub descriptor: protocol::Descriptor,
}

impl Trust {
    pub fn hold(&self, root: &Path, req: &Value) -> Result<()> {
        exclusive(&self.file, Duration::from_millis(150))?;
        self.current(root, req)
    }

    pub fn current(&self, root: &Path, req: &Value) -> Result<()> {
        let current = path(root, req).symlink_metadata().map_err(|_| "stale")?;
        let old = self.file.metadata().map_err(|_| "store")?;
        if (old.dev(), old.ino()) != (current.dev(), current.ino()) {
            return Err("stale");
        }
        Ok(())
    }
}

pub(super) fn load(root: &Path, req: &Value) -> Result<Option<Trust>> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path(root, req))
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("store"),
    };
    let m = file.metadata().map_err(|_| "store")?;
    if !m.is_file()
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
        || m.nlink() != 1
        || m.len() > 131_072
    {
        return Err("store");
    }
    let mut raw = Vec::new();
    (&file)
        .take(131_073)
        .read_to_end(&mut raw)
        .map_err(|_| "store")?;
    if raw.len() as u64 != m.len() {
        return Err("store");
    }
    let mut entry: Value = serde_json::from_slice(&raw).map_err(|_| "store")?;
    if entry["version"] != 1
        || entry["id"] != req["id"]
        || entry["generation"] != req["generation"]
        || entry["program"] != req["digest"]
    {
        return Err("store");
    }
    let list = PathBuf::from(entry["path"].as_str().ok_or("store")?);
    path_text(&list)?;
    let digest = entry["kit"]
        .as_str()
        .filter(|s| hex(s, 64))
        .ok_or("store")?
        .to_owned();
    let descriptor = protocol::Descriptor::parse(entry["descriptor"].take())?;
    Ok(Some(Trust {
        file,
        list,
        digest,
        descriptor,
    }))
}

pub(super) fn save(root: &Path, req: &Value, list: &Path, kit: &kit::Kit) -> Result<()> {
    use std::io::Write;
    let data = serde_json::to_vec(&json!({
        "version":1, "id":req["id"], "generation":req["generation"], "program":req["digest"],
        "path":path_text(list)?, "kit":kit.digest, "descriptor":kit.descriptor
    }))
    .map_err(|_| "invalid")?;
    if data.len() > 131_072 {
        return Err("invalid");
    }
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(|_| "store")?;
    file.write_all(&data)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| "store")?;
    file.persist_noclobber(path(root, req)).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            "stale"
        } else {
            "store"
        }
    })?;
    sync(root)
}

pub(super) fn sync(root: &Path) -> Result<()> {
    fs::File::open(root)
        .and_then(|d| d.sync_all())
        .map_err(|_| "unknown")
}

pub(super) fn forget(root: &Path, req: &Value) -> Result<()> {
    fs::remove_file(path(root, req)).map_err(|_| "store")?;
    sync(root)
}
