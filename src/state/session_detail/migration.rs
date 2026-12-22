//! Oversized terminal bindings. The display worker supplies only a filename
//! hint. Open, validate and stream the actual file outside the Root lock.
//! Under the original writer, publish only over the same private file version.
use super::*;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Seek, Write};
use std::time::{Duration, Instant};
mod decode;

fn copy(source: &File, mut target: impl Write, length: u64) -> anyhow::Result<String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 128 << 10];
    let mut bytes = 0;
    let mut reader = source.take(length + 1);
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        target.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
    }
    anyhow::ensure!(bytes == length, "Session source length changed");
    Ok(format!("{:x}", hash.finalize()))
}

fn check_route(path: &Path, record: &Value) -> Result<()> {
    let name = string(record, "name");
    let id = string(record, "session_id");
    if name.is_empty()
        || name.len() > 2048
        || record["rename_shadow"] == true
        || record.get("layout_transition").is_some()
        || !session_id::canonical(id)
        || string(record, "run_id").is_empty()
        || record["version"] != 1
        || !storage::binding_agent(record)
        || !name.starts_with(&format!("{}/", string(record, "agent")))
    {
        return Err("Cannot verify the original session identity".into());
    }
    if storage::in_id_layout(record) {
        if storage::id_record_path(id).as_deref() != Some(path) {
            return Err("Session ID and original binding path disagree".into());
        }
    } else if storage::legacy_record_path(name) != path
        || storage::route_path(name)
            .try_exists()
            .map_err(|e| e.to_string())?
        || storage::id_record_path(id)
            .unwrap()
            .try_exists()
            .map_err(|e| e.to_string())?
    {
        return Err("Session label route changed".into());
    }
    Ok(())
}

pub(in crate::state) fn migrate(source: &str, allowed: impl Fn() -> bool) -> anyhow::Result<()> {
    let checked = |e: String| anyhow::anyhow!(e);
    let base = storage::root();
    let path = base.join(source);
    let leaf = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| anyhow::anyhow!("Invalid binding path"))?;
    anyhow::ensure!(
        source == leaf || source == format!("sessions/{leaf}"),
        "Invalid binding layout"
    );
    let parent = Directory::open(path.parent().unwrap()).map_err(checked)?;
    let version = parent
        .private_file_version(leaf)
        .map_err(checked)?
        .ok_or_else(|| anyhow::anyhow!("Binding disappeared"))?;
    anyhow::ensure!(
        version.length > storage::ID_RECORD_BYTES && allowed(),
        "No oversized session to migrate"
    );
    let input = parent.read_private(leaf).map_err(checked)?;
    anyhow::ensure!(
        crate::platform::FileIdentity::of(&input)? == version.id,
        "Original session file changed"
    );
    let verify = || -> Result<()> {
        parent.verify()?;
        if parent.private_file_version(leaf)? != Some(version) || !allowed() {
            return Err("Session changed during detail migration".into());
        }
        Ok(())
    };
    verify().map_err(checked)?;
    let dir = directory(true).map_err(checked)?;
    // A sparse or corrupt source must not fill the state volume. Allow
    // room for the original, escaped page data and publication.
    anyhow::ensure!(
        fs2::available_space(&dir.path)? >= version.length.saturating_mul(3),
        "Insufficient space to back up and migrate the binding"
    );
    let mut temp = tempfile::Builder::new()
        .prefix(".binding-")
        .tempfile_in(&dir.path)?;
    let hash = copy(&input, temp.as_file_mut(), version.length)?;
    temp.as_file().sync_all()?;
    verify().map_err(checked)?;
    let mut record = Value::Null;
    decode::read(temp.as_file(), &mut record, None)?;
    check_route(&path, &record).map_err(checked)?;
    let mut pages = Pages::new(&record);
    decode::read(temp.as_file(), &mut record, Some(&mut pages))?;
    prune_children(&mut record, &mut pages)?;
    prune_jobs(&mut record, &mut pages)?;
    pages.finish(&mut record)?;
    record["detail_backup_sha256"] = json!(hash);
    let encoded = serde_json::to_vec(&record)?;
    anyhow::ensure!(
        (encoded.len() as u64) < storage::ID_RECORD_BYTES,
        "Unresolved control data is too large"
    );
    let verified =
        storage::verify_metadata_at(&path, string(&record, "name"), &encoded).map_err(checked)?;
    anyhow::ensure!(verified == record, "Migrated session did not round-trip");
    verify().map_err(checked)?;
    dir.verify().map_err(checked)?;
    let backup = format!("original-{hash}.json");
    match temp.persist_noclobber(dir.path.join(&backup)) {
        Ok(_) => (),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => drop(e),
        Err(e) => return Err(e.error.into()),
    }
    dir.sync().map_err(checked)?;
    let saved_version = dir
        .private_file_version(&backup)
        .map_err(checked)?
        .ok_or_else(|| anyhow::anyhow!("Missing original session backup"))?;
    let saved = dir.read_private(&backup).map_err(checked)?;
    anyhow::ensure!(
        crate::platform::FileIdentity::of(&saved)? == saved_version.id,
        "Session backup was replaced"
    );
    anyhow::ensure!(
        copy(&saved, io::sink(), version.length)? == hash,
        "Session backup verification failed"
    );

    // Confirm the published head through an independent read connection.
    // Page bodies and links were checked inside the original transaction.
    pages::page(&record, None)?;
    let Some(_guard) =
        storage::writer_until(Instant::now() + Duration::from_millis(250)).map_err(checked)?
    else {
        anyhow::bail!("Session writer busy");
    };
    verify().map_err(checked)?;
    check_route(&path, &record).map_err(checked)?;
    let original_name = string(&record, "name").to_owned();
    storage::publish_record(&path, &mut record, || {
        dir.verify()?;
        if dir.private_file_version(&backup)? != Some(saved_version) {
            return Err("Session backup changed".into());
        }
        if storage::route_path(&original_name)
            .try_exists()
            .map_err(|e| e.to_string())?
            && source == leaf
        {
            return Err("Session label route changed".into());
        }
        verify()
    })
    .map_err(checked)?;
    let kind = if storage::in_id_layout(&record) {
        session_index::Kind::IdRecord
    } else {
        session_index::Kind::Record
    };
    session_index::note(&record, kind);
    Ok(())
}
