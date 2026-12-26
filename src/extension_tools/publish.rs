//! Publish one immutable, numbered edition into a caller-selected trusted directory.
//! The file pin covers the original bytes, including any final newline.
use super::{delivery, input};
use crate::platform;
use serde_json::{json, Value};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use zerus_extension_contract::{verify_catalog_target, CatalogEdition, MAX_CATALOG_BYTES};

fn error(code: &str, path: &str, hint: &str) -> Value {
    json!({"apiVersion":1,"error":code,"path":path,"hint":hint})
}

fn usage() -> Value {
    error(
        "usage",
        "$",
        "publish SIGNED_FILE DIRECTORY --namespace NS --key PUBLIC_HEX --expect-sha256 FILE_SHA256",
    )
}

fn unknown() -> Value {
    error("unknown", "$.directory", "The edition may be visible. Check its exact file digest before retrying with the same bytes and destination.")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn linked(entry: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if entry.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    entry.is_symlink()
}

// Neither the signed file nor the target selects a publisher, a destination
// or a command. Refuse paths that redirect a local file operation.
fn local(path: &OsStr, directory: bool) -> Result<PathBuf, Value> {
    let raw = path.as_encoded_bytes();
    if raw.is_empty()
        || raw.len() > 4096
        || raw.starts_with(b"-")
        || matches!(raw, [b'/' | b'\\', b'/' | b'\\', ..])
        || raw.windows(3).any(|s| s == b"://")
    {
        return Err(usage());
    }
    let invalid = || {
        if directory {
            error(
                "io",
                "$.directory",
                "Choose an existing, trusted directory without links.",
            )
        } else {
            error("io", "$.file", "Use a regular signed file without links.")
        }
    };
    let path = Path::new(path);
    let mut resolved = PathBuf::new();
    for component in path.components() {
        resolved.push(component);
        if matches!(component, std::path::Component::Prefix(_)) {
            if !path.has_root() {
                return Err(usage());
            }
            continue;
        }
        let entry = fs::symlink_metadata(&resolved).map_err(|_| invalid())?;
        // Darwin's standard temporary directories use these system aliases.
        #[cfg(target_os = "macos")]
        if resolved != path && [Path::new("/var"), Path::new("/tmp")].contains(&resolved.as_path())
        {
            continue;
        }
        let valid_type = if directory || resolved != path {
            entry.is_dir()
        } else {
            entry.is_file()
        };
        if linked(&entry) || !valid_type {
            return Err(invalid());
        }
    }
    Ok(resolved)
}

fn read(path: &Path) -> Option<String> {
    let file = platform::no_follow(OpenOptions::new().read(true))
        .open(path)
        .ok()?;
    let info = file.metadata().ok()?;
    if !info.is_file() || linked(&info) || info.len() > MAX_CATALOG_BYTES as u64 {
        return None;
    }
    input::read(file, MAX_CATALOG_BYTES).ok()
}

fn checked(
    path: &OsStr,
    namespace: &str,
    key: &str,
    digest: &str,
    clock: &impl Fn() -> u64,
) -> Result<(String, CatalogEdition), Value> {
    if !delivery::hex(digest, 64) {
        return Err(error(
            "usage",
            "$.sha256",
            "Supply the lowercase SHA-256 of the entire signed file.",
        ));
    }
    let text = read(&local(path, false)?).ok_or_else(|| {
        error(
            "io",
            "$.file",
            "Read a UTF-8 signed file of at most 262144 bytes.",
        )
    })?;
    if delivery::sha(&text) != digest {
        return Err(error(
            "digest_mismatch",
            "$.sha256",
            "Compare the exact signed file bytes, including any final newline.",
        ));
    }
    let (_, edition) = verify_catalog_target(&text, namespace, key, clock(), None)
        .map_err(|_| error("invalid", "$.file", "Verify a current numbered edition under the expected namespace and publisher key without a key transition."))?;
    Ok((text, edition))
}

pub(super) fn verified(
    path: &OsStr,
    namespace: &str,
    key: &str,
    digest: &str,
) -> Result<(String, u32), Value> {
    let (text, edition) = checked(path, namespace, key, digest, &now)?;
    Ok((text, edition.sequence))
}

pub(super) fn publish(args: &[OsString]) -> Result<Value, Value> {
    publish_with(args, now, platform::sync_dir)
}

fn publish_with(
    args: &[OsString],
    clock: impl Fn() -> u64,
    sync: impl Fn(&Path) -> io::Result<()>,
) -> Result<Value, Value> {
    let [path, dir, ns_flag, namespace, key_flag, key, pin_flag, digest] = args else {
        return Err(usage());
    };
    if ns_flag != "--namespace" || key_flag != "--key" || pin_flag != "--expect-sha256" {
        return Err(usage());
    }
    let namespace = namespace.to_str().ok_or_else(usage)?;
    let digest = digest.to_str().ok_or_else(usage)?;
    let (text, edition) = checked(
        path,
        namespace,
        key.to_str().ok_or_else(usage)?,
        digest,
        &clock,
    )?;
    let dir = local(dir, true)?;
    // Namespace has passed the native catalog label validator. There is no
    // user-controlled filename or mutable "latest" alias.
    let filename = format!("{namespace}-{}.json", edition.sequence);
    let target = dir.join(&filename);
    let staging = || {
        error(
            "io",
            "$.directory",
            "Could not stage and sync the signed file in this directory.",
        )
    };
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o644));
    }
    let mut file = builder
        .prefix(".zerus-edition-")
        .tempfile_in(&dir)
        .map_err(|_| staging())?;
    file.write_all(text.as_bytes())
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| staging())?;
    if !edition.is_current(clock()) {
        return Err(error(
            "expired",
            "$.file",
            "Check the clock and provide a current edition.",
        ));
    }
    let created = match file.persist_noclobber(&target) {
        Ok(file) => {
            file.sync_all().map_err(|_| unknown())?;
            true
        }
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
            drop(e);
            if read(&target).as_deref() != Some(text.as_str()) {
                return Err(error("conflict", "$.directory", "The edition name is occupied. Inspect the existing file. Never replace a released edition."));
            }
            false
        }
        Err(_) => return Err(unknown()),
    };
    // A previous attempt can have published the file but failed to sync the
    // directory. Even an identical retry must reestablish that barrier.
    sync(&dir).map_err(|_| unknown())?;
    Ok(
        json!({"apiVersion":1, "namespace":namespace, "sequence":edition.sequence,
        "sha256":digest, "filename":filename, "created":created}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Frozen public test vector. Its sole entry is a synthetic withdrawal.
    const KEY: &str = "f2450931075aaf11a0c17889ac180a8647042ec8f69079fc569fcb9eb7797d9e";
    const SIGNED: &str = concat!(
        r#"{"schema":2,"kind":"zerus-signed-catalog","catalog":{"schema":1,"kind":"zerus-extension-catalog","#,
        r#""namespace":"ember","packages":[],"withdrawn":[{"id":"ember.old","version":"1.0.0","#,
        r#""digest":"0000000000000000000000000000000000000000000000000000000000000000"}]},"#,
        r#""sequence":7,"issuedAt":100,"expiresAt":200,"#,
        r#""signature":"0a3533ec31657bc5b8bf6dacf68116c2fce3b33900139024243c7a40bed0c453755a08d538a09bd4f4307cd94d400e8ffb56c47a3508b4149617ac098c93d80e"}"#,
        "\n"
    );

    fn setup(root: &Path) -> Vec<OsString> {
        let file = root.join("private-input.json");
        fs::write(&file, SIGNED).unwrap();
        let dir = root.join("editions");
        fs::create_dir(&dir).unwrap();
        vec![
            file.into_os_string(),
            dir.into_os_string(),
            "--namespace".into(),
            "ember".into(),
            "--key".into(),
            KEY.into(),
            "--expect-sha256".into(),
            delivery::sha(SIGNED).into(),
        ]
    }

    #[test]
    fn receipt_and_no_clobber_cover_the_exact_signed_bytes() {
        let root = tempfile::tempdir().unwrap();
        let mut args = setup(root.path());
        let receipt = publish_with(&args, || 110, platform::sync_dir).unwrap();
        assert_eq!(
            receipt,
            json!({"apiVersion":1, "namespace":"ember", "sequence":7,
            "sha256":delivery::sha(SIGNED), "filename":"ember-7.json", "created":true})
        );
        fs::write(&args[0], SIGNED.trim_end()).unwrap();
        let err = publish_with(&args, || 110, platform::sync_dir).unwrap_err();
        assert_eq!(err["error"], "digest_mismatch");
        args[7] = delivery::sha(SIGNED.trim_end()).into();
        let err = publish_with(&args, || 110, platform::sync_dir).unwrap_err();
        assert_eq!(err["error"], "conflict");
        let target = Path::new(&args[1]).join("ember-7.json");
        assert_eq!(fs::read_to_string(target).unwrap(), SIGNED);
    }

    #[test]
    fn exact_retry_restores_the_directory_barrier_without_overwriting() {
        let root = tempfile::tempdir().unwrap();
        let args = setup(root.path());
        let dir = Path::new(&args[1]);
        let target = dir.join("ember-7.json");
        let fail = |_: &Path| Err(io::Error::other("private error"));
        for _ in 0..2 {
            let err = publish_with(&args, || 110, fail).unwrap_err();
            assert_eq!(err["error"], "unknown");
            assert!(!err.to_string().contains("private"));
            assert_eq!(fs::read_to_string(&target).unwrap(), SIGNED);
        }
        let receipt = publish_with(&args, || 110, platform::sync_dir).unwrap();
        assert_eq!(receipt["created"], false);
        assert_eq!(receipt["filename"], "ember-7.json");
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }

    #[test]
    fn wrong_inputs_and_expiry_before_publication_leave_no_residue() {
        let root = tempfile::tempdir().unwrap();
        let args = setup(root.path());
        for (index, bad) in [(2, "--other"), (3, "../escape"), (5, "invalid"), (7, KEY)] {
            let mut changed = args.clone();
            changed[index] = bad.into();
            let error = publish_with(&changed, || 120, platform::sync_dir).unwrap_err();
            assert!(!error.to_string().contains("private-input"));
        }
        let now = std::cell::Cell::new(199);
        let err = publish_with(&args, || now.replace(200), platform::sync_dir).unwrap_err();
        assert_eq!(err["error"], "expired");
        let mut unsigned = args.clone();
        fs::write(&args[0], "{}").unwrap();
        unsigned[7] = delivery::sha("{}").into();
        assert!(publish_with(&unsigned, || 150, platform::sync_dir).is_err());
        assert_eq!(fs::read_dir(&args[1]).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn links_cannot_redirect_an_input_or_make_a_retry_look_successful() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let args = setup(root.path());
        for index in [0, 1] {
            let mut changed = args.clone();
            let alias = root.path().join(format!("alias-{index}"));
            symlink(&args[index], &alias).unwrap();
            changed[index] = alias.into_os_string();
            assert!(publish_with(&changed, || 130, platform::sync_dir).is_err());
        }
        let target = Path::new(&args[1]).join("ember-7.json");
        symlink(&args[0], &target).unwrap();
        assert!(publish_with(&args, || 130, platform::sync_dir).is_err());
        assert!(target.is_symlink());
    }
}
