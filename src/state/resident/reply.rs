//! A result belongs to the original local agent process tree. A request
//! token, a session label or inherited shell variables alone prove nothing.
use super::{live, platform, process_index_writer, storage, Digest, Sha256, Target, Value};
use crate::caller::environment::environment;
use crate::state::{process_index::pins::FIELD, session_graph};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

// An in-pane relaunch can preserve every target field. Bind the proposal
// to both kernel births from the original supervisor and child as well.
fn fingerprint(record: &Value) -> Option<String> {
    let pin = process_index_writer::original_pin(record)?;
    let bytes = serde_json::to_vec(&(
        "zerus-resident-reply-v1",
        pin,
        record["name"].as_str()?,
        record["conversation_id"].as_str()?,
    ))
    .ok()?;
    Some(format!("{:x}", Sha256::digest(bytes)))
}

pub(super) fn reply_launch_matches(record: &Value, launch: &str) -> bool {
    fingerprint(record).as_deref() == Some(launch)
}

pub(crate) fn reply_launch(target: &Target) -> Option<String> {
    if !target.valid() || !target.name.starts_with("codex/") {
        return None;
    }
    let record = target.binding()?;
    live(&record)?;
    fingerprint(&record)
}

pub(crate) fn reply_origin(target: &Target, launch: &str) -> bool {
    target.valid() && target.name.starts_with("codex/") && prove(target, launch).is_some()
}

fn prove(target: &Target, launch: &str) -> Option<()> {
    let record = target.binding()?;
    let owner = live(&record)?;
    if !reply_launch_matches(&record, launch) {
        return None;
    }
    // Prove descent before checking any wrapper's launch environment.
    // The strict caller reader also corroborates the indexed route and start.
    let caller =
        session_graph::caller_record_for(&target.name, &target.run_id, Some(&target.session_id))
            .ok()??;
    if !target.exact(&caller)
        || storage::in_id_layout(&caller) != storage::in_id_layout(&record)
        || caller[FIELD] != record[FIELD]
    {
        return None;
    }
    let root = storage::existing_absolute_root().ok()?;
    let label = record["launch_label"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(&target.name);
    let mut pid = std::process::id();
    let mut chain = Vec::new();
    let mut budget = 2usize << 20;
    loop {
        if pid == 0 || chain.len() == 32 || chain.iter().any(|(seen, _)| *seen == pid) {
            return None;
        }
        let process = platform::process_identity(pid)?;
        let parent = process.parent;
        chain.push((pid, process));
        let bytes = environment(pid).ok()?;
        budget = budget.checked_sub(bytes.len())?;
        if !consistent(&bytes, target, label, &root, pid == owner) {
            return None;
        }
        if pid == owner {
            break;
        }
        pid = parent;
    }

    let current = target.same_slot(&record)?;
    if current[FIELD] != record[FIELD] || live(&current)? != owner {
        return None;
    }
    // Refuse a replaced wrapper or an orphan whose parent changed during
    // the read. The original child and supervisor also have kernel birth pins.
    for (pid, original) in chain {
        if platform::process_identity(pid)? != original {
            return None;
        }
    }
    Some(())
}

// The launcher exports the canonical state root and session identity to
// the original child. Wrappers may clear their environment. A nested
// session with conflicting evidence must never report for its ancestor.
fn consistent(bytes: &[u8], target: &Target, label: &str, root: &Path, owner: bool) -> bool {
    let expected = [
        (b"HGS_SESSION=".as_slice(), target.name.as_bytes()),
        (b"HGS_RUN_ID=".as_slice(), target.run_id.as_bytes()),
        (b"HGS_SESSION_ID=".as_slice(), target.session_id.as_bytes()),
        (b"HGS_STATE_DIR=".as_slice(), root.as_os_str().as_bytes()),
    ];
    let mut seen = [false; 4];
    for entry in bytes.split(|byte| *byte == 0) {
        for (i, &(key, value)) in expected.iter().enumerate() {
            let Some(actual) = entry.strip_prefix(key) else {
                continue;
            };
            let matches = actual == value || (i == 0 && actual == label.as_bytes());
            if seen[i] || !matches {
                return false;
            }
            seen[i] = true;
        }
    }
    !owner || seen.into_iter().all(|present| present)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrappers_may_clear_context_but_cannot_change_the_launch_scope() {
        let target = Target {
            name: "codex/p/current".into(),
            session_id: "s".into(),
            run_id: "r".into(),
            conversation_id: "c".into(),
        };
        let check = |bytes: &[u8], owner| {
            consistent(
                bytes,
                &target,
                "codex/p/original",
                Path::new("/state"),
                owner,
            )
        };
        let original =
            b"HGS_SESSION=codex/p/original\0HGS_RUN_ID=r\0HGS_SESSION_ID=s\0HGS_STATE_DIR=/state\0";
        assert!(check(original, true));
        assert!(check(b"HGS_SESSION=codex/p/current", false));
        assert!(check(b"", false));
        assert!(!check(b"", true));
        for foreign in [
            "HGS_SESSION=codex/p/nested",
            "HGS_RUN_ID=other",
            "HGS_SESSION_ID=other",
            "HGS_STATE_DIR=/other",
            "HGS_RUN_ID=r\0HGS_RUN_ID=r",
        ] {
            assert!(!check(foreign.as_bytes(), false));
        }
    }
}
