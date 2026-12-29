//! The desktop can save one matched receipt. There is no guest capability,
//! path in the journal, delivery to a session, or automatic retry.
use super::{compare::Disposition, native, Entry, Result, Store};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use uuid::Uuid;
use zerus_client_core::send::snapshot::{
    destination::{filename, Folder},
    Document,
};

struct Staged {
    folder: File,
    file: File,
    name: CString,
}

impl Staged {
    fn new(folder: File, document: &Document) -> io::Result<Self> {
        // SAFETY: the live directory descriptor and static relative name are
        // valid for openat. No visible temporary name survives a crash.
        let fd = unsafe {
            libc::openat(
                folder.as_raw_fd(),
                c".".as_ptr(),
                libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the new descriptor has exactly one owner.
        let mut file = unsafe { File::from_raw_fd(fd) };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.mode() & 0o7777 != 0o600 || meta.nlink() != 0 {
            return Err(io::Error::other("private file required"));
        }
        file.write_all(document.text.as_bytes())?;
        file.sync_all()?;
        let name = CString::new(filename(&document.sha256))?;
        Ok(Self { folder, file, name })
    }

    fn link(&self) -> Result<()> {
        let source = CString::new(format!("/proc/self/fd/{}", self.file.as_raw_fd()))
            .map_err(|_| "destination")?;
        // SAFETY: both descriptors and names live through the call. Follow
        // only our own unnamed source. linkat never replaces a destination.
        let result = unsafe {
            libc::linkat(
                libc::AT_FDCWD,
                source.as_ptr(),
                self.folder.as_raw_fd(),
                self.name.as_ptr(),
                libc::AT_SYMLINK_FOLLOW,
            )
        };
        if result == 0 {
            return Ok(());
        }
        match io::Error::last_os_error().raw_os_error() {
            Some(libc::EEXIST) => Err("exists"),
            Some(
                libc::ENOENT
                | libc::EPERM
                | libc::EACCES
                | libc::EOPNOTSUPP
                | libc::EROFS
                | libc::EXDEV,
            ) => Err("destination"),
            _ => Err("unknown"),
        }
    }
}

fn original(s: &Entry, token: Uuid, sha256: &str, prompt: &str) -> Result<Document> {
    let last = s.last.as_ref().ok_or("review")?;
    let proof = s.snapshot().ok_or("receipt")?;
    let target = s.destination(last.recipient)?;
    let message = native::snapshot_receipt(target, token, &proof.delivery).ok_or("receipt")?;
    Document::from_message(prompt, sha256, &message).ok_or("receipt")
}

fn evidence(
    store: &Store,
    s: &Entry,
    token: Uuid,
    sha256: &str,
) -> Result<(String, String, Document)> {
    let last = s.last.as_ref().ok_or("review")?;
    if !s.enabled
        || s.fault
        || !s.grants.compare
        || s.pending.is_some()
        || s.admitted
        || last.comparison != Some(Disposition::Matched)
        || last.token != token
        || last.snapshot_sha256.as_deref() != Some(sha256)
    {
        return Err("review");
    }
    let epoch = store.active().ok_or("paused")?;
    let prompt = store.matched_message(s, token)?;
    let doc = original(s, token, sha256, &prompt)?;
    Ok((epoch, prompt, doc))
}

/// Read-only observation for independent consumers. Expose only fields the
/// list already shows, after rechecking the private evidence. The response
/// conveys no authority for a subsequent write, here or in another process.
pub(super) fn verify_match(
    store: &Store,
    generation: Uuid,
    token: Uuid,
    sha256: &str,
) -> Result<serde_json::Value> {
    let s = store
        .list()?
        .into_iter()
        .find(|s| s.pin.generation == generation)
        .ok_or("stale")?;
    let (epoch, prompt, _) = evidence(store, &s, token, sha256)?;
    store.recheck_match(&s, token, &prompt)?;
    if store.active().as_ref() != Some(&epoch) {
        return Err("stale");
    }
    let recipient = s.last.as_ref().ok_or("review")?.recipient;
    Ok(serde_json::json!({
        "apiVersion": 1, "id": s.id, "moduleSha256": s.sha256, "generation": generation,
        "token": token, "snapshotSha256": sha256, "recipient": recipient,
        "replyCode": s.response.as_ref().ok_or("receipt")?.code,
        "target": s.destination(recipient)?, "matched": true
    }))
}

pub(super) fn confirmed(
    store: &Store,
    s: &Entry,
    token: Uuid,
    sha256: &str,
    folder: &Folder,
    confirm: impl Fn() -> Result<()>,
) -> Result<()> {
    let (epoch, prompt, doc) = evidence(store, s, token, sha256)?;
    let dir = folder.reopen().ok_or("destination")?;
    let staged = Staged::new(dir, &doc).map_err(|_| "destination")?;
    // The historical receipt binds both launch identities. Saving it needs
    // no live recipient and gives no authority over a replacement run.
    if original(s, token, sha256, &prompt)?.text != doc.text {
        return Err("receipt");
    }
    folder.reopen().ok_or("destination")?;
    store.publish_copy(s, token, &prompt, || {
        if store.active().as_ref() != Some(&epoch) {
            return Err("stale");
        }
        confirm()?;
        #[cfg(test)]
        super::fixture::kill_export("before");
        staged.link()?;
        #[cfg(test)]
        super::fixture::kill_export("after");
        Ok(())
    })?;
    staged.folder.sync_all().map_err(|_| "unknown")?;
    folder.reopen().ok_or("unknown")?;
    Ok(())
}
