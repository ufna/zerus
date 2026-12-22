//! A streaming private conversation copy into the selected account. Publication
//! never replaces an existing destination, including one that arrived late.
use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::time::{Duration, Instant};
mod ancestry;
mod destination;
mod replay;
use crate::state::repositories::directory::Directory;

const IO_TIME: Duration = Duration::from_secs(10);

pub(in crate::state) fn supported(agent: &str) -> bool {
    matches!(agent, "claude" | "codex")
}

/// Where the target account's agent looks for this conversation: Claude's
/// project folder of the session's launch directory, or Codex's dated
/// sessions folder (the source rollout's own date when it has one).
pub(in crate::state) fn target_path(
    record: &Value,
    target_home: &Path,
    source: &Path,
) -> Result<PathBuf> {
    let id = string(record, "conversation_id");
    match string(record, "agent") {
        "claude" => Ok(target_home
            .join("projects")
            .join(crate::cli::claude_history_folder(string(
                record,
                "launch_dir",
            )))
            .join(format!("{id}.jsonl"))),
        "codex" => {
            let file = source
                .file_name()
                .ok_or("the conversation file has no name")?;
            let dated: Vec<String> = source
                .ancestors()
                .skip(1)
                .take(3)
                .filter_map(|dir| {
                    dir.file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_owned)
                })
                .collect();
            let digits = |part: &String, len: usize| {
                part.len() == len && part.chars().all(|c| c.is_ascii_digit())
            };
            let (year, month, day) = match dated.as_slice() {
                [day, month, year] if digits(year, 4) && digits(month, 2) && digits(day, 2) => {
                    (year.clone(), month.clone(), day.clone())
                }
                _ => {
                    let today = chrono::Local::now();
                    (
                        today.format("%Y").to_string(),
                        today.format("%m").to_string(),
                        today.format("%d").to_string(),
                    )
                }
            };
            Ok(target_home
                .join("sessions")
                .join(year)
                .join(month)
                .join(day)
                .join(file))
        }
        _ => Err("this agent cannot move its conversation to another account".into()),
    }
}

/// Switch reads exactly the admitted regular file, in bounded chunks. Only
/// completed I/O extends its stall deadline. Move has an independent wire
/// protocol and must keep its absolute deadline and per-file transport cap.
pub(in crate::state) struct Budget {
    until: std::cell::Cell<Instant>,
    wire_limit: Option<u64>,
}

impl Budget {
    fn new(wire_limit: Option<u64>) -> Self {
        Self { until: std::cell::Cell::new(Instant::now() + IO_TIME), wire_limit }
    }

    pub(in crate::state) fn for_move(max_bytes: u64) -> Self {
        Self::new(Some(max_bytes))
    }

    fn check(&self) -> Result<()> {
        if Instant::now() >= self.until.get() {
            return Err("conversation validation exceeded its time limit".into());
        }
        Ok(())
    }

    fn progress(&self) -> Result<()> {
        self.check()?;
        if self.wire_limit.is_none() {
            self.until.set(Instant::now() + IO_TIME);
        }
        Ok(())
    }

    fn admit(&self, len: u64) -> Result<()> {
        if let Some(max) = self.wire_limit {
            if len > max {
                return Err(format!("conversation exceeds the {} MiB move limit", max >> 20));
            }
        }
        self.check()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(target_os = "linux", derive(serde::Deserialize, serde::Serialize))]
struct Stamp {
    identity: crate::platform::FileIdentity,
    bytes: u64,
}

fn regular(path: &Path, budget: &Budget) -> Result<(std::fs::File, Stamp)> {
    budget.check()?;
    let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("a conversation must be a regular file, never a link or special file".into());
    }
    budget.admit(metadata.len())?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    let file = crate::platform::no_follow(&mut options)
        .open(path)
        .map_err(|e| e.to_string())?;
    let stamp = regular_stamp(&file, budget)?;
    Ok((file, stamp))
}

/// No-follow, snapshot-length streaming with deadline checks around every chunk,
/// plus an open-object and final path witness. No full history is held in RAM.
pub(in crate::state) fn read_regular(
    path: &Path,
    budget: &Budget,
    mut consume: impl FnMut(&[u8]) -> Result<()>,
) -> Result<String> {
    read_opened(
        regular(path, budget)?,
        None,
        budget,
        || regular(path, budget),
        &mut consume,
    )
}

fn read_opened(
    (mut file, before): (std::fs::File, Stamp),
    prefix: Option<u64>,
    budget: &Budget,
    reopen: impl FnOnce() -> Result<(std::fs::File, Stamp)>,
    consume: &mut impl FnMut(&[u8]) -> Result<()>,
) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    let bytes = prefix.unwrap_or(before.bytes);
    if bytes > before.bytes {
        return Err("The conversation is shorter than its inherited history".into());
    }
    while total < bytes {
        budget.check()?;
        let remaining = (bytes - total).min(buffer.len() as u64) as usize;
        let count = file
            .read(&mut buffer[..remaining])
            .map_err(|e| e.to_string())?;
        budget.check()?;
        if count == 0 {
            break;
        }
        total += count as u64;
        consume(&buffer[..count])?;
        hasher.update(&buffer[..count]);
        budget.progress()?;
    }
    let (identity, metadata) =
        crate::platform::FileIdentity::with_metadata(&file).map_err(|e| e.to_string())?;
    let (_, current) = reopen()?;
    if total != bytes
        || metadata.len() != before.bytes
        || identity != before.identity
        || current != before
    {
        return Err("the conversation changed while it was read".into());
    }
    budget.check()?;
    Ok(format!("{:x}", hasher.finalize()))
}

pub(in crate::state) fn digest(path: &Path, budget: &Budget) -> Result<String> {
    read_regular(path, budget, |_| Ok(()))
}

