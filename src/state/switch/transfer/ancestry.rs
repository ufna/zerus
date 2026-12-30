//! Codex stores a paginated fork as a local tail and immutable parent cuts.
//! Transfer only those cuts. A later turn in the parent belongs to its owner.
use super::*;
use crate::state::codex_fork_history::{self, End, Source};
use std::fs::File;
use std::io::{Seek, SeekFrom};

const MISSING: &str =
    "Part of the inherited Codex history is missing or invalid. The original was kept.";

pub(super) fn resolve(
    record: &Value,
    target_home: &Path,
    leaf: &mut Prepared,
    budget: &Budget,
) -> Result<()> {
    let id = string(record, "conversation_id");
    // Older agents and importers also use non-rollout transcript files.
    if !codex_fork_history::named(&leaf.source, id) {
        return Ok(());
    }
    let first = provider_messages::first_line(&mut leaf._source_file, "codex", id)?;
    let chain = codex_fork_history::chain(record, &leaf.source, &first);
    if !chain.paginated {
        return Ok(());
    }
    if chain.unavailable || !first.ends_with(b"\n") {
        return Err(MISSING.into());
    }
    let local = leaf.source == leaf.target;
    for mut parent in chain.sources.into_iter().rev() {
        let stamp = regular_stamp(&parent.file, budget)?;
        let bytes = cut(&mut parent, budget)?;
        if bytes == 0 || bytes > stamp.bytes || regular(&parent.path, budget)?.1 != stamp {
            return Err(MISSING.into());
        }
        let target = if local {
            parent.path.clone()
        } else {
            target_path(record, target_home, &parent.path)?
        };
        let prepared = prepare(
            parent.path,
            (parent.file, stamp),
            target,
            Some(bytes),
            budget,
        )?;
        if !local {
            prepared.validate(budget)?;
        }
        leaf.ancestors.push(prepared);
    }
    let checkpoint = replay::check(record, target_home, leaf, budget)?;
    if let Some(old) = leaf
        .destination
        .filter(|stamp| stamp.bytes < leaf.source_stamp.bytes)
    {
        leaf.snapshot = Some(snapshot(leaf, id, &first, old, budget)?);
    }
    if let Some(checkpoint) = checkpoint {
        if !local && leaf.snapshot.is_none() {
            leaf.validate(budget)?;
        }
        let mut snapshot = match leaf.snapshot.take() {
            Some(existing) => existing,
            None => fresh(leaf, id, &first)?,
        };
        snapshot.checkpoint = checkpoint;
        leaf.snapshot = Some(snapshot);
    }
    Ok(())
}

fn cut(source: &mut Source, budget: &Budget) -> Result<u64> {
    let End::Rows(end) = source.end else {
        return Ok(source.len);
    };
    // Older rollouts have only a row boundary. A paginated parent's
    // own first ordinal can be nonzero. Never buffer a complete event.
    let file = &mut source.file;
    file.rewind().map_err(|e| e.to_string())?;
    let first = provider_messages::first_line(file, "codex", &source.thread)?;
    let header: Value = serde_json::from_slice(&first).map_err(|_| MISSING)?;
    let start = header["ordinal"].as_u64().unwrap_or(0);
    let mut remaining = end.checked_sub(start).ok_or(MISSING)?;
    file.rewind().map_err(|e| e.to_string())?;
    let mut offset = 0;
    let mut chunk = [0; 65536];
    while offset < source.len && remaining > 0 {
        let n = (source.len - offset).min(chunk.len() as u64) as usize;
        file.read_exact(&mut chunk[..n]).map_err(|_| MISSING)?;
        budget.progress()?;
        for (i, byte) in chunk[..n].iter().enumerate() {
            if *byte == b'\n' {
                remaining -= 1;
                if remaining == 0 {
                    return Ok(offset + i as u64 + 1);
                }
            }
        }
        offset += n as u64;
    }
    Err(MISSING.into())
}

#[derive(Debug)]
pub(super) struct Snapshot {
    pub(super) id: String,
    header: Vec<u8>,
    pub(super) checkpoint: Vec<u8>,
}

/// A failed bootstrap may have left an older exact copy. Never replace
/// or append to it, even if it is still a prefix. Publish a distinct native
/// snapshot and fork that ID, keeping the original journal lineage.
fn snapshot(
    leaf: &mut Prepared,
    id: &str,
    first: &[u8],
    old: Stamp,
    budget: &Budget,
) -> Result<Snapshot> {
    let conflict = "the target account already has a different copy of this conversation";
    if !session_id::canonical(id)
        || old.bytes < first.len() as u64
        || digest_pinned(old, budget, || regular(&leaf.target, budget))?
            != digest_prefix(leaf.source_stamp, Some(old.bytes), budget, || {
                regular(&leaf.source, budget)
            })?
    {
        return Err(conflict.into());
    }
    let file = leaf._destination_file.as_mut().ok_or(conflict)?;
    file.seek(SeekFrom::End(-1)).map_err(|_| conflict)?;
    let mut last = [0];
    file.read_exact(&mut last).map_err(|_| conflict)?;
    if last[0] != b'\n' {
        return Err(conflict.into());
    }
    fresh(leaf, id, first)
}

