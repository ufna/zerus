//! Read an unpacked source kit as data. The caller pins the exact checksum
//! list and can use only the verified copies for this invocation.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

const LIST_BYTES: u64 = 128 * 1024;
const FILES: usize = 512;
const DESCRIPTOR_BYTES: u64 = 64 * 1024;
const FILE_BYTES: u64 = 2 * 1024 * 1024;
const TOTAL_BYTES: u64 = 16 * 1024 * 1024;

pub(super) struct Kit {
    pub(super) dir: tempfile::TempDir,
    pub(super) digest: String,
    pub(super) descriptor: Value,
}

// Walk each component relative to a held directory. O_NOFOLLOW on a whole
// path would still follow links in its parent directories.
fn open_at(parent: &File, name: &str, directory: bool) -> Option<File> {
    if matches!(name, "" | "." | "..") || name.contains('/') {
        return None;
    }
    let name = CString::new(name).ok()?;
    let mut flags =
        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    if directory {
        flags |= libc::O_DIRECTORY;
    }
    // SAFETY: parent and this single NUL-terminated component are live
    // throughout the call. The flags never create a file.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return None;
    }
    // SAFETY: openat returned a new descriptor owned by this File.
    Some(unsafe { File::from_raw_fd(fd) })
}

fn root(list: &Path) -> Option<File> {
    let path = list.to_str()?;
    if path.len() > 4096 || path.chars().any(|c| {
        c.is_control() || (c != ' ' && c.is_whitespace()) || matches!(c, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    }) {
        return None;
    }
    let folder = path.strip_prefix('/')?.strip_suffix("/SHA256SUMS")?;
    let mut dir = File::open("/").ok()?;
    for part in folder.split('/') {
        dir = open_at(&dir, part, true)?;
    }
    Some(dir)
}

fn read(root: &File, path: &str, limit: u64) -> Option<Vec<u8>> {
    let mut parts = path.split('/');
    let name = parts.next_back()?;
    let mut parent = None;
    for part in parts {
        parent = Some(open_at(parent.as_ref().unwrap_or(root), part, true)?);
    }
    let file = open_at(parent.as_ref().unwrap_or(root), name, false)?;
    let info = file.metadata().ok()?;
    if !info.is_file() || info.nlink() != 1 || info.len() > limit {
        return None;
    }
    let mut bytes = Vec::with_capacity(info.len() as usize);
    file.take(info.len() + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == info.len()).then_some(bytes)
}

fn manifest(bytes: &[u8]) -> Option<Vec<(&str, &str)>> {
    let text = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
    let mut entries = Vec::new();
    let mut names = BTreeMap::from([("sha256sums".to_owned(), ("SHA256SUMS", false))]);
    for line in text.split('\n') {
        let (hash, name) = line.split_once("  ")?;
        if entries.len() >= FILES
            || !super::super::hex(hash, 64)
            || name.len() > 240
            || name.split('/').count() > 8
            || name.split('/').any(|s| {
                s.is_empty()
                    || s.starts_with('.')
                    || s.ends_with('.')
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            })
        {
            return None;
        }
        // Only identically spelled directories may repeat, including on
        // case-insensitive volumes. Reject file/directory conflicts as well.
        for path in Path::new(name).ancestors() {
            let prefix = path.to_str()?;
            let directory = prefix != name;
            if let Some(previous) = names.insert(prefix.to_ascii_lowercase(), (prefix, directory)) {
                if !directory || previous != (prefix, true) {
                    return None;
                }
            }
        }
        entries.push((name, hash));
    }
    for required in ["tool.json", "tool.py"] {
        if names.get(required) != Some(&(required, false)) {
            return None;
        }
    }
    Some(entries)
}

fn copy(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o400)
        .open(path)?
        .write_all(bytes)
}

pub(super) fn stage(list: &Path, expected: Option<&str>) -> Result<Kit, &'static str> {
    let refused = if expected.is_some() {
        "stale"
    } else {
        "invalid"
    };
    let root = root(list).ok_or(refused)?;
    let sums = read(&root, "SHA256SUMS", LIST_BYTES).ok_or(refused)?;
    let digest = format!("{:x}", Sha256::digest(&sums));
    if expected.is_some_and(|pin| pin != digest) {
        return Err("stale");
    }
    let entries = manifest(&sums).ok_or(refused)?;
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|_| "store")?;
    let mut descriptor = None;
    let mut remaining = TOTAL_BYTES;
    for (name, hash) in entries {
        let limit = if name == "tool.json" {
            DESCRIPTOR_BYTES
        } else {
            FILE_BYTES
        };
        let bytes = read(&root, name, remaining.min(limit)).ok_or(refused)?;
        remaining -= bytes.len() as u64;
        if format!("{:x}", Sha256::digest(&bytes)) != hash {
            return Err(refused);
        }
        if name == "tool.json" {
            descriptor = Some(serde_json::from_slice(&bytes).map_err(|_| refused)?);
        } else if !name.ends_with(".py") {
            continue;
        }
        // Never reopen the source after hashing. Discard partial staging on
        // any error, including a bad checksum on a non-Python asset.
        copy(dir.path(), name, &bytes).map_err(|_| "store")?;
    }
    Ok(Kit {
        dir,
        digest,
        descriptor: descriptor.ok_or(refused)?,
    })
}

#[cfg(test)]
mod tests;