// Never start a second pass over an unadmitted replacement, including
// a file that has grown since the previous pass.
fn digest_pinned(
    stamp: Stamp,
    budget: &Budget,
    open: impl Fn() -> Result<(std::fs::File, Stamp)>,
) -> Result<String> {
    digest_prefix(stamp, None, budget, open)
}

fn digest_prefix(
    stamp: Stamp,
    prefix: Option<u64>,
    budget: &Budget,
    open: impl Fn() -> Result<(std::fs::File, Stamp)>,
) -> Result<String> {
    let opened = open()?;
    if opened.1 != stamp {
        return Err("the conversation changed between checks".into());
    }
    read_opened(opened, prefix, budget, open, &mut |_| Ok(()))
}

fn regular_at(
    directory: &crate::state::repositories::directory::Directory,
    name: &str,
    budget: &Budget,
) -> Result<(std::fs::File, Stamp)> {
    budget.check()?;
    let file = destination::open(directory, name, false)?;
    let stamp = regular_stamp(&file, budget)?;
    Ok((file, stamp))
}

fn regular_stamp(file: &std::fs::File, budget: &Budget) -> Result<Stamp> {
    let (identity, metadata) =
        crate::platform::FileIdentity::with_metadata(file).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("a conversation must be a regular file, never a link or special file".into());
    }
    budget.admit(metadata.len())?;
    Ok(Stamp {
        identity,
        bytes: metadata.len(),
    })
}

#[derive(Debug)]
pub(in crate::state) enum Admission {
    Ready(Box<Prepared>),
    Unavailable(&'static str),
}

/// The destination's original absence or exact object survives the pause.
/// An entry that appears or changes after admission is never adopted.
#[derive(Debug)]
pub(in crate::state) struct Prepared {
    source: PathBuf,
    source_stamp: Stamp,
    _source_file: std::fs::File,
    wire_limit: Option<u64>,
    target: PathBuf,
    destination: Option<Stamp>,
    _destination_file: Option<std::fs::File>,
    directory: destination::Destination,
    // Parents are copied oldest first, and only up to the native fork cut.
    ancestors: Vec<Prepared>,
    prefix: Option<u64>,
    snapshot: Option<ancestry::Snapshot>,
}

impl Prepared {
    #[cfg(target_os = "linux")]
    pub(super) fn bytes(&self) -> u64 {
        self.ancestors.iter().fold(self.source_stamp.bytes, |bytes, ancestor| {
            bytes.saturating_add(ancestor.copy_len())
        })
    }

    fn copy_len(&self) -> u64 {
        self.prefix.unwrap_or(self.source_stamp.bytes)
    }

    fn checkpoint_len(&self) -> u64 {
        self.snapshot.as_ref().map_or(0, |s| s.checkpoint.len() as u64)
    }

    pub(in crate::state) fn warn_recovery(&self) {
        if self.checkpoint_len() > 0 {
            eprintln!("hgs: {}", replay::WARNING);
        }
    }

    pub(in crate::state) fn snapshot_id(&self) -> Option<&str> {
        self.snapshot.as_ref().map(|snapshot| snapshot.id.as_str())
    }
}

/// A same-account fork can also inherit a foreign window from an older
/// Switch. Pin its existing parents in place. Only a new snapshot may be
/// published, and only after the caller revalidates the launch.
pub(in crate::state) fn recovery(record: &Value) -> Result<Option<Box<Prepared>>> {
    let id = string(record, "conversation_id");
    let source = Path::new(string(record, "transcript"));
    if record["agent"] != "codex" || !session_id::canonical(id)
        || !codex_fork_history::named(source, id) || !source.is_file()
    {
        return Ok(None);
    }
    let account = if string(record, "agent_home").is_empty() {
        home().join(".codex")
    } else {
        PathBuf::from(string(record, "agent_home"))
    };
    let account = crate::platform::canonical(&account).map_err(|e| e.to_string())?;
    let path = crate::platform::canonical(source).map_err(|e| e.to_string())?;
    if !(path.starts_with(account.join("sessions")) || path.starts_with(account.join("archived_sessions"))) {
        return Ok(None);
    }
    let budget = &Budget::new(None);
    let mut leaf = prepare(path.clone(), regular(source, budget)?, path, None, budget)?;
    ancestry::resolve(record, &account, &mut leaf, budget)?;
    Ok((leaf.checkpoint_len() != 0).then(|| Box::new(leaf)))
}

pub(in crate::state) fn check_resume(record: &Value) -> Result<()> {
    if recovery(record)?.is_some() {
        return Err("Cannot safely resume this exact Codex conversation. Fork it to continue with recent text only. The original history is unchanged.".into());
    }
    Ok(())
}

/// Only a missing/unlocatable source permits the documented study-prompt
/// fallback. Unsafe objects, conflicting destinations and failed validation
/// refuse before pause/archive, instead of silently choosing another action.
pub(in crate::state) fn check(record: &Value, target_home: &Path) -> Result<Admission> {
    check_with(record, target_home, &Budget::new(None))
}

pub(in crate::state) fn check_with(record: &Value, target_home: &Path, budget: &Budget) -> Result<Admission> {
    budget.check()?;
    let id = string(record, "conversation_id");
    if id.is_empty() {
        return Err("the session has no confirmed conversation to move".into());
    }
    let source = PathBuf::from(string(record, "transcript"));
    let named = source
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.contains(id));
    if !named {
        return Ok(Admission::Unavailable(
            "the conversation file is unavailable",
        ));
    }
    let (source_file, source_stamp) = match std::fs::symlink_metadata(&source) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Admission::Unavailable(
                "the conversation file is unavailable",
            ))
        }
        Err(error) => return Err(error.to_string()),
        Ok(_) => regular(&source, budget)?,
    };
    let target = target_path(record, target_home, &source)?;
    if target == source {
        return Ok(Admission::Unavailable(
            "the conversation already belongs to this account",
        ));
    }
    let mut prepared = prepare(source, (source_file, source_stamp), target, None, budget)?;
    if record["agent"] == "codex" && budget.wire_limit.is_none() {
        ancestry::resolve(record, target_home, &mut prepared, budget)?;
    }
    prepared.validate(budget)?;
    Ok(Admission::Ready(Box::new(prepared)))
}