fn fresh(leaf: &mut Prepared, id: &str, first: &[u8]) -> Result<Snapshot> {
    let conflict = "Could not create a private Codex history snapshot. The original was kept.";
    if !session_id::canonical(id) {
        return Err(conflict.into());
    }
    let fresh = uuid::Uuid::new_v4().to_string();
    let mut expected: Value = serde_json::from_slice(first).map_err(|_| conflict)?;
    expected["payload"]["id"] = json!(fresh);
    if expected["payload"]["session_id"] == id {
        expected["payload"]["session_id"] = json!(fresh);
    }
    // Preserve native byte offsets and refuse any substitution outside the
    // two identity fields. Never search or replace text in messages.
    let header = std::str::from_utf8(first)
        .map_err(|_| conflict)?
        .replace(id, &fresh)
        .into_bytes();
    if header.len() != first.len()
        || serde_json::from_slice::<Value>(&header).map_err(|_| conflict)? != expected
    {
        return Err(conflict.into());
    }
    let name = leaf
        .target
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(conflict)?;
    let stem = name.strip_suffix(&format!("{id}.jsonl")).ok_or(conflict)?;
    let path = leaf.target.with_file_name(format!("{stem}{fresh}.jsonl"));
    if !std::fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Err(conflict.into());
    }
    leaf.target = path;
    leaf.destination = None;
    Ok(Snapshot {
        id: fresh,
        header,
        checkpoint: vec![],
    })
}

