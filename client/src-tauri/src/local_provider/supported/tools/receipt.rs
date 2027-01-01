//! One bounded action per provider. Publish the exact decision before launch.
//! The child durably marks entry and appends the terminal result to the same
//! inode. It can finish without a desktop and cannot write to a successor.
use super::*;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

fn path(root: &Path, req: &Value) -> PathBuf {
    let id = req["id"].as_str().unwrap();
    root.join(format!(
        "local-action-{:x}.json",
        Sha256::digest(id.as_bytes())
    ))
}

pub(super) struct Receipt {
    path: PathBuf,
    token: String,
}

struct Prior {
    _file: fs::File,
    value: Value,
    token: String,
}

fn prior(root: &Path, req: &Value, exclusive: bool) -> Result<Option<Prior>> {
    let mut file = match fs::OpenOptions::new()
        .append(exclusive)
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path(root, req))
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("store"),
    };
    let locked = if exclusive {
        super::exclusive(&file, Duration::from_millis(150))?;
        true
    } else {
        match file.try_lock_shared() {
            Ok(()) => true,
            Err(std::fs::TryLockError::WouldBlock) => false,
            Err(_) => return Err("store"),
        }
    };
    let m = file.metadata().map_err(|_| "store")?;
    if !m.is_file()
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
        || m.nlink() != 1
        || m.len() > 16384
    {
        return Err("store");
    }
    let mut raw = Vec::new();
    (&file)
        .take(16385)
        .read_to_end(&mut raw)
        .map_err(|_| "store")?;
    let (a, b) = raw
        .iter()
        .position(|c| *c == b'\n')
        .map(|i| raw.split_at(i + 1))
        .ok_or("store")?;
    let header: Value = serde_json::from_slice(a).map_err(|_| "store")?;
    let token = header["attempt"]
        .as_str()
        .filter(|v| hex(v, 32))
        .ok_or("store")?
        .to_owned();
    if header["version"] != 1
        || header["id"] != req["id"]
        || header["program"] != req["digest"]
        || !header["generation"].as_str().is_some_and(|s| hex(s, 32))
        || !header["kit"].as_str().is_some_and(|s| hex(s, 64))
        || !header["scope"].as_str().is_some_and(|s| hex(s, 64))
        || !header["operation"]
            .as_str()
            .is_some_and(protocol::identifier)
        || !header["label"].as_str().is_some_and(|s| clean(s, 80))
        || !header["started"].is_u64()
    {
        return Err("store");
    }
    let mut value = json!({"status":"unknown","started":header["started"],"kit":header["kit"],
        "scope":header["scope"],"operation":header["operation"],"label":header["label"]});

    if !locked {
        value["status"] = json!("running")
    } else if b == b"absent\n" || b.is_empty() && exclusive {
        if b.is_empty() {
            // The caller holds the connection lock or has waited for this
            // child. Fence a delayed launch under its lock before retry.
            file.write_all(b"absent\n")
                .and_then(|_| file.sync_all())
                .map_err(|_| "store")?;
        }
        value["status"] = json!("refused");
        value["message"] = json!(render(&text!(
            "The tool did not start. Check the installation and try again."
        )));
    } else if let Some(result) = b.strip_prefix(b"entered\n") {
        if result.ends_with(b"\n") {
            if let Ok(Response::Terminal(reply)) = protocol::response(result, true) {
                value["status"] = reply["status"].clone();
                value["message"] = reply["message"].clone();
            }
        }
    }
    Ok(Some(Prior {
        _file: file,
        value,
        token,
    }))
}

pub(super) fn read(root: &Path, req: &Value) -> Result<Value> {
    Ok(prior(root, req, false)?
        .map(|p| p.value)
        .unwrap_or_else(|| json!({"status":"empty"})))
}

pub(super) fn previous(root: &Path, req: &Value) -> Result<Option<(String, Value)>> {
    Ok(prior(root, req, true)?.map(|p| (p.token, p.value)))
}

impl Receipt {
    pub fn new(root: &Path, req: &Value) -> Self {
        Self {
            path: path(root, req),
            token: uuid::Uuid::new_v4().simple().to_string(),
        }
    }

    pub fn reserve(
        &self,
        root: &Path,
        req: &Value,
        binding: &trust::Trust,
        scope: &str,
        label: &str,
        previous: Option<&(String, Value)>,
    ) -> Result<()> {
        // Share the registry's directory lock only through publication. A
        // removal that won during a dialog must leave no orphan reservation.
        let registry = fs::File::open(root).map_err(|_| "store")?;
        super::exclusive(&registry, Duration::from_secs(2))?;
        binding.current(root, req)?;
        let old = prior(root, req, true)?;
        if previous.map(|(token, item)| (token, item)) != old.as_ref().map(|p| (&p.token, &p.value))
        {
            return Err("stale");
        }
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "store")?
            .as_secs();
        let header = json!({"version":1,"id":req["id"],"generation":req["generation"],"program":req["digest"],
            "kit":req["kit"],"operation":req["operation"],"label":label,"scope":scope,"attempt":self.token,"started":started});
        let mut out = tempfile::NamedTempFile::new_in(root).map_err(|_| "store")?;
        writeln!(out, "{header}")
            .and_then(|_| out.as_file().sync_all())
            .map_err(|_| "store")?;
        out.persist(&self.path).map_err(|_| "store")?;
        drop(old);
        trust::sync(root)
    }

    pub fn args(&self, script: String) -> Result<Vec<String>> {
        Ok(vec![
            "-ISB".into(),
            "-c".into(),
            LAUNCH.into(),
            path_text(&self.path)?.into(),
            self.token.clone(),
            script,
        ])
    }

    pub fn result(self, root: &Path, req: &Value) -> Result<Value> {
        let (token, item) = previous(root, req)
            .map_err(|_| "unknown")?
            .ok_or("unknown")?;
        if token != self.token || !item["message"].is_string() {
            return Err("unknown");
        }
        Ok(json!({"status":item["status"],"message":item["message"]}))
    }
}

// Capture at most one bounded text reply. Persist it before touching any
// desktop pipe, which may have disappeared during a quit or an update.
const LAUNCH: &str = include_str!("launch.py");