fn prepare(
    source: PathBuf,
    (source_file, source_stamp): (std::fs::File, Stamp),
    target: PathBuf,
    prefix: Option<u64>,
    budget: &Budget,
) -> Result<Prepared> {
    let directory =
        destination::Destination::pin(target.parent().ok_or("invalid conversation path")?)?;
    let existing = match std::fs::symlink_metadata(&target) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
        Ok(_) => Some(regular(&target, budget)?),
    };
    Ok(Prepared {
        source,
        source_stamp,
        _source_file: source_file,
        wire_limit: budget.wire_limit,
        target,
        destination: existing.as_ref().map(|entry| entry.1),
        _destination_file: existing.map(|entry| entry.0),
        directory,
        prefix,
        ancestors: vec![],
        snapshot: None,
    })
}

impl Prepared {
    fn validate(&self, budget: &Budget) -> Result<()> {
        if let Some(original) = self.destination {
            if (self.prefix.is_none() && original.bytes != self.source_stamp.bytes)
                || original.bytes < self.copy_len()
                || digest_prefix(original, self.prefix, budget, || regular(&self.target, budget))?
                    != digest_prefix(self.source_stamp, self.prefix, budget, || regular(&self.source, budget))?
            {
                return Err("the target account already has a different copy of this conversation".into());
            }
            if regular(&self.target, budget)?.1 != original {
                return Err("the destination changed during preflight".into());
            }
        }
        self.directory.verify()?;
        budget.check()
    }
}

/// Keep the state writer only over publication and the actual launch. The
/// caller revalidates its selection under each fresh guard. Both files and
/// their directory pins stay in custody until the final guard is acquired.
pub(in crate::state) fn copy_guarded<G>(
    prepared: &Prepared,
    admit: impl Fn() -> Result<G>,
) -> Result<(Copy, G)> {
    let mut created = vec![];
    let mut parents = vec![];
    let admit_parent = || {
        let guard = admit()?;
        if regular(&prepared.source, &Budget::new(None))?.1 != prepared.source_stamp {
            return Err("The conversation changed before publishing inherited history".into());
        }
        Ok(guard)
    };
    for ancestor in &prepared.ancestors {
        if ancestor.source == ancestor.target {
            continue;
        }
        let (mut copy, guard) = transfer(ancestor, |_| admit_parent(), |_| Ok(()), admit_parent, &created)?;
        drop(guard);
        created.append(&mut copy.created_dirs);
        parents.push(copy);
    }
    let check = || {
        let guard = admit()?;
        let budget = &Budget::new(None);
        let mut published = parents.iter();
        for ancestor in &prepared.ancestors {
            ancestor.directory.verify()?;
            if regular(&ancestor.source, budget)?.1 != ancestor.source_stamp
                || (ancestor.source != ancestor.target && {
                    let copy = published.next().ok_or("Missing inherited Codex history")?;
                    regular(&copy.path, budget)?.1 != copy.identity
                })
            {
                return Err("Inherited Codex history changed before launch".into());
            }
        }
        for directory in &created {
            directory.verify()?;
        }
        Ok(guard)
    };
    transfer(prepared, |_| check(), |_| Ok(()), check, &created)
}

pub(in crate::state) fn copy(prepared: &Prepared) -> Result<Copy> {
    copy_guarded(prepared, || Ok(())).map(|(copy, ())| copy)
}

/// The copied conversation in the target account, with the evidence needed to
/// undo only this switch's own copy. `created` is false when the destination
/// already existed at preflight (a pre-existing copy is never removed), and
/// `identity` is the exact object published, so a replacement is never removed.
pub(in crate::state) struct Copy {
    pub path: PathBuf,
    created: bool,
    identity: Stamp,
    created_dirs: Vec<Directory>,
    // Hold each newly published parent until the leaf's final name check.
    // A pre-existing file is already pinned by Prepared.
    _published_parent: Option<std::fs::File>,
    #[cfg(target_os = "linux")]
    pub source: Frontier,
    #[cfg(windows)]
    directory: crate::state::repositories::directory::Directory,
    #[cfg(windows)]
    name: String,
}

impl std::fmt::Debug for Copy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Copy")
            .field("path", &self.path)
            .field("created", &self.created)
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

#[cfg(target_os = "linux")]
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(in crate::state) struct Frontier {
    path: PathBuf,
    fingerprint: (String, Stamp),
    #[serde(default)]
    inherited_bytes: u64,
}

#[cfg(target_os = "linux")]
impl Frontier {
    pub(super) fn bytes(&self) -> u64 {
        self.fingerprint.1.bytes.saturating_add(self.inherited_bytes)
    }