/// Retain the source digest for Archive's original-file check, independently
/// verify the transferred bytes when the native snapshot ID differs.
pub(super) fn stream(
    prepared: &Prepared,
    opened: (File, Stamp),
    budget: &Budget,
    out: &mut File,
) -> Result<(String, String)> {
    let mut replacement = prepared
        .snapshot
        .as_ref()
        .map_or(&[][..], |s| s.header.as_slice());
    let mut hash = prepared.snapshot.as_ref().map(|_| Sha256::new());
    let before = read_opened(
        opened,
        prepared.prefix,
        budget,
        || regular(&prepared.source, budget),
        &mut |bytes| {
            let n = replacement.len().min(bytes.len());
            let (header, rest) = replacement.split_at(n);
            replacement = rest;
            for chunk in [header, &bytes[n..]] {
                out.write_all(chunk).map_err(|e| e.to_string())?;
                if let Some(hash) = &mut hash {
                    hash.update(chunk);
                }
            }
            Ok(())
        },
    )?;
    if let (Some(snapshot), Some(hash)) = (&prepared.snapshot, &mut hash) {
        out.write_all(&snapshot.checkpoint)
            .map_err(|e| e.to_string())?;
        hash.update(&snapshot.checkpoint);
    }
    let transferred = hash.map_or_else(|| before.clone(), |hash| format!("{:x}", hash.finalize()));
    Ok((before, transferred))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const ROOT: &str = "11111111-1111-4111-8111-111111111111";
    const FORK: &str = "22222222-2222-4222-8222-222222222222";
    const LEAF: &str = "33333333-3333-4333-8333-333333333333";

    fn rollout(home: &Path, id: &str, ordinal: u64, base: Value) -> (PathBuf, Value) {
        let dir = home.join("sessions/2026/01/01");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("rollout-2026-01-01T10-00-00-{id}.jsonl"));
        let header = json!({"type":"session_meta","ordinal":ordinal,"payload":{
            "id":id,"session_id":id,"history_mode":"paginated",
            "forked_from_id":base["thread_id"],"history_base":base
        }});
        let data = format!("{header}\n{{\"message\":\"{id}\"}}\n");
        fs::write(&path, &data).unwrap();
        crate::platform::make_private(&File::open(&path).unwrap()).unwrap();
        let cut =
            json!({"thread_id":id,"end_byte_offset":data.len(),"end_ordinal_exclusive":ordinal+2});
        (path, cut)
    }

    fn fixture(home: &Path) -> (Value, PathBuf, PathBuf) {
        let (root, root_cut) = rollout(home, ROOT, 0, Value::Null);
        let (fork, mut fork_cut) = rollout(home, FORK, 2, root_cut);
        fork_cut["end_byte_offset"] = Value::Null;
        let (leaf, _) = rollout(home, LEAF, 4, fork_cut);
        (
            json!({"agent":"codex","conversation_id":LEAF,"agent_home":home,"transcript":leaf}),
            root,
            fork,
        )
    }

    fn plan(record: &Value, home: &Path) -> Box<Prepared> {
        let Admission::Ready(plan) = check(record, home).unwrap() else {
            panic!()
        };
        plan
    }

    fn append(path: &Path) {
        fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all(b"{\"later\":true}\n")
            .unwrap();
    }

    #[test]
    fn a_foreign_checkpoint_in_a_parent_is_recovered_only_through_its_fork_cut() {
        let temp = crate::platform::user_tempdir();
        let home = temp.path();
        let (root, mut cut) = rollout(home, ROOT, 0, Value::Null);
        let (leaf, _) = rollout(home, LEAF, 2, Value::Null);
        let header = |path| -> Value {
            let data = fs::read_to_string(path).unwrap();
            serde_json::from_str(data.lines().next().unwrap()).unwrap()
        };
        let mut parent = header(&root);
        parent["payload"]["model_provider"] = json!("previous");
        let compact = json!({"type":"compacted","ordinal":1,"payload":{"replacement_history":[
            {"type":"compaction","encrypted_content":"opaque"}
        ]}});
        let prefix = format!("{parent}\n{compact}\n");
        cut["end_byte_offset"] = json!(prefix.len());
        let later = json!({"type":"compacted","ordinal":2,"payload":{"replacement_history":[]}});
        fs::write(&root, format!("{prefix}{later}\n")).unwrap();
        let mut child = header(&leaf);
        child["payload"]["history_base"] = cut;
        child["payload"]["forked_from_id"] = json!(ROOT);
        child["payload"]["model_provider"] = json!("openai");
        child["timestamp"] = json!("2026-01-01T10:00:00.000Z");
        fs::write(&leaf, format!("{child}\n")).unwrap();
        let record =
            json!({"agent":"codex","conversation_id":LEAF,"agent_home":home,"transcript":leaf});
        let original = fs::read(&root).unwrap();
        let prepared = recovery(&record).unwrap().unwrap();
        let published = copy(&prepared).unwrap();
        assert_eq!(fs::read(&root).unwrap(), original);
        let data = fs::read_to_string(published.path).unwrap();
        let last: Value = serde_json::from_str(data.lines().next_back().unwrap()).unwrap();
        assert_eq!(last["ordinal"], 3);
        assert_eq!(last["payload"]["replacement_history"], json!([]));
    }

    #[cfg(unix)]
    #[test]
    fn native_parent_modes_preserve_sources_and_publish_private_copies() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let (record, root, fork) = fixture(temp.path());
        let set = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let next = temp.path().join("next");
        let directory = root.parent().unwrap();
        set(directory, 0o755);
        set(&fork, 0o640);
        for unsafe_mode in [0o664, 0o646] {
            set(&root, unsafe_mode);
            assert!(check(&record, &next).is_err());
        }
        set(&root, 0o644);
        set(directory, 0o775);
        assert!(check(&record, &next).is_err());
        set(directory, 0o755);
        let alias = directory.join("another-link");
        fs::hard_link(&root, &alias).unwrap();
        assert!(check(&record, &next).is_err());
        fs::remove_file(alias).unwrap();
        assert!(!next.exists());
        let ready = plan(&record, &next);
        copy(&ready).unwrap();
        assert_eq!(mode(&root), 0o644);
        assert_eq!(mode(&fork), 0o640);
        assert_eq!(ready.ancestors.len(), 2);
        for parent in &ready.ancestors {
            assert_eq!(mode(&parent.target), 0o600);
        }
    }

    #[test]
    fn streams_only_inherited_cuts_and_reuses_longer_matching_ancestors() {
        let temp = crate::platform::user_tempdir();
        let (record, root, fork) = fixture(temp.path());
        let next = temp.path().join("next");
        let before = [fs::read(&root).unwrap(), fs::read(&fork).unwrap()];
        append(&root);
        append(&fork);
        let prepared = plan(&record, &next);
        assert!(!next.exists());
        assert_eq!(prepared.ancestors.len(), 2);
        let copied = copy(&prepared).unwrap();
        assert_eq!(
            fs::read(copied.path).unwrap(),
            fs::read(&prepared.source).unwrap()
        );
        for (ancestor, bytes) in prepared.ancestors.iter().zip(&before) {
            assert_eq!(fs::read(&ancestor.target).unwrap(), *bytes);
            append(&ancestor.target);
        }
        #[cfg(target_os = "linux")]
        assert_eq!(
            copied.source.bytes(),
            prepared.source_stamp.bytes + before.iter().map(|b| b.len() as u64).sum::<u64>()
        );
        let second = plan(&record, &next);
        assert!(!copy(&second).unwrap().created);
        assert_eq!(
            fs::read(&second.ancestors[0].target).unwrap(),
            fs::read(root).unwrap()
        );
    }

    #[test]
    fn refuses_missing_cyclic_conflicting_or_changed_history_before_launch() {
        let temp = crate::platform::user_tempdir();
        let (record, root, _) = fixture(temp.path());
        let next = temp.path().join("next");
        let prepared = plan(&record, &next);
        let target = &prepared.ancestors[0].target;
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, b"different").unwrap();
        assert!(check(&record, &next)
            .unwrap_err()
            .contains("different copy"));
        fs::remove_file(target).unwrap();
        let prepared = plan(&record, &next);
        append(&root);
        assert!(copy(&prepared).is_err());
        assert!(!prepared.target.exists());
        fs::remove_file(&root).unwrap();
        assert!(check(&record, &next).unwrap_err().contains("inherited"));
        rollout(
            temp.path(),
            ROOT,
            0,
            json!({"thread_id":LEAF,"end_ordinal_exclusive":1}),
        );
        assert!(check(&record, &next).is_err());
        assert!(!prepared.target.exists());
    }

    #[test]
    fn rechecks_the_selected_leaf_and_published_ancestors_under_admission() {
        let temp = crate::platform::user_tempdir();
        let (record, _, _) = fixture(temp.path());
        let next = temp.path().join("next");
        let prepared = plan(&record, &next);
        let error = copy_guarded(&prepared, || {
            append(&prepared.source);
            Ok(())
        })
        .unwrap_err();
        assert!(error.contains("changed"), "{error}");
        assert!(!prepared.ancestors[0].target.exists());

        // A newly published Windows parent stays write-protected until the
        // final guard. Reuse an existing matching parent to exercise a writer
        // that CAN change the destination before admission.
        #[cfg(windows)]
        {
            let parent = &prepared.ancestors[0];
            fs::create_dir_all(parent.target.parent().unwrap()).unwrap();
            fs::copy(&parent.source, &parent.target).unwrap();
        }
        let prepared = plan(&record, &next);
        let error = copy_guarded(&prepared, || {
            if prepared.target.exists() {
                append(&prepared.ancestors[0].target);
            }
            Ok(())
        })
        .unwrap_err();
        assert!(error.contains("Inherited Codex history changed"), "{error}");
        assert!(prepared.target.exists());
    }

    #[cfg(windows)]
    #[test]
    fn newly_published_parent_blocks_writers_until_final_admission() {
        use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;

        let temp = crate::platform::user_tempdir();
        let (record, _, _) = fixture(temp.path());
        let prepared = plan(&record, &temp.path().join("next"));
        let parent = &prepared.ancestors[0];
        let checked = std::cell::Cell::new(false);
        copy_guarded(&prepared, || {
            if prepared.target.exists() {
                let error = fs::OpenOptions::new()
                    .append(true)
                    .open(&parent.target)
                    .unwrap_err();
                assert_eq!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));
                checked.set(true);
            }
            Ok(())
        })
        .unwrap();
        assert!(checked.get());
        assert_eq!(
            fs::read(&parent.target).unwrap(),
            fs::read(&parent.source).unwrap()
        );
        append(&parent.target);
    }

    #[test]
    fn leaves_a_stale_prefix_intact_and_forks_a_distinct_complete_snapshot() {
        let temp = crate::platform::user_tempdir();
        let (record, _, _) = fixture(temp.path());
        let next = temp.path().join("next");
        let old = plan(&record, &next);
        let before = fs::read(&old.source).unwrap();
        fs::create_dir_all(old.target.parent().unwrap()).unwrap();
        fs::write(&old.target, &before).unwrap();
        append(&old.source);
        let prepared = plan(&record, &next);
        let alias = prepared.snapshot_id().unwrap();
        let copy = copy(&prepared).unwrap();
        assert_ne!(alias, LEAF);
        assert_eq!(fs::read(&old.target).unwrap(), before);
        let text = fs::read_to_string(copy.path).unwrap();
        let (first, rest) = text.split_once('\n').unwrap();
        let payload = &serde_json::from_str::<Value>(first).unwrap()["payload"];
        assert_eq!(payload["id"], alias);
        assert_eq!(payload["session_id"], alias);
        assert_eq!(payload["history_base"]["thread_id"], FORK);
        assert_eq!(
            rest,
            fs::read_to_string(&old.source)
                .unwrap()
                .split_once('\n')
                .unwrap()
                .1
        );
        #[cfg(target_os = "linux")]
        copy.source.pin().unwrap()(&record).unwrap();
        fs::write(&old.target, b"unrelated\n").unwrap();
        assert!(check(&record, &next)
            .unwrap_err()
            .contains("different copy"));
    }
}