    /// Hash outside Root. Keep the exact file open and bind the digest to
    /// its Linux change time as well as its identity, length and mtime.
    /// Pause and Archive can then check it cheaply under their writer lock.
    pub(super) fn pin(&self) -> Result<impl Fn(&Value) -> Result<()> + '_> {
        use std::os::unix::fs::MetadataExt;
        let changed = "The original conversation changed after it was copied";
        let budget = &Budget::new(None);
        let (file, stamp) = regular(&self.path, budget)?;
        let version = || -> Result<_> {
            let m = file.metadata().map_err(|e| e.to_string())?;
            Ok((m.ctime(), m.ctime_nsec()))
        };
        let before = version()?;
        if stamp != self.fingerprint.1
            || digest_pinned(stamp, budget, || regular(&self.path, budget))? != self.fingerprint.0
            || version()? != before
        {
            return Err(changed.into());
        }
        Ok(move |record: &Value| {
            let metadata = file.metadata().map_err(|e| e.to_string())?;
            if Path::new(string(record, "transcript")) != self.path
                || (metadata.ctime(), metadata.ctime_nsec()) != before
                || regular(&self.path, &Budget::new(None))?.1 != stamp
            {
                return Err(changed.into());
            }
            Ok(())
        })
    }
}

impl Copy {
    /// Remove only the copy this switch itself created, never a pre-existing
    /// destination or a replacement that arrived after the copy. Windows
    /// verifies and disposes of the file through one handle. Unix retains the
    /// copy because unlinking would resolve the name again.
    #[cfg(windows)]
    pub(in crate::state) fn remove_own(self) {
        if !self.created {
            return;
        }
        let budget = &Budget::new(None);
        let Ok(file) = destination::open_for_removal(&self.directory, &self.name) else {
            return;
        };
        if regular_stamp(&file, budget) == Ok(self.identity)
            && crate::platform::verify_private_file(&file).is_ok_and(|private| private)
        {
            let _ = destination::remove(file);
        }
    }

    #[cfg(unix)]
    pub(in crate::state) fn remove_own(self) {}
}

#[cfg(test)]
fn copy_checked(record: &Value, target_home: &Path) -> Result<Copy> {
    copy_before_publish(record, target_home, |_| Ok(()))
}

#[cfg(test)]
fn copy_before_publish(
    record: &Value,
    target_home: &Path,
    before_publish: impl FnOnce(&Path) -> Result<()>,
) -> Result<Copy> {
    match check(record, target_home)? {
        Admission::Ready(prepared) => copy_prepared(&prepared, before_publish, |_| Ok(())),
        Admission::Unavailable(reason) => Err(reason.into()),
    }
}

#[cfg(test)]
fn copy_prepared(
    prepared: &Prepared,
    before_publish: impl FnOnce(&Path) -> Result<()>,
    before_verify: impl FnOnce(&Path) -> Result<()>,
) -> Result<Copy> {
    transfer(prepared, before_publish, before_verify, || Ok(()), &[]).map(|(copy, ())| copy)
}

fn transfer<G>(
    prepared: &Prepared,
    before_publish: impl FnOnce(&Path) -> Result<G>,
    before_verify: impl FnOnce(&Path) -> Result<()>,
    before_launch: impl FnOnce() -> Result<G>,
    shared: &[Directory],
) -> Result<(Copy, G)> {
    let budget = &Budget::new(prepared.wire_limit);
    let source = &prepared.source;
    let target = &prepared.target;
    let opened = regular(source, budget)?;
    if opened.1 != prepared.source_stamp {
        return Err("the conversation changed after preflight".into());
    }
    let source_digest = || digest_prefix(prepared.source_stamp, prepared.prefix, budget, || regular(source, budget));
    let shared = prepared.directory.shared(shared)?;
    let parent = shared.as_ref().unwrap_or(&prepared.directory);
    let held = parent.open()?;
    #[cfg(unix)]
    let mut publishing = false;
    let copy = (|| -> Result<(Copy, G)> {
        let directory = held.last().unwrap_or_else(|| parent.anchor());
        let name = target
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("Invalid conversation filename")?;
        let target_digest = |stamp| digest_prefix(stamp, prepared.prefix, budget, || regular_at(directory, name, budget));
        let mut retained = None;
        let (before, transferred, expected) = if let Some(original) = prepared.destination {
            let before = source_digest()?;
            if target_digest(original)? != before {
                return Err("the preflight destination changed before copying".into());
            }
            (before.clone(), before, original)
        } else {
            // Do not adopt even an identical late arrival. Publication below is
            // still atomically no-replace if an arrival races this observation.
            if destination::exists(directory, name)? {
                return Err("a conversation destination appeared after preflight".into());
            }
            let mut staging = destination::Staging::create(directory)?;
            // Establish the digest while writing. An independent source
            // pass below must agree before these private bytes can appear.
            let (before, transferred) = ancestry::stream(prepared, opened, budget, &mut staging.file)?;
            staging.file.flush().map_err(|e| e.to_string())?;
            staging.file.sync_all().map_err(|e| e.to_string())?;
            let (identity, metadata) = crate::platform::FileIdentity::with_metadata(&staging.file)
                .map_err(|e| e.to_string())?;
            let original = Stamp {
                identity,
                bytes: metadata.len(),
            };
            if Some(original.bytes) != prepared.copy_len().checked_add(prepared.checkpoint_len()) {
                return Err("the staged conversation length changed".into());
            }
            if source_digest()? != before {
                return Err("the conversation changed while it was copied".into());
            }
            parent.verify()?;
            for directory in &held {
                directory.verify()?;
            }
            let _publishing_guard = before_publish(target)?;
            if regular(source, budget)?.1 != prepared.source_stamp {
                return Err("the conversation changed before publication".into());
            }
            // Publication can have succeeded even if its final checks fail.
            // Leave the destination tree intact once publication has started.
            #[cfg(unix)]
            { publishing = true; }
            staging.publish(name)?;
            retained = Some(staging);
            (before, transferred, original)
        };
        before_verify(target)?;
        if source_digest()? != before || target_digest(expected)? != transferred {
            // Retain both the original and any replacement on uncertainty.
            return Err(
                "the conversation changed while it was copied; inspect both accounts before retrying"
                    .into(),
            );
        }
        let guard = before_launch()?;
        if regular(source, budget)?.1 != prepared.source_stamp {
            return Err("the original conversation changed before launch".into());
        }
        // The admitted handle or the actual staged writer stays alive through
        // final name/object verification; same-byte replacements never stand in.
        parent.verify()?;
        for directory in &held {
            directory.verify()?;
        }
        if regular_at(directory, name, budget)?.1 != expected {
            return Err("The original conversation destination changed at completion".into());
        }
        let mut published_parent = None;
        if let Some(staging) = &retained {
            if prepared.prefix.is_some() {
                published_parent = Some(staging.file.try_clone().map_err(|e| e.to_string())?);
            }
            staging.cleanup()?;
        }
        drop(retained);

        budget.check()?;
        Ok((Copy {
            path: target.clone(),
            created: prepared.destination.is_none(),
            identity: expected,
            created_dirs: vec![],
            _published_parent: published_parent,
            #[cfg(target_os = "linux")]
            source: Frontier {
                path: source.clone(),
                fingerprint: (before, prepared.source_stamp),
                inherited_bytes: prepared.bytes().saturating_sub(prepared.source_stamp.bytes),
            },
            #[cfg(windows)]
            directory: crate::state::repositories::directory::Directory::open(&directory.path)?,
            #[cfg(windows)]
            name: name.to_owned(),
        }, guard))
    })();
    #[cfg(unix)]
    if !publishing && copy.is_err() {
        return copy.map_err(|error| parent.rollback(&held, error));
    }
    copy.map(|(mut copy, guard)| {
        copy.created_dirs = held;
        (copy, guard)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_account_copy_keeps_pins_through_original_file_verification() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, b"original").unwrap();
        let record = json!({"agent":"claude","conversation_id":"c1","launch_dir":"/synthetic/project","transcript":source});
        let home = root.path().join("next-account");
        let prepared = match check(&record, &home).unwrap() {
            Admission::Ready(prepared) => prepared,
            other => panic!("private conversation copy must admit: {other:?}"),
        };
        assert!(!home.exists(), "preflight must not create the target home");
        let original_parent = prepared.directory.anchor().object().unwrap();
        assert_eq!(copy(&prepared).unwrap().path, prepared.target);
        assert_eq!(
            prepared.directory.anchor().object().unwrap(),
            original_parent
        );
        assert_eq!(std::fs::read(&prepared.target).unwrap(), b"original");
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
        let named = std::fs::File::open(&prepared.target).unwrap();
        assert!(crate::platform::verify_private_file(&named).unwrap());
        assert_eq!(
            std::fs::read_dir(prepared.target.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn claude_target_path_uses_the_launch_dir_slug() {
        let record = json!({"agent":"claude","conversation_id":"c1","launch_dir":"/srv/w/zerus"});
        assert_eq!(
            target_path(
                &record,
                Path::new("/acc/next"),
                Path::new("/acc/work/projects/x/c1.jsonl")
            )
            .unwrap(),
            PathBuf::from("/acc/next/projects/-srv-w-zerus/c1.jsonl")
        );
        let codex = json!({"agent":"codex","conversation_id":"c2"});
        assert_eq!(
            target_path(
                &codex,
                Path::new("/acc/next"),
                Path::new("/acc/work/sessions/2026/11/28/rollout-x-c2.jsonl")
            )
            .unwrap(),
            PathBuf::from("/acc/next/sessions/2026/11/28/rollout-x-c2.jsonl")
        );
        assert!(target_path(&json!({"agent":"kimi"}), Path::new("/a"), Path::new("/b")).is_err());
    }

    #[test]
    fn switch_reads_only_the_pinned_length_and_rejects_growth_and_late_changes() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        let initial = 2 * 64 * 1024 + 17;
        std::fs::write(&source, vec![b'x'; initial]).unwrap();
        let mut received = 0;
        let mut writer = std::fs::OpenOptions::new().append(true).open(&source).unwrap();
        let result = read_regular(&source, &Budget::new(None), |chunk| {
            assert!(chunk.len() <= 64 * 1024);
            if received == 0 {
                writer.write_all(b"later").unwrap();
            }
            received += chunk.len();
            Ok(())
        });
        assert_eq!(received, initial);
        assert!(result.unwrap_err().contains("changed"));
        let record = json!({"agent":"codex","conversation_id":"c1","transcript":source});
        let home = root.path().join("next");
        let Admission::Ready(prepared) = check(&record, &home).unwrap() else { panic!() };
        writer.write_all(b"new turn").unwrap();
        assert!(copy(&prepared).unwrap_err().contains("changed"));
        assert!(!prepared.target.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn frontier_rejects_in_place_edits_even_when_size_and_mtime_are_restored() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, b"before").unwrap();
        let record = json!({"agent":"codex","conversation_id":"c1","transcript":source});
        let copied = copy_checked(&record, &root.path().join("next")).unwrap();
        let verify = copied.source.pin().unwrap();
        verify(&record).unwrap();
        let mtime = source.metadata().unwrap().modified().unwrap();
        let mut writer = std::fs::OpenOptions::new().write(true).open(&source).unwrap();
        // Wait for a new ctime tick on filesystems with coarse timestamps.
        use std::os::unix::fs::MetadataExt;
        let change = || {
            let m = source.metadata().unwrap();
            (m.ctime(), m.ctime_nsec())
        };
        let old = change();
        let until = Instant::now() + Duration::from_secs(2);
        writer.write_all(b"edited").unwrap();
        while change() == old && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
            writer.set_modified(mtime).unwrap();
        }
        writer.set_modified(mtime).unwrap();
        assert!(verify(&record).is_err());
        assert!(copied.source.pin().is_err());
    }

    #[test]
    fn switch_pins_large_files_but_move_keeps_its_wire_and_time_limits() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        let file = std::fs::File::create(&source).unwrap();
        file.set_len((256 << 20) + 1).unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let next = root.path().join("next");
        assert!(matches!(check(&record, &next).unwrap(), Admission::Ready(_)));
        let wire = Budget::for_move(256 << 20);
        assert!(check_with(&record, &next, &wire).unwrap_err().contains("256 MiB"));
        assert!(digest(&source, &wire).unwrap_err().contains("move limit"));
        assert!(!next.exists());
        drop(file);
        std::fs::write(&source, "original").unwrap();
        let mut chunks = 0;
        let local = Budget::new(None);
        let first = local.until.get() - Duration::from_secs(2);
        local.until.set(first);
        let hard = wire.until.get();
        local.progress().unwrap();
        wire.progress().unwrap();
        assert!(local.until.get() > first);
        assert_eq!(wire.until.get(), hard);
        local.until.set(Instant::now());
        assert!(local.progress().is_err());
        assert!(read_regular(&source, &local, |_| {
            chunks += 1;
            Ok(())
        })
        .unwrap_err()
        .contains("time limit"));
        assert_eq!(chunks, 0);
        assert!(check_with(&record, &next, &local)
            .unwrap_err()
            .contains("time limit"));
        assert!(!next.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_destination_is_never_hashed_or_reused() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, "original").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let next = root.path().join("next");
        let target = target_path(&record, &next, &source).unwrap();
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&source, &target).unwrap();
        assert!(check(&record, &next).unwrap_err().contains("regular file"));
        assert!(copy_checked(&record, &next)
            .unwrap_err()
            .contains("regular file"));
        assert!(std::fs::symlink_metadata(&target)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
    }

    #[test]
    fn an_identical_destination_that_arrives_after_admission_is_not_adopted() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, "original").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let next = root.path().join("next");
        let target = target_path(&record, &next, &source).unwrap();
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let Admission::Ready(prepared) = check(&record, &next).unwrap() else {
            panic!("available source")
        };
        std::fs::create_dir_all(prepared.target.parent().unwrap()).unwrap();
        std::fs::write(&prepared.target, "original").unwrap();
        assert!(copy(&prepared)
            .unwrap_err()
            .contains("appeared after preflight"));
        assert_eq!(std::fs::read(&prepared.target).unwrap(), b"original");
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
    }

    #[test]
    fn a_destination_that_arrives_after_preflight_is_never_replaced() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("work/c1.jsonl");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        let original = b"{\"turn\":1}\n";
        std::fs::write(&source, original).unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let next = root.path().join("next");
        let target = target_path(&record, &next, &source).unwrap();
        assert!(!target.exists());
        let concurrent = b"{\"turn\":\"another native writer\"}\n";
        let result = copy_before_publish(&record, &next, |path| {
            assert_eq!(path, target);
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .unwrap();
            file.write_all(concurrent).unwrap();
            file.sync_all().unwrap();
            Ok(())
        });
        let refusal = result.expect_err("a late destination must refuse publication");
        assert_eq!(std::fs::read(&target).unwrap(), concurrent);
        assert_eq!(std::fs::read(&source).unwrap(), original);
        assert!(
            std::fs::read_dir(target.parent().unwrap())
                .unwrap()
                .all(|entry| !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".tmp")),
            "a proven late-target refusal must retire only its own staging: {refusal}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_late_refusal_removes_created_provider_history_directories_deepest_first() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, "original").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let home = root.path().join("next-account");
        let Admission::Ready(prepared) = check(&record, &home).unwrap() else {
            panic!("available source")
        };
        assert!(!home.exists(), "preflight must not create the target home");
        let result = copy_prepared(&prepared, |_| Err("late staging refusal".into()), |_| Ok(()));
        assert!(result.is_err(), "a late staging refusal must refuse");
        // Deepest-first: only that order can empty the ancestors, so the whole
        // created provider-history tree disappears. A shallow-first walk would
        // stop on the non-empty root and leave every directory behind.
        assert!(
            !home.exists(),
            "the late refusal must remove the created provider-history directories"
        );
        assert!(root.path().is_dir(), "the pre-existing anchor must stay");
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn a_late_refusal_keeps_pre_existing_parents_and_removes_only_the_new_leaf() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, "original").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let home = root.path().join("next-account");
        // The account folder and its `projects` parent already exist, so the
        // held list contains only the newly created provider-history leaf.
        std::fs::create_dir_all(home.join("projects")).unwrap();
        let Admission::Ready(prepared) = check(&record, &home).unwrap() else {
            panic!("available source")
        };
        let result = copy_prepared(&prepared, |_| Err("late staging refusal".into()), |_| Ok(()));
        assert!(result.is_err(), "a late staging refusal must refuse");
        assert!(
            !home.join("projects/-w").exists(),
            "the created provider-history leaf must be removed"
        );
        assert!(
            home.join("projects").is_dir(),
            "a pre-existing parent must never be removed"
        );
        assert!(home.is_dir(), "a pre-existing parent must never be removed");
        assert_eq!(
            std::fs::read_dir(home.join("projects")).unwrap().count(),
            0,
            "nothing pre-existing may be removed"
        );
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn a_refusal_keeps_a_non_empty_created_directory() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, "original").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let home = root.path().join("next-account");
        let Admission::Ready(prepared) = check(&record, &home).unwrap() else {
            panic!("available source")
        };
        let result = copy_prepared(
            &prepared,
            |path| {
                // A concurrent writer leaves a file in the freshly created
                // provider-history directory before the late refusal.
                std::fs::write(path.parent().unwrap().join("foreign"), "kept").unwrap();
                Err("late staging refusal".into())
            },
            |_| Ok(()),
        );
        assert!(result.is_err(), "a late staging refusal must refuse");
        assert!(
            home.join("projects/-w").is_dir(),
            "a non-empty created directory must be kept, never recursed into"
        );
        assert_eq!(
            std::fs::read(home.join("projects/-w/foreign")).unwrap(),
            b"kept",
            "no recursion may remove the concurrent writer's file"
        );
        assert!(home.is_dir(), "the refusal stops the cleanup walk");
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn a_refusal_reports_a_retained_provider_directory_when_restore_fails() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, "original").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let home = root.path().join("next-account");
        let Admission::Ready(prepared) = check(&record, &home).unwrap() else {
            panic!("available source")
        };
        crate::state::repositories::directory::fail_remove_restore(true);
        let result = copy_prepared(
            &prepared,
            |path| {
                // A concurrent write after the empty check still blocks rmdir.
                let foreign = path.parent().unwrap().join("foreign");
                crate::state::repositories::directory::set_remove_own_fault(Some(Box::new(move || {
                    std::fs::write(&foreign, "kept").unwrap();
                })));
                Err("late staging refusal".into())
            },
            |_| Ok(()),
        );
        crate::state::repositories::directory::set_remove_own_fault(None);
        crate::state::repositories::directory::fail_remove_restore(false);
        let error = result.expect_err("a late staging refusal must refuse");
        // Cleanup halted: the non-empty directory is kept under the private
        // name, and the shallower created parents are not removed.
        let retained = std::fs::read_dir(home.join("projects"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .find(|name| name.to_string_lossy().starts_with(".zerus-retire-"))
            .expect("a retained private directory must exist");
        let retained_path = std::fs::canonicalize(home.join("projects").join(&retained)).unwrap();
        // The error must carry the exact retained path (parent + basename),
        // not just the random leaf.
        assert!(
            error.contains(retained_path.to_string_lossy().as_ref()),
            "the error must carry the full retained path {retained_path:?}, not just the leaf: {error}"
        );
        assert_eq!(
            std::fs::read(home.join("projects").join(retained).join("foreign")).unwrap(),
            b"kept"
        );
        assert!(home.join("projects").is_dir());
        assert!(home.is_dir());
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn a_refusal_after_publication_never_detaches_a_destination() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, "original").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let home = root.path().join("next-account");
        let Admission::Ready(prepared) = check(&record, &home).unwrap() else {
            panic!("available source")
        };
        let result = copy_prepared(&prepared, |_| Ok(()), |path| {
            std::fs::rename(path, root.path().join("retained")).unwrap();
            Err("publication result uncertain".into())
        });
        assert!(result.is_err());
        assert!(prepared.target.parent().unwrap().is_dir());
        assert_eq!(std::fs::read(root.path().join("retained")).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn a_redirected_destination_directory_never_receives_the_copy() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, "original").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let next = root.path().join("next");
        let target = target_path(&record, &next, &source).unwrap();
        let parent = target.parent().unwrap();
        std::fs::create_dir_all(parent).unwrap();
        let Admission::Ready(prepared) = check(&record, &next).unwrap() else {
            panic!("available")
        };
        let moved = root.path().join("original-directory");
        std::fs::rename(parent, &moved).unwrap();
        std::fs::create_dir(parent).unwrap();
        assert!(copy(&prepared).is_err(), "redirected directory must refuse");
        assert!(!target.exists(), "replacement directory received a copy");
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_redirect_at_publication_never_mutates_the_replacement() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("c1.jsonl");
        std::fs::write(&source, "original").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let next = root.path().join("next");
        let target = target_path(&record, &next, &source).unwrap();
        let parent = target.parent().unwrap();
        let moved = root.path().join("retained-directory");
        let mut foreign = None;
        let result = copy_before_publish(&record, &next, |_| {
            // This hook runs after the last directory pre-check. Recreate a
            // same-name staging entry to catch path-based publication, too.
            let staged = std::fs::read_dir(parent)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .file_name();
            std::fs::rename(parent, &moved).unwrap();
            std::fs::create_dir(parent).unwrap();
            let replacement = parent.join(staged);
            std::fs::write(&replacement, "foreign staged bytes").unwrap();
            foreign = Some(replacement);
            Ok(())
        });
        assert!(result.is_err());
        assert!(!target.exists(), "replacement directory received a copy");
        assert_eq!(
            std::fs::read(foreign.unwrap()).unwrap(),
            b"foreign staged bytes"
        );
        assert_eq!(std::fs::read_dir(parent).unwrap().count(), 1);
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
    }

    #[test]
    fn a_same_byte_replacement_never_substitutes_for_the_admitted_or_published_file() {
        for existing in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let source = root.path().join("c1.jsonl");
            std::fs::write(&source, "original").unwrap();
            let record = json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
            let next = root.path().join("next");
            let target = target_path(&record, &next, &source).unwrap();
            if existing {
                std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                std::fs::write(&target, "original").unwrap();
            }
            let Admission::Ready(prepared) = check(&record, &next).unwrap() else {
                panic!("available")
            };
            let retained = target.parent().unwrap().join("original-target");
            #[cfg(windows)]
            let mut moved = None;
            #[cfg(windows)]
            let mut published = None;
            let result = copy_prepared(
                &prepared,
                |_| Ok(()),
                |path| {
                    #[cfg(unix)]
                    {
                        std::fs::rename(path, &retained).unwrap();
                        std::fs::write(path, "original").unwrap();
                    }
                    #[cfg(windows)]
                    if existing {
                        // The admitted reader allows DELETE sharing. Establish
                        // the real same-parent substitution through the owned
                        // existing-source fault guard, keeping every pin alive.
                        let directory = prepared.directory.anchor();
                        moved = Some(
                            directory
                                .move_private_for_fault(
                                    prepared._destination_file.as_ref().unwrap(),
                                    path.file_name().unwrap().to_str().unwrap(),
                                    "original-target",
                                )
                                .unwrap(),
                        );
                        std::fs::write(path, "original").unwrap();
                    } else {
                        // The actual CREATE_NEW writer denies DELETE sharing
                        // until final verification. A legitimate replacement
                        // refuses before it can substitute any same-byte file.
                        let reader = std::fs::File::open(path).unwrap();
                        let identity = crate::platform::FileIdentity::of(&reader).unwrap();
                        let error = std::fs::rename(path, &retained).unwrap_err();
                        assert_eq!(error.raw_os_error(), Some(32));
                        published = Some((reader, identity));
                    }
                    Ok(())
                },
            );
            #[cfg(unix)]
            assert!(
                result.is_err(),
                "same-byte replacement must refuse, existing={existing}"
            );
            #[cfg(windows)]
            if existing {
                assert!(result.is_err(), "an admitted replacement must refuse");
                moved.as_ref().unwrap().verify_replacement().unwrap();
            } else {
                assert!(
                    result.is_ok(),
                    "the native sharing guard kept the original: {result:?}"
                );
                let (reader, identity) = published.as_ref().unwrap();
                assert_eq!(
                    crate::platform::FileIdentity::of(reader).unwrap(),
                    *identity
                );
                assert_eq!(
                    crate::platform::FileIdentity::of(&std::fs::File::open(&target).unwrap())
                        .unwrap(),
                    *identity
                );
                assert!(
                    !retained.exists(),
                    "the refused replacement moved no original"
                );
            }
            assert_eq!(std::fs::read(&target).unwrap(), b"original");
            if existing || cfg!(unix) {
                assert_eq!(std::fs::read(&retained).unwrap(), b"original");
            }
            assert_eq!(std::fs::read(&source).unwrap(), b"original");
        }
    }

    #[test]
    fn different_existing_copy_refuses_and_identical_one_is_reused() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("work/projects/p/c1.jsonl");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "{\"turn\":1}\n").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let next = root.path().join("next");
        let copied = copy_checked(&record, &next).unwrap();
        assert_eq!(copied.path, next.join("projects/-w/c1.jsonl"));
        assert!(copied.created);
        assert_eq!(std::fs::read(&copied.path).unwrap(), b"{\"turn\":1}\n");
        assert_eq!(copy_checked(&record, &next).unwrap().path, copied.path);
        std::fs::write(&copied.path, "{\"turn\":2}\n").unwrap();
        assert_eq!(
            check(&record, &next).unwrap_err(),
            "the target account already has a different copy of this conversation"
        );
        assert_eq!(
            copy_checked(&record, &next).unwrap_err(),
            "the target account already has a different copy of this conversation"
        );
        assert_eq!(std::fs::read(&source).unwrap(), b"{\"turn\":1}\n");
        // A copy into the account that already holds it is not a transfer.
        let home = root.path().join("same");
        let own = home.join("projects/-w/c1.jsonl");
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, "x\n").unwrap();
        let mut same = record.clone();
        same["transcript"] = json!(own);
        assert_eq!(
            copy_checked(&same, &home).unwrap_err(),
            "the conversation already belongs to this account"
        );
    }

    #[test]
    fn remove_own_removes_only_this_switchs_fresh_copy() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("work/c1.jsonl");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "{\"turn\":1}\n").unwrap();
        let record =
            json!({"agent":"claude","conversation_id":"c1","launch_dir":"/w","transcript":source});
        let next = root.path().join("next");
        // A second switch reuses the first copy. Its cleanup has no authority.
        let created = copy_checked(&record, &next).unwrap();
        assert!(created.created);
        let created_path = created.path.clone();
        let preexisting = copy_checked(&record, &next).unwrap();
        assert!(!preexisting.created);
        preexisting.remove_own();
        assert!(created_path.exists());

        // Windows deletes its own unchanged copy. Unix retains it.
        created.remove_own();
        #[cfg(windows)]
        assert!(!created_path.exists());
        #[cfg(unix)]
        assert!(created_path.exists());
        // A genuinely new replacement at the same path (a different object)
        // is never removed, even though the pathname matches. Use a fresh
        // destination so the copy is actually created, not reused.
        let elsewhere = root.path().join("elsewhere");
        let fresh = copy_checked(&record, &elsewhere).unwrap();
        assert!(fresh.created);
        let fresh_path = fresh.path.clone();
        let original_path = fresh_path.with_extension("original");
        #[cfg(windows)]
        {
            // The parent pin denies path-based rename sharing. Move the exact
            // private leaf by handle and publish the replacement under that pin.
            let reader = fresh.directory.read_private(&fresh.name).unwrap();
            assert_eq!(
                regular_stamp(&reader, &Budget::new(None)).unwrap(),
                fresh.identity
            );
            let moved = fresh
                .directory
                .move_private_for_fault(
                    &reader,
                    &fresh.name,
                    original_path.file_name().unwrap().to_str().unwrap(),
                )
                .unwrap();
            fresh.directory.write_new(&fresh.name, b"replacement").unwrap();
            moved.verify_replacement().unwrap();
        }
        #[cfg(unix)]
        {
            std::fs::rename(&fresh_path, &original_path).unwrap();
            std::fs::write(&fresh_path, "replacement").unwrap();
        }
        fresh.remove_own();
        assert_eq!(std::fs::read(&fresh_path).unwrap(), b"replacement");
        assert_eq!(std::fs::read(&original_path).unwrap(), b"{\"turn\":1}\n");
    }
}
