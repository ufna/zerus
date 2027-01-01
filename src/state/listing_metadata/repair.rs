use super::*;
use super::accounting::{CensusReason, CloneReason, FeedRestart, Started};
mod decode;
#[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
pub(super) mod replay;
use anyhow::Context;
use std::{collections::BTreeMap, fs, io::Read, sync::Arc};

const STEP_BYTES: usize = 16 << 20;
const STEP_ENTRIES: usize = 256;
#[cfg(target_os = "linux")]
const IDLE_POLL_MS: i32 = 140;
const STEP_ROWS: usize = 128;
const MEMBERSHIP_ENTRIES: usize = 64 << 10;
// Only the background reader can spend the larger budget. At 32 bytes
// per exact stem this admits 256k entries in 8 MiB of key data.
const WORKER_MEMBERSHIP_ENTRIES: usize = (8 << 20) / size_of::<Stem>();
const READ_MEMBERSHIP_BUDGET: Duration = Duration::from_millis(250);
const WORKER_MEMBERSHIP_BUDGET: Duration = Duration::from_secs(5);
pub(super) const CONTROL_DIRS: [&str; 3] = ["renames", "name_routes", "labels"];
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
type PointCommitHook = Box<dyn FnOnce() -> anyhow::Result<()> + Send>;

// Exact file observations from this publisher's active proof interval.
// The frontier limits the interval to 32 revisions and 512 KiB, even
// when one prompt burst arrives in multiple native drains.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct PointProof {
    cut: coverage::Cut,
    rows: BTreeMap<String, (i64, String, String)>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum PointPass {
    Initial,
    Redrain,
    AfterLaunchWait,
    AfterReceiptWait,
    #[cfg(target_os = "macos")]
    Restage,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct Prepared {
    batch: changes::Batch,
    pass: PointPass,
    inputs: PointInputs,
    #[cfg(target_os = "macos")]
    synced: Option<coverage::SyncedCertificate>,
    #[cfg(target_os = "macos")]
    checked_burst: bool,
    first_root_check: Option<String>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Prepared {
    fn new(batch: changes::Batch, pass: PointPass) -> Self {
        Self {
            batch, pass, inputs: PointInputs::default(),
            #[cfg(target_os = "macos")]
            synced: None,
            #[cfg(target_os = "macos")]
            checked_burst: false,
            first_root_check: None,
        }
    }
}

// Carry bounded, locally decoded projections across a busy writer open,
// never a route decision or publication proof. A later pass starts empty.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Default)]
struct PointInputs {
    bytes: usize,
    rows: BTreeMap<String, (String, decode::Prepared)>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl PointInputs {
    fn read(root: &Path, batch: &changes::Batch) -> Self {
        Self::read_bounded(root, batch, STEP_BYTES)
    }

    fn read_bounded(root: &Path, batch: &changes::Batch, limit: usize) -> Self {
        let mut inputs = Self::default();
        if batch.restart || !batch.caught_up || batch.keys.len() > point::PROOF_ROWS as usize {
            return inputs;
        }
        let until = Instant::now() + Duration::from_millis(50);
        let mut raw = Vec::new();
        let mut remaining = point::PROOF_BYTES as usize;
        for key in &batch.keys {
            if Instant::now() >= until {
                break;
            }
            let Ok((folder, leaf)) = Key::parts(&key.0) else { break };
            let Ok(parent) = store::binding_parent(root, folder) else { break };
            let Ok(Some(file)) = parent.open_existing_optional(leaf) else { break };
            let Ok((stamp, length)) = store::version_and_length(&file) else { break };
            if length > storage::ID_RECORD_BYTES || length > (limit - inputs.bytes) as u64 {
                break;
            }
            inputs.bytes += length as usize;
            let input = decode::Input {
                path: parent.path.join(leaf), parent: Arc::new(parent), file, length, stamp,
            };
            let Ok(stamp) = input.read(&mut raw) else { break };
            let Ok(row) = decode::prepare(key, &raw) else { break };
            let Ok(seed) = &row.seed else { break };
            let Some(name) = row.name.as_str() else { break };
            let Some(left) = remaining.checked_sub(key.0.len() + stamp.len() + seed.len() + name.len()) else {
                break;
            };
            remaining = left;
            inputs.rows.insert(key.0.clone(), (stamp, row));
        }
        inputs
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn prepared_inputs_still_require_the_current_route_leaf_and_read_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let root = crate::platform::canonical(tmp.path()).unwrap();
    Directory::open(&root).unwrap().ensure_child("listing-metadata").unwrap()
        .replace_file("enabled", b"1\n").unwrap();
    let name = "codex/example/prepared";
    let key = Key(format!("{}.json", storage::label_key(name)));
    let path = root.join(&key.0);
    let mut record = json!({"version":1,"name":name,"agent":"codex","phase":"interrupted","prompt":"original"});
    storage::atomic(&path, &record.to_string()).unwrap();
    let mut batch = changes::Batch {
        entries: 1, keys: vec![key.clone()], caught_up: true, ..Default::default()
    };
    let mut inputs = PointInputs::read(&root, &batch);
    assert_eq!(inputs.bytes, fs::metadata(&path).unwrap().len() as usize);
    let fresh = inputs.rows.remove(&key.0).unwrap();
    let mut stale = PointInputs::read(&root, &batch);
    let mut routed = PointInputs::read(&root, &batch);
    batch.restart = true;
    assert_eq!(PointInputs::read(&root, &batch).bytes, 0);
    batch.restart = false;
    batch.caught_up = false;
    assert_eq!(PointInputs::read(&root, &batch).bytes, 0);
    batch.caught_up = true;
    batch.keys.resize(point::PROOF_ROWS as usize + 1, key.clone());
    assert_eq!(PointInputs::read(&root, &batch).bytes, 0);

    let store = Store::open_index(&root, store::Index::Certified).unwrap();
    let mut stats = Stats { bytes: STEP_BYTES, ..Stats::default() };
    let read = |stats: &mut Stats, input| observe_binding(&store, &key, stats, None, false, input);
    let Observation::Known { seed: Some(seed), .. } = read(&mut stats, Some(fresh)).unwrap() else { panic!() };
    assert_eq!(seed, Seed::encode(&key, &record).unwrap());
    let routes = root.join("name_routes");
    fs::create_dir_all(&routes).unwrap();
    let route = routes.join(&key.0);
    fs::write(&route, json!({"version":1,"name":name}).to_string()).unwrap();
    assert!(read(&mut Stats::default(), routed.rows.remove(&key.0)).is_err());
    fs::remove_file(route).unwrap();
    record["prompt"] = json!("newer");
    storage::atomic(&path, &record.to_string()).unwrap();
    assert!(matches!(read(&mut stats, stale.rows.remove(&key.0)).unwrap(), Observation::Later));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
enum PointResult {
    Published,
    Unchanged,
    AwaitLaunch,
    AwaitReceipt(PathBuf),
    Rejected(CloneReason),
    #[cfg(target_os = "macos")]
    Interrupted(CloneReason),
}

// An unrelated cache write can change the root timestamp
// immediately before a hook tries to reserve its binding. Checking all
// the files while holding its gate can exhaust the hook's entire retry
// budget. Carry just the result of one pinned check through admission.
#[cfg(any(target_os = "linux", target_os = "macos"))]
enum MembershipCheck {
    Unverified,
    Verified {
        cut: coverage::Cut,
        recorded: String,
        observed: String,
        #[cfg(target_os = "macos")]
        idle: Option<IdlePublication>,
    },
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl MembershipCheck {
    fn read(root: &Path, cut: &coverage::Cut, recorded: &str, observed: &str) -> anyhow::Result<Self> {
        // A scheduling hint only. A writer racing the pinned check must
        // also interrupt any later wait for the membership marker.
        #[cfg(target_os = "macos")]
        let idle = IdlePublication::observe(root, Instant::now());
        let reader = Store::read_watch_index(root, Some(cut.database))?;
        if reader.active_cut()?.as_ref() != Some(cut) || !reader.covers(cut)
            || !recorded_membership_matches(&reader, recorded, observed, Membership::Worker)?
        {
            return Ok(Self::Unverified);
        }
        Ok(Self::Verified {
            cut: cut.clone(), recorded: recorded.to_owned(), observed: observed.to_owned(),
            #[cfg(target_os = "macos")]
            idle,
        })
    }

    fn matches(&self, active: Option<&coverage::Cut>, before: &str, now: &str) -> bool {
        matches!(self, Self::Verified { cut, recorded, observed, .. }
            if active == Some(cut) && recorded == before && observed == now)
    }
}

pub(in crate::state) struct Background {
    root: PathBuf,
    storage: store::Index,
    index: Option<(String, (u64, u64))>,
    iterator: Option<(i64, i64, fs::ReadDir)>,
    changes: Option<changes::Changes>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    prepared: Option<Prepared>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    membership: Option<MembershipCheck>,
    covered_cut: Option<coverage::Cut>,
    next_census: CensusReason,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    point_proof: Option<PointProof>,
    deferred_rename: Option<DeferredRename>,
    decoders: decode::Pool,
    #[cfg(unix)]
    census_pager: Option<store::CensusPager>,
    // Keep SQLite from checkpointing and recreating the WAL on every
    // short census slice. This connection holds neither a snapshot nor
    // the publisher gate. All work still uses a freshly verified Store.
    census_reader: Option<Store>,
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pub(super) before_point_commit: Option<PointCommitHook>,
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pub(super) next_point_budget: Option<Duration>,
    #[cfg(all(test, target_os = "linux"))]
    pub(super) after_idle_drain: Option<PointCommitHook>,
    #[cfg(all(test, target_os = "linux"))]
    pub(super) during_idle_settle: Option<PointCommitHook>,
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pub(super) before_membership: Option<PointCommitHook>,
}
#[derive(Default, Debug)]
pub(in crate::state) struct Stats {
    pub entries: usize,
    pub bytes: usize,
    pub rows: usize,
    pub cloned_rows: usize,
    pub(super) started: Option<Started>,
    pub(super) feed_restart: Option<FeedRestart>,
    #[cfg(target_os = "macos")]
    pub(super) recheck: Option<accounting::Recheck>,
    pub(super) published_cut: Option<coverage::Cut>,
    pub seed_bytes: usize,
    pub wal_busy: bool,
    #[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
    pub(super) publisher_busy: bool,
    pub continuing: bool,
    pub done: bool,
    pub complete: bool,
}
struct Scan {
    // Sampled in the same immediate transaction as project(). No other
    // writer can reserve an intent until this slice has released the gate.
    has_intents: bool,
    generation: i64,
    phase: i64,
    folder: i64,
    after: String,
    dirs: String,
    writes: i64,
    gap: String,
    problems: i64,
    base: i64,
}
fn scan(db: &Connection) -> anyhow::Result<Option<Scan>> {
    Ok(db.query_row("SELECT generation,phase,folder,after_key,dirs,writes,gap,problems,base,
        EXISTS(SELECT 1 FROM intents) FROM scan WHERE id=1",[],|r|Ok(Scan{
        generation:r.get(0)?,phase:r.get(1)?,folder:r.get(2)?,after:r.get(3)?,dirs:r.get(4)?,writes:r.get(5)?,gap:r.get(6)?,problems:r.get(7)?,base:r.get(8)?,
        has_intents: r.get(9)?,
    })).optional()?)
}
// Directory identities and metadata surround each bounded census.
pub(super) fn directories(store: &Store) -> anyhow::Result<String> {
    let stamps = directory_stamps(&store.root, store.index == store::Index::Certified)?;
    store.verify()?;
    Ok(stamps)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Membership {
    Read,
    NewCut,
    IgnoreRename,
    Worker,
}

// Each directory holds either canonical lower-case hex names or canonical
// hyphenated UUIDs. Decoding the complete stem preserves both identity and
// SQLite binary order within that directory. Never compare across directories.
type Stem = [u8; 32];

fn membership_stem(source: &str) -> anyhow::Result<(&str, Stem)> {
    let (_, leaf) = Key::parts(source)?;
    let stem = leaf.strip_suffix(".json").context("Invalid display source")?;
    let mut bytes = [0; 32];
    if stem.len() == 64 {
        hex::decode_to_slice(stem, &mut bytes)?;
    } else {
        bytes[..16].copy_from_slice(uuid::Uuid::parse_str(stem)?.as_bytes());
    }
    Ok((leaf, bytes))
}

/// A certified generation has a recorded roster in `sources`, including rows
/// hidden from `snapshots`. A timestamp change can come from publishing to an
/// existing name. In that case confirm the roster of the affected namespaces.
pub(super) fn directories_match(store: &Store, recorded: &str) -> anyhow::Result<bool> {
    let current = directories(store)?;
    recorded_membership_matches(store, recorded, &current, Membership::Read)
}

/// A new body proves the same roster before opening rows. Visible sources
/// get their version or canonical identity proof when the pinned rows are read.
pub(super) fn directories_match_for_new_cut(store: &Store, recorded: &str) -> anyhow::Result<bool> {
    let current = directories(store)?;
    recorded_membership_matches(store, recorded, &current, Membership::NewCut)
}

fn recorded_membership_matches(
    store: &Store,
    recorded: &str,
    current: &str,
    mode: Membership,
) -> anyhow::Result<bool> {
    let ignore_rename = mode == Membership::IgnoreRename;
    if current == recorded || (!ignore_rename && store.index != store::Index::Certified) {
        return Ok(current == recorded);
    }
    let before: Vec<Value> = serde_json::from_str(recorded)?;
    let after: Vec<Value> = serde_json::from_str(current)?;
    let folders = storage::BINDING_DIRS.len();
    let count = folders + CONTROL_DIRS.len();
    let controls = folders + usize::from(ignore_rename);
    if before.len() != count || after.len() != count || before[controls..] != after[controls..] {
        return Ok(false);
    }
    if before[..folders] == after[..folders] {
        return Ok(true);
    }
    if store.index != store::Index::Certified {
        return Ok(false);
    }
    let (limit, budget) = if mode == Membership::Worker {
        let limit = if cfg!(any(target_os = "linux", target_os = "macos")) {
            WORKER_MEMBERSHIP_ENTRIES
        } else {
            MEMBERSHIP_ENTRIES
        };
        (limit, WORKER_MEMBERSHIP_BUDGET)
    } else {
        (MEMBERSHIP_ENTRIES, READ_MEMBERSHIP_BUDGET)
    };
    let until = Instant::now() + budget;
    let until = storage::listing_scope::deadline().map_or(until, |deadline| until.min(deadline));
    // The worker has released the gate. Stop obsolete work in bounded
    // chunks so a queued replacement need not wait for every saved file.
    // This can only reject an observation. Keep the final check below.
    let interrupted = |count: usize| -> anyhow::Result<bool> {
        Ok(count >= limit || Instant::now() >= until
            || (mode == Membership::Worker && count != 0 && count.is_multiple_of(4096) && directories(store)? != current))
    };
    let mut affected = BTreeMap::new();
    let mut entries = 0;
    for (folder, (old, new)) in storage::BINDING_DIRS.into_iter().zip(before.iter().zip(&after)) {
        if old == new {
            continue;
        }
        let Some((old, new)) = old.as_array().zip(new.as_array()) else {
            return Ok(false);
        };
        if old.len() != 6 || new.len() != 6 || old[..2] != new[..2] {
            return Ok(false);
        }
        // Pin each changed namespace for this census only. Walking from the
        // filesystem root twice per row can exhaust the resident worker's
        // budget even when all 20,000 bindings are unchanged.
        let parent = checked(Directory::open_listing(&store.root.path.join(folder)))?;
        let (device, inode) = checked(parent.object())?;
        if new[0].as_u64() != Some(device) || new[1].as_u64() != Some(inode) {
            return Ok(false);
        }
        let directory = match fs::read_dir(&parent.path) {
            Ok(directory) => directory,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let mut names = Vec::new();
        for entry in directory {
            if interrupted(entries)? {
                return Ok(false);
            }
            entries += 1;
            let entry = entry?;
            if let Some(key) = Key::at(&store.root.path, &entry.path()) {
                if !entry.file_type()?.is_file() {
                    return Ok(false);
                }
                names.push(membership_stem(&key.0)?.1);
            }
        }
        // The sources primary key is unique. Consume one exact name per
        // live source, including hidden rows. A duplicate also fails closed.
        names.sort_unstable_by(|a, b| b.cmp(a));
        affected.insert(folder, (parent, names));
    }
    let mut statement = store.db.prepare_cached(
        "SELECT substr(s.source,1,257),s.tombstone,substr(s.stamp,1,1025),
                CASE WHEN ?2 THEN EXISTS(SELECT 1 FROM snapshots AS p WHERE p.source=s.source AND
                    p.generation=(SELECT generation FROM meta WHERE id=1)) ELSE 0 END
         FROM sources AS s ORDER BY s.source LIMIT ?1",
    )?;
    let mut rows = statement.query(params![(limit + 1) as i64, mode == Membership::NewCut])?;
    let mut recorded_entries = 0;
    while let Some(row) = rows.next()? {
        if interrupted(recorded_entries)? {
            return Ok(false);
        }
        recorded_entries += 1;
        let source: String = row.get(0)?;
        if row.get::<_, bool>(1)? {
            continue;
        }
        let Some((parent, names)) = Path::new(&source).parent().and_then(Path::to_str)
            .and_then(|folder| affected.get_mut(folder)) else {
            continue;
        };
        let (name, stem) = membership_stem(&source)?;
        if names.pop() != Some(stem) {
            return Ok(false);
        }
        // A continuation and a worker refresh cannot defer any version.
        // A hidden row does not get a later check in any read.
        if row.get::<_, bool>(3)? {
            continue;
        }
        let stamp: Option<String> = row.get(2)?;
        let Some(file) = checked(parent.open_existing_optional(name))? else {
            return Ok(false);
        };
        if !stamp.as_deref().is_some_and(store::valid_version) || Some(store::version(&file)?) != stamp {
            return Ok(false);
        }
    }
    for (parent, names) in affected.values() {
        if !names.is_empty() {
            return Ok(false);
        }
        checked(parent.verify_listing())?;
    }
    Ok(directories(store)? == current && Instant::now() < until)
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[test]
fn worker_membership_keeps_full_stems_and_versions_across_the_reader_limit() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let store = Store::open_index(tmp.path(), store::Index::Certified)?;
    let root = &store.root.path;
    for folder in storage::BINDING_DIRS {
        fs::create_dir_all(root.join(folder))?;
    }
    let before = directories(&store)?;
    // Equal stems in separate folders, and names differing only in the last byte.
    for folder in storage::BINDING_DIRS {
        for n in [2_u128, 1, u128::MAX] {
            let stem = if folder.ends_with("sessions") {
                uuid::Uuid::from_u128(n).to_string()
            } else {
                format!("{n:064x}")
            };
            let path = root.join(folder).join(format!("{stem}.json"));
            fs::write(&path, "original")?;
            let source = Key::at(root, &path).unwrap().0;
            let stamp = store::version(&fs::File::open(&path)?)?;
            store.db.execute("INSERT INTO sources(source,stamp,revision,tombstone) VALUES(?1,?2,1,0)",
                params![source, stamp])?;
        }
    }
    let matches = |mode| recorded_membership_matches(&store, &before, &directories(&store)?, mode);
    assert!(matches(Membership::Read)?);
    // Exercise both the SQL LIMIT and the row loop without creating 65k files.
    store.db.execute("WITH RECURSIVE seq(i) AS (VALUES(100) UNION ALL
        SELECT i+1 FROM seq WHERE i<99+?1)
        INSERT INTO sources(source,revision,tombstone) SELECT printf('%064x.json',i),1,1 FROM seq",
        [MEMBERSHIP_ENTRIES as i64])?;
    assert!(!matches(Membership::Read)?);
    assert!(matches(Membership::Worker)?);
    let extra = root.join(format!("{:064x}.json", 100));
    fs::write(&extra, "new binding over a tombstone")?;
    assert!(!matches(Membership::Worker)?);
    fs::remove_file(extra)?;
    let last = root.join(format!("sessions/{}.json", uuid::Uuid::from_u128(u128::MAX)));
    fs::write(&last, "changed version")?;
    assert!(!matches(Membership::Worker)?);
    fs::remove_file(last)?;
    assert!(!matches(Membership::Worker)?);
    Ok(())
}

pub(super) fn directories_at(root: &Directory) -> anyhow::Result<String> {
    directory_stamps(root, false)
}

pub(super) fn rename_pending(root: &Path) -> anyhow::Result<bool> {
    match fs::read_dir(root.join("renames")) {
        Ok(mut entries) => Ok(entries.next().transpose()?.is_some()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[derive(PartialEq)]
pub(super) struct PendingRename {
    path: PathBuf,
    stamp: String,
    pub epoch: String,
    #[cfg(target_os = "linux")]
    object: (u64, u64),
}

fn sole_rename_entry(root: &Path) -> anyhow::Result<Option<fs::DirEntry>> {
    let mut entries = match fs::read_dir(root.join("renames")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let Some(first) = entries.next().transpose()? else {
        return Ok(None);
    };
    if entries.next().transpose()?.is_some() {
        return Ok(None);
    }
    Ok(Some(first))
}

fn pending_rename(root: &Path) -> anyhow::Result<Option<PendingRename>> {
    let Some(first) = sole_rename_entry(root)? else {
        return Ok(None);
    };
    let name = first.file_name();
    let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
        return Ok(None);
    };
    if uuid::Uuid::parse_str(stem).ok().map(|id| id.to_string()) != Some(stem.into()) {
        return Ok(None);
    }
    let path = first.path();
    let file = crate::platform::no_follow(fs::OpenOptions::new().read(true)).open(&path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Ok(None);
    }
    let stamp = store::version(&file)?;
    let mut bytes = Vec::new();
    file.take(64 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 64 * 1024 {
        return Ok(None);
    }
    let Ok(transaction) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(None);
    };
    if transaction["version"] != 1
        || string(&transaction, "old").is_empty()
        || string(&transaction, "new").is_empty()
    {
        return Ok(None);
    }
    let Some(epoch) = transaction["listing_epoch"]
        .as_str()
        .filter(|epoch| !epoch.is_empty())
    else {
        return Ok(None);
    };
    Ok(Some(PendingRename {
        path,
        stamp,
        epoch: epoch.into(),
        #[cfg(target_os = "linux")]
        object: rename_object(&metadata),
    }))
}

pub(super) fn rename_writer_active(root: &Path) -> anyhow::Result<Option<PendingRename>> {
    let Some(original) = pending_rename(root)? else {
        return Ok(None);
    };
    let guard = checked(storage::lock_until(&root.join(".lock"), Instant::now()))?;
    if guard.is_some() {
        return Ok(None);
    }
    Ok(pending_rename(root)?.and_then(|current| {
        (current.path == original.path && current.stamp == original.stamp).then_some(original)
    }))
}

// IN_CREATE can precede both the journal bytes and the atomic persist. Only
// the resident worker may defer invalidation for that object. Readers still
// require a stable, published journal and a matching pinned cut.
enum DeferredRename {
    #[cfg(target_os = "linux")]
    Staging((u64, u64)),
    Published(PendingRename),
}

#[cfg(target_os = "linux")]
fn rename_object(metadata: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (metadata.dev(), metadata.ino())
}

#[cfg(target_os = "linux")]
fn staging_rename(root: &Path) -> anyhow::Result<Option<(u64, u64)>> {
    let Some(entry) = sole_rename_entry(root)? else {
        return Ok(None);
    };
    if !entry.file_name().as_encoded_bytes().starts_with(storage::ATOMIC_PREFIX.as_bytes()) {
        return Ok(None);
    }
    let metadata = match entry.metadata() {
        Ok(metadata) => metadata,
        // Persist may already have moved the file. Check the journal next.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !metadata.is_file()
        || checked(storage::lock_until(&root.join(".lock"), Instant::now()))?.is_some()
    {
        return Ok(None);
    }
    Ok(Some(rename_object(&metadata)))
}

fn defer_rename(
    root: &Path,
    previous: Option<&DeferredRename>,
) -> anyhow::Result<Option<DeferredRename>> {
    #[cfg(target_os = "linux")]
    if !matches!(previous, Some(DeferredRename::Published(_))) {
        if let Some(object) = staging_rename(root)? {
            if matches!(previous, Some(DeferredRename::Staging(old)) if *old != object) {
                return Ok(None);
            }
            return Ok(Some(DeferredRename::Staging(object)));
        }
    }
    let Some(active) = rename_writer_active(root)? else {
        return Ok(None);
    };
    match previous {
        #[cfg(target_os = "linux")]
        Some(DeferredRename::Staging(object)) if *object != active.object => Ok(None),
        Some(DeferredRename::Published(old)) if *old != active => Ok(None),
        _ => Ok(Some(DeferredRename::Published(active))),
    }
}

pub(super) fn directories_match_without_rename(
    pinned: &str,
    store: &Store,
) -> anyhow::Result<bool> {
    // The caller has verified the active rename. Keep the same bounded roster
    // check for every binding namespace against its pinned read transaction.
    let current = directories(store)?;
    recorded_membership_matches(store, pinned, &current, Membership::IgnoreRename)
}

pub(super) fn directory_stamps(root: &Directory, include_change_time: bool) -> anyhow::Result<String> {
    let mut stamps = Vec::new();
    for folder in storage::BINDING_DIRS.into_iter().chain(CONTROL_DIRS) {
        let mut parent = checked(Directory::open_listing(&root.path))?;
        let mut missing = false;
        for part in Path::new(folder).components() {
            let name = part
                .as_os_str()
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("Invalid binding namespace"))?;
            match fs::symlink_metadata(parent.path.join(name)) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    missing = true;
                    break;
                }
                Err(e) => return Err(e.into()),
                Ok(m) => anyhow::ensure!(
                    m.is_dir() && !m.file_type().is_symlink(),
                    "Binding namespace is not a directory"
                ),
            }
            parent = checked(parent.child(name))?;
        }
        if missing {
            stamps.push(Value::Null)
        } else {
            let (id, m) = crate::platform::FileIdentity::at(&parent.path)?;
            checked(parent.verify_listing())?;
            let mut stamp = vec![
                json!(id.device),
                json!(id.inode),
                json!(id.modified),
                json!(id.modified_nanos),
                json!(m.len()),
            ];
            if include_change_time {
                #[cfg(unix)]
                let changed = {
                    use std::os::unix::fs::MetadataExt;
                    (m.ctime(), m.ctime_nsec())
                };
                #[cfg(not(unix))]
                let changed = (0, 0);
                stamp.push(json!(changed));
            }
            stamps.push(Value::Array(stamp));
        }
    }
    checked(root.verify_listing())?;
    Ok(serde_json::to_string(&stamps)?)
}
pub(super) fn gap_stamp(store: &Store) -> anyhow::Result<String> {
    let parent = checked(store.root.child("listing-metadata"))?;
    let stamp = |directory: &Directory| -> anyhow::Result<_> {
        Ok(checked(directory.read_private_optional("coverage-lost.json"))?
            .as_ref()
            .map(store::version)
            .transpose()?
            .unwrap_or_default())
    };
    let shared = stamp(&parent)?;
    match store.index {
        store::Index::Shared => Ok(shared),
        store::Index::Certified => {
            Ok(serde_json::to_string(&[shared, stamp(&store.index.directory(parent)?)?])?)
        }
    }
}
fn begin(store: &Store, base: i64) -> anyhow::Result<Scan> {
    let dirs = directories(store)?;
    let gap = gap_stamp(store)?;
    store
        .db
        .execute("UPDATE meta SET ready=0,serial=serial+1 WHERE id=1", [])?;
    let generation = if cfg!(any(target_os = "linux", target_os = "macos")) {
        "INSERT INTO generations(generation,complete,dirs,gap,epoch) SELECT serial,0,?1,?2,epoch FROM meta WHERE id=1"
    } else {
        "INSERT INTO generations(generation,complete,dirs,gap) SELECT serial,0,?1,?2 FROM meta WHERE id=1"
    };
    store.db.execute(generation, params![dirs, gap])?;
    store.db.execute(
        "INSERT INTO scan SELECT 1,serial,?3,0,'',?1,writes,?2,0,?4 FROM meta WHERE id=1",
        params![dirs, gap, if base == 0 { 0 } else { 6 }, base],
    )?;
    scan(&store.db)?.ok_or_else(|| anyhow::anyhow!("Missing display scan"))
}
fn save(store: &Store, s: &Scan) -> anyhow::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if s.base == 0 && store.index == store::Index::Certified {
        point::retire_expired_base(store)?;
    }
    store.db.execute(
        "UPDATE scan SET phase=?1,folder=?2,after_key=?3,problems=?4 WHERE id=1 AND generation=?5",
        params![s.phase, s.folder, s.after, s.problems, s.generation],
    )?;
    Ok(())
}
enum Observation {
    Pending(decode::ResultSlot),
    Known {
        seed: Option<String>,
        stamp: Option<String>,
        shadow: bool,
    },
    Later,
}
// A legacy alias needing canonical repair is unsupported display input, not a
// second current session. This point read is charged to the same raw-I/O budget.
fn current_route(
    store: &Store,
    key: &Key,
    name: &Value,
    shadow: bool,
    stats: &mut Stats,
) -> anyhow::Result<bool> {
    if key.0.contains("/") && !key.0.starts_with("bindings/") || shadow {
        return Ok(true);
    }
    let path = store.root.path.join("name_routes").join(format!(
        "{}.json",
        storage::label_key(name.as_str().unwrap_or_default())
    ));
    let mut file = match crate::platform::no_follow(fs::OpenOptions::new().read(true)).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(error.into()),
    };
    let length = file.metadata()?.len();
    anyhow::ensure!(
        file.metadata()?.is_file() && length <= 32 << 10,
        "Legacy display route is unavailable"
    );
    if length as usize > STEP_BYTES - stats.bytes {
        return Ok(false);
    }
    let mut raw = Vec::new();
    let result = Read::by_ref(&mut file).take(length).read_to_end(&mut raw);
    stats.bytes += raw.len();
    result?;
    let route: Value = serde_json::from_slice(&raw)?;
    anyhow::ensure!(
        route["version"] == 1 && route["name"] == *name,
        "Legacy display route identity changed"
    );
    anyhow::bail!("Legacy alias requires canonical reconciliation before display");
}
fn cached_source(store: &Store, key: &Key, stamp: &str) -> anyhow::Result<Option<(String, Value)>> {
    let cached: Option<String> = store.db.prepare_cached(
        "SELECT CASE WHEN length(CAST(seed AS BLOB))<=262144 THEN seed ELSE NULL END
         FROM sources WHERE source=?1 AND stamp=?2 AND tombstone=0 AND issue IS NULL",
    )?.query_row(params![key.0, stamp], |r| r.get(0)).optional()?.flatten();
    Ok(cached.and_then(|seed| {
        model::display_decode(key, &seed).ok().map(|value| (seed, value))
    }))
}

// A canonical writer settles its own observed file stamp and projection in
// the shared database. Borrow only a validated current seed, never its
// membership, tombstones, intents or certificate. Pin at most one read
// transaction per repair slice. A busy or old cache costs a raw read.
#[derive(Default)]
struct WriterSeeds(std::cell::OnceCell<Option<Store>>);
impl WriterSeeds {
    fn get(&self, store: &Store, key: &Key, stamp: &str) -> Option<(String, Value)> {
        if store.index != store::Index::Certified {
            return None;
        }
        let reader = self.0.get_or_init(|| {
            let shared = Store::read(&store.root.path).ok()?;
            if shared.root.object().ok()? != store.root.object().ok()? {
                return None;
            }
            let usable: bool = shared.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sources) AND NOT EXISTS(SELECT 1 FROM intents)",
                [], |row| row.get(0),
            ).ok()?;
            usable.then_some(shared)
        }).as_ref()?;
        let (seed, value) = cached_source(reader, key, stamp).ok()??;
        value.get("damaged").is_none().then_some((seed, value))
    }
}

// Only the ordered queue shares a directory, within one transaction and
// one page. Reads still verify its identity and reopen each leaf.
struct QueuePage<'a> {
    writers: &'a WriterSeeds,
    pool: &'a mut decode::Pool,
    parent: Option<Arc<Directory>>,
    has_sources: bool,
    parallel_small: bool,
}

#[cfg(all(test, unix))]
#[test]
fn queue_page_rechecks_each_leaf_and_rejects_a_replaced_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let root = crate::platform::canonical(tmp.path()).unwrap();
    Directory::open(&root).unwrap().ensure_child("listing-metadata").unwrap()
        .replace_file("enabled", b"1\n").unwrap();
    let store = Store::open(&root).unwrap();
    let mut pool = decode::Pool::default();
    let writers = WriterSeeds::default();
    let mut page = QueuePage { writers: &writers, pool: &mut pool, parent: None, has_sources: false, parallel_small: false };
    let mut stats = Stats::default();
    let name = "codex/example/pinned";
    let leaf = format!("{}.json", storage::label_key(name));
    let folder = root.join("bindings");
    fs::create_dir(&folder).unwrap();
    let key = Key(format!("bindings/{leaf}"));
    let record = json!({"version":1,"name":name,"agent":"codex","phase":"idle"});
    let read = |key: &Key, page: &mut QueuePage<'_>, stats: &mut Stats| {
        observe(&store, key, stats, Some(page))
    };
    fs::write(root.join(&leaf), record.to_string()).unwrap();
    assert!(matches!(read(&Key(leaf.clone()), &mut page, &mut stats), Ok(Observation::Known { seed: Some(_), .. })));
    fs::write(folder.join(&leaf), record.to_string()).unwrap();
    assert!(matches!(read(&key, &mut page, &mut stats), Ok(Observation::Known { seed: Some(_), .. })));
    let parent = page.parent.clone().unwrap();
    assert_eq!(parent.path, folder);
    fs::remove_file(folder.join(&leaf)).unwrap();
    assert!(matches!(read(&key, &mut page, &mut stats), Ok(Observation::Known { stamp: None, .. })));
    assert!(Arc::ptr_eq(&parent, page.parent.as_ref().unwrap()));
    fs::rename(&folder, root.join("old")).unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(&leaf), record.to_string()).unwrap();
    assert!(read(&key, &mut page, &mut stats).is_err());
}

fn open_parent(store: &Store, folder: &Path) -> anyhow::Result<Option<Arc<Directory>>> {
    let mut parent = checked(Directory::open_listing(&store.root.path))?;
    for part in folder.components() {
        let name = part.as_os_str().to_str().unwrap();
        match fs::symlink_metadata(parent.path.join(name)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                store.verify()?;
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
            Ok(m) => anyhow::ensure!(
                m.is_dir() && !m.file_type().is_symlink(),
                "Unverified display source parent"
            ),
        }
        parent = checked(parent.child(name))?;
    }
    Ok(Some(Arc::new(parent)))
}

fn observe(
    store: &Store,
    key: &Key,
    stats: &mut Stats,
    census: Option<&mut QueuePage<'_>>,
) -> anyhow::Result<Observation> {
    observe_binding(store, key, stats, census, true, None)
}

fn observe_binding(
    store: &Store,
    key: &Key,
    stats: &mut Stats,
    mut census: Option<&mut QueuePage<'_>>,
    allow_cached: bool,
    prepared: Option<(String, decode::Prepared)>,
) -> anyhow::Result<Observation> {
    let (folder, name) = Key::parts(&key.0)?;
    let folder = Path::new(folder);
    let pinned = census.as_ref().and_then(|page| page.parent.as_ref())
        .filter(|dir| dir.path.strip_prefix(&store.root.path).ok() == Some(folder));
    let parent = if let Some(parent) = pinned {
        Arc::clone(parent)
    } else {
        let Some(parent) = open_parent(store, folder)? else {
            return Ok(Observation::Known { seed: None, stamp: None, shadow: false });
        };
        if let Some(page) = &mut census {
            page.parent = Some(Arc::clone(&parent));
        }
        parent
    };
    let Some(file) = checked(parent.open_existing_optional(name))? else {
        checked(parent.verify_listing())?;
        return Ok(Observation::Known { seed: None, stamp: None, shadow: false });
    };
    let path = parent.path.join(name);
    let (stamp, length) = store::version_and_length(&file)?;
    if length > storage::ID_RECORD_BYTES {
        // Size comes from the same pinned regular file as the stamp. Never
        // open a body outside the saved-record contract or reuse a writer's
        // projection for it. A replacement must be observed from scratch.
        damage::legacy_route_absent(&store.root, key)?;
        checked(parent.verify_listing())?;
        let current = checked(parent.open_existing_optional(name))?
            .ok_or_else(|| anyhow::anyhow!("Oversized display source disappeared"))?;
        anyhow::ensure!(
            store::version(&file)? == stamp && store::version(&current)? == stamp,
            "Oversized display source changed"
        );
        #[cfg(unix)]
        detail::schedule(key, &stamp);
        return Ok(Observation::Known {
            seed: Some(damage::oversized(key)?),
            stamp: Some(stamp),
            shadow: false,
        });
    }
    // Reopen the current leaf under the gate and check the route here.
    // A replacement since preparation goes through the normal read path.
    if let Some((_, row)) = prepared.filter(|(version, _)| *version == stamp) {
        checked(parent.verify_listing())?;
        return decoded(store, key, stats, stamp, Ok(row));
    }
    let cached = if allow_cached && census.as_ref().is_none_or(|page| page.has_sources) {
        cached_source(store, key, &stamp)?
    } else {
        None
    };
    if let Some((seed, projected)) = cached.or_else(|| census.as_ref()?.writers.get(store, key, &stamp))
    {
        if projected.get("damaged").is_some() {
            damage::legacy_route_absent(&store.root, key)?;
        } else if !current_route(
            store, key, &projected["record"]["name"], projected["record"]["rename_shadow"] == true, stats,
        )? {
            return Ok(Observation::Later);
        }
        checked(parent.verify_listing())?;
        let current = crate::platform::no_follow(fs::OpenOptions::new().read(true)).open(&path)?;
        anyhow::ensure!(
            store::version(&current)? == stamp,
            "Display source changed during cache check"
        );
        return Ok(Observation::Known {
            seed: Some(seed),
            stamp: Some(stamp),
            shadow: projected["record"]["rename_shadow"] == true,
        });
    }
    if length as usize > STEP_BYTES - stats.bytes {
        return Ok(Observation::Later);
    }
    let input = decode::Input { parent, path, file, length, stamp };
    let input = if let Some(page) = census {
        match page.pool.submit(key, input, page.parallel_small) {
            decode::Submission::Queued(slot) => {
                // Charge the entire reservation before scheduling the next
                // source, even if this read fails or its result is discarded.
                stats.bytes += length as usize;
                return Ok(Observation::Pending(slot));
            }
            decode::Submission::Inline(input) => input,
        }
    } else {
        input
    };
    let mut bytes = Vec::with_capacity(length as usize);
    let read = input.read(&mut bytes);
    stats.bytes += bytes.len();
    decoded(store, key, stats, read?, decode::prepare(key, &bytes))
}

fn decoded(
    store: &Store,
    key: &Key,
    stats: &mut Stats,
    stamp: String,
    result: serde_json::Result<decode::Prepared>,
) -> anyhow::Result<Observation> {
    let value = match result {
        Ok(value) => value,
        Err(error) if damage::malformed(&error) => {
            damage::legacy_route_absent(&store.root, key)?;
            return Ok(Observation::Known { seed: Some(damage::encode(key)?), stamp: Some(stamp), shadow: false });
        }
        Err(error) => return Err(error.into()),
    };
    if !current_route(store, key, &value.name, value.shadow, stats)? {
        return Ok(Observation::Later);
    }
    Ok(Observation::Known {
        seed: Some(value.seed?),
        stamp: Some(stamp),
        shadow: value.shadow,
    })
}
fn project(
    store: &Store,
    s: &mut Scan,
    key: &Key,
    stats: &mut Stats,
    item: anyhow::Result<Observation>,
) -> anyhow::Result<bool> {
    match item {
        Ok(Observation::Pending(..)) => unreachable!("a completed decode cannot be pending"),
        Ok(Observation::Later) => return Ok(false),
        Ok(Observation::Known { seed, stamp, shadow }) => {
            let size = seed.as_ref().map_or(0, String::len);
            if size > (512 << 10) - stats.seed_bytes {
                return Ok(false);
            }
            stats.seed_bytes += size;
            store.db.prepare_cached("UPDATE meta SET revision=revision+1 WHERE id=1")?
                .execute([])?;
            store.db.prepare_cached(
                "INSERT INTO sources(source,seed,stamp,revision,tombstone,issue)
                 VALUES(?1,?2,?3,(SELECT revision FROM meta WHERE id=1),?4,NULL)
                 ON CONFLICT(source) DO UPDATE SET seed=excluded.seed,stamp=excluded.stamp,
                 revision=excluded.revision,tombstone=excluded.tombstone,issue=NULL",
            )?.execute(params![key.0, seed, stamp, i64::from(stamp.is_none())])?;
            if s.has_intents {
                store.db.prepare_cached("DELETE FROM intents WHERE source=?1")?.execute([&key.0])?;
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Store::record_change(
                &store.db, key, seed.as_deref(), stamp.as_deref(), stamp.is_none() || shadow,
            )?;
            if let Some(seed) = seed.filter(|_| !shadow) {
                store.db.prepare_cached(
                    "INSERT OR REPLACE INTO snapshots(generation,source,seed,stamp) VALUES(?1,?2,?3,?4)",
                )?.execute(params![s.generation, key.0, seed, stamp])?;
            } else {
                store.db.prepare_cached("DELETE FROM snapshots WHERE generation=?1 AND source=?2")?
                    .execute(params![s.generation, key.0])?;
            }
        }
        Err(error) => {
            // Unknown retains its previous seed. It is NOT a tombstone and
            // this scan cannot replace a complete published generation.
            let reason = error.to_string().chars().take(256).collect::<String>();
            store.db.execute("INSERT INTO sources(source,seed,stamp,revision,tombstone,issue) VALUES(?1,NULL,NULL,0,0,?2) ON CONFLICT(source) DO UPDATE SET issue=excluded.issue",params![key.0,reason])?;
        }
    }
    stats.rows += 1;
    Ok(true)
}
// Read ahead only in the initial queue phase.
// Charge each read immediately. A later byte or seed limit leaves the
// cursor before the first uncommitted key, including any prefetched rows.
fn project_queue(
    store: &Store,
    s: &mut Scan,
    names: Vec<String>,
    stats: &mut Stats,
    writers: &WriterSeeds,
    pool: &mut decode::Pool,
    until: Instant,
) -> anyhow::Result<bool> {
    // Queue keys increase strictly. If no local source remains above the
    // cursor, inserts of earlier keys cannot turn a later miss into a hit.
    // Probe again on every page, still checking the independent writer cache.
    let has_sources: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sources WHERE source>?1)",
        [&s.after], |row| row.get(0),
    )?;
    let parallel_small = !has_sources && names.len() == STEP_ROWS;
    let mut page = QueuePage { writers, pool, parent: None, has_sources, parallel_small };
    let mut pending = std::collections::VecDeque::new();
    let mut names = names.into_iter();
    let mut exhausted = false;
    loop {
        while pending.len() < decode::WINDOW
            && !exhausted
            && stats.entries + pending.len() < STEP_ENTRIES
            && stats.rows + pending.len() < STEP_ROWS
            && Instant::now() < until
        {
            let Some(name) = names.next() else { break };
            let key = Key(name);
            let item = observe(store, &key, stats, Some(&mut page));
            // A reservation that cannot fit will stop this page when its
            // turn comes. Do not speculatively open any later source.
            exhausted = matches!(item, Ok(Observation::Later));
            let scheduled = matches!(item, Ok(Observation::Pending(..)));
            pending.push_back((key, item));
            if !scheduled {
                break;
            }
        }
        let Some((key, item)) = pending.pop_front() else {
            return Ok(true);
        };
        let item = match item {
            Ok(Observation::Pending(slot)) => slot
                .receive()
                .context("Catalog decoder stopped")?
                .and_then(|(stamp, parsed)| decoded(store, &key, stats, stamp, parsed)),
            other => other,
        };
        if !project(store, s, &key, stats, item)? {
            return Ok(false);
        }
        s.after = key.0;
        stats.entries += 1;
        if Instant::now() >= until {
            return Ok(false);
        }
    }
}

fn keys(store: &Store, sql: &str, generation: i64, after: &str) -> anyhow::Result<Vec<String>> {
    let mut statement = store.db.prepare_cached(sql)?;
    let rows = statement
        .query_map(params![generation, after], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

// The previous two complete snapshots are immutable cursor targets. Remove
// abandoned scans and older generations in small indexed batches, not one
// unbounded DELETE at startup or on a writer's hot path.
fn collect(store: &Store, until: Instant) -> anyhow::Result<()> {
    let scanning: Option<i64> = store
        .db
        .query_row("SELECT generation FROM scan WHERE id=1", [], |r| r.get(0))
        .optional()?;
    let previous:Option<i64>=store.db.query_row("SELECT generation FROM generations WHERE complete=1 ORDER BY generation DESC LIMIT 1 OFFSET 1",[],|r|r.get(0)).optional()?;
    let failed:Option<i64>=store.db.query_row("SELECT generation FROM generations WHERE complete=0 AND generation!=?1 ORDER BY generation LIMIT 1",[scanning.unwrap_or(-1)],|r|r.get(0)).optional()?;
    let old:Option<i64>=store.db.query_row("SELECT generation FROM generations WHERE complete=1 AND generation<?1 ORDER BY generation LIMIT 1",[previous.unwrap_or(-1)],|r|r.get(0)).optional()?;
    if let Some(generation) = failed.or(old) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        store.db.execute(
            "UPDATE source_change_state SET floor=max(floor,(SELECT high_water FROM generations WHERE generation=?1)) WHERE id=1",
            [generation],
        )?;
        // A retired cursor must fail, not return a truncated old generation
        // while its rows are being collected in bounded batches.
        store.db.execute(
            "UPDATE generations SET complete=0 WHERE generation=?1",
            [generation],
        )?;
        let names = keys(
            store,
            "SELECT source FROM snapshots WHERE generation=?1 AND source>?2 ORDER BY source LIMIT 128",
            generation,
            "",
        )?;
        for name in names {
            if Instant::now() >= until {
                break;
            }
            store.db.execute(
                "DELETE FROM snapshots WHERE generation=?1 AND source=?2",
                params![generation, name],
            )?;
        }
        if Instant::now() < until {
            store.db.execute("DELETE FROM queue WHERE generation=?1 AND source IN(SELECT source FROM queue WHERE generation=?1 ORDER BY source LIMIT 128)",[generation])?;
        }
        store.db.execute("DELETE FROM dirty WHERE generation=?1 AND source IN(SELECT source FROM dirty WHERE generation=?1 ORDER BY source LIMIT 128)",[generation])?;
        let remains:bool=store.db.query_row("SELECT EXISTS(SELECT 1 FROM snapshots WHERE generation=?1) OR EXISTS(SELECT 1 FROM queue WHERE generation=?1) OR EXISTS(SELECT 1 FROM dirty WHERE generation=?1)",[generation],|r|r.get(0))?;
        if !remains {
            store
                .db
                .execute("DELETE FROM generations WHERE generation=?1", [generation])?;
        }
    }
    store.db.execute("DELETE FROM sources WHERE source IN(SELECT source FROM sources WHERE tombstone=1 AND NOT EXISTS(SELECT 1 FROM intents WHERE intents.source=sources.source) ORDER BY source LIMIT 8)",[])?;
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn same_point_namespace(old: &str, new: &str, key: &Key) -> anyhow::Result<bool> {
    let parent = Path::new(&key.0).parent().and_then(Path::to_str).unwrap_or_default();
    same_namespace_except(old, new, parent)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn same_namespace_except(old: &str, new: &str, parent: &str) -> anyhow::Result<bool> {
    let old: Vec<Value> = serde_json::from_str(old)?;
    let new: Vec<Value> = serde_json::from_str(new)?;
    let folders = storage::BINDING_DIRS.into_iter().chain(CONTROL_DIRS);
    Ok(old.len() == storage::BINDING_DIRS.len() + CONTROL_DIRS.len() && old.len() == new.len()
        && folders.zip(old.iter().zip(&new)).all(|(folder, (before, after))| {
            before == after || (folder == parent && before.is_array() && after.is_array()
                && before[0] == after[0] && before[1] == after[1])
        }))
}

pub(super) fn saved_prompt_eligible(key: &Key, record: &Value) -> bool {
    !(key.0.starts_with("dsh/") || key.0.starts_with("opencode/")
        || !matches!(string(record, "backend"), "" | "tmux")
        || !(matches!(string(record, "state"), "stopped" | "paused") || record["phase"] == "interrupted")
        || string(record, "conversation_id").is_empty()
        || !record["pid"].is_null() || !record["supervisor_pid"].is_null()
        || record["_listing"]["requires_canonical"] != false
        || record["_listing"]["live_public"] != false
        || record["rename_shadow"] == true)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn live_activity_eligible(key: &Key, record: &Value) -> bool {
    !key.0.starts_with("dsh/") && !key.0.starts_with("opencode/")
        && matches!(string(record, "agent"), "codex" | "claude")
        && matches!(string(record, "backend"), "" | "tmux")
        && matches!(string(record, "state"), "" | "running")
        && matches!((string(record, "phase"), string(record, "activity")),
            ("idle", "idle") | ("working" | "tool", "busy"))
        && !string(record, "conversation_id").is_empty()
        && !string(record, "pane").is_empty()
        && record["rename_shadow"] != true
        && ((record["_listing"]["live_public"] == true
                && record["_listing"]["requires_canonical"] == false)
            || (record["agent"] == "codex"
                && record["_listing"]["live_public"] == false
                && record["_listing"]["requires_canonical"] == true
                && ["finished_children_digest", "working_children_digest"].iter().any(|field| {
                    record["_listing"][*field].as_str().is_some_and(|digest| {
                        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                })))
        && record["_listing"]["process_pin_checked"] == true
        && process_index::pins::Pin::display_seed(record).is_some()
}

// The digest covers all child IDs, non-progress fields and private data.
// Compare the projected progress too. A changed child needs a newer tool
// hook, even when both hooks have the same kind or the tool name is reused.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn child_progress_forward(old: &Value, new: &Value) -> bool {
    let (Some(old), Some(new)) = (old.as_object(), new.as_object()) else { return false };
    !old.is_empty() && old.len() == new.len() && old.iter().all(|(id, a)| {
        let Some(b) = new.get(id) else { return false };
        a == b || (model::tool_progress(a) && model::tool_progress(b)
            && b["updated"].as_f64() > a["updated"].as_f64())
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PointChange {
    Saved,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    Live,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    FirstIdle,
}

pub(super) fn point_change(key: &Key, old: &str, new: &str) -> anyhow::Result<Option<PointChange>> {
    let mut before = Seed::decode(key, old)?;
    let mut after = Seed::decode(key, new)?;
    let kind = if saved_prompt_eligible(key, &before["record"]) {
        PointChange::Saved
    } else {
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        return Ok(None);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if live_activity_eligible(key, &before["record"]) && live_activity_eligible(key, &after["record"]) {
            PointChange::Live
        } else {
            return Ok(first_idle(key, before["record"].take(), after["record"].take())
                .then_some(PointChange::FirstIdle));
        }
    };
    let before = &mut before["record"];
    let after = &mut after["record"];
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if kind == PointChange::Live && before["_listing"]["working_children_digest"].is_string() {
        if before["_listing"]["working_children_digest"] != after["_listing"]["working_children_digest"]
            || !child_progress_forward(&before["subagents"], &after["subagents"])
        {
            return Ok(None);
        }
        before.as_object_mut().unwrap().remove("subagents");
        after.as_object_mut().unwrap().remove("subagents");
    }
    for row in [before.as_object_mut().unwrap(), after.as_object_mut().unwrap()] {
        row.remove("updated");
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if kind == PointChange::Live {
            for field in ["activity", "phase", "last_event_at", "last_main_progress_at", "active_tools"] {
                row.remove(field);
            }
            // Retain the child digest and the canonical classification.
            // Parent prompts, replies and recovery metadata must still match.
            if row["_listing"]["requires_canonical"] == true {
                continue;
            }
            // Never ignore changes in ownership, launch pins, routing,
            // approvals, reply identity or the public classification.
            for field in [
                "turn_started", "main_done", "last_error", "last_message", "recovery_user_text", "recovery_user_at",
                "recovery_success_at",
            ] {
                row.remove(field);
            }
        }
        row.remove("prompt");
    }
    Ok((before == after).then_some(kind))
}

/// A short drain can itself observe the middle of a burst. Continue
/// until quiet, within the original event budget and at most eight
/// samples. The post-staging drain remains mandatory even after silence.
#[cfg(target_os = "linux")]
fn settle_batch(
    batch: &mut changes::Batch,
    mut sample: impl FnMut(usize, Duration) -> anyhow::Result<changes::Batch>,
) -> anyhow::Result<()> {
    for round in 0..8 {
        if batch.restart || !batch.caught_up || batch.entries >= STEP_ENTRIES
            || batch.keys.len() > point::PROOF_ROWS as usize
        {
            break;
        }
        let delay = Duration::from_millis(if round == 0 { 4 } else { 8 });
        let extra = sample(STEP_ENTRIES - batch.entries, delay)?;
        if !extend_batch(batch, extra) {
            break;
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn extend_batch(batch: &mut changes::Batch, extra: changes::Batch) -> bool {
    batch.entries += extra.entries;
    batch.caught_up = extra.caught_up;
    batch.restart |= extra.restart;
    batch.restart_reason = batch.restart_reason.or(extra.restart_reason);
    batch.rename |= extra.rename;
    if extra.entries == 0 {
        return false;
    }
    batch.keys.extend(extra.keys);
    batch.keys.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    batch.keys.dedup_by(|a, b| a.0 == b.0);
    true
}

// Cache creation can be followed by a burst of SQLite sidecars while
// the first roster is being checked. Only wait if events are already
// queued, outside the gate and before spending the single fresh check.
#[cfg(target_os = "linux")]
fn settle_root_retry(
    batch: &mut changes::Batch,
    mut sample: impl FnMut(usize, i32) -> anyhow::Result<changes::Batch>,
) -> anyhow::Result<()> {
    let until = Instant::now() + Duration::from_millis(IDLE_POLL_MS as u64);
    let mut timeout = 0;
    while batch.entries < STEP_ENTRIES {
        let extra = sample(STEP_ENTRIES - batch.entries, timeout)?;
        if !extend_batch(batch, extra) || batch.restart || !batch.caught_up || !batch.keys.is_empty() {
            break;
        }
        timeout = until.saturating_duration_since(Instant::now()).as_millis() as i32;
        if timeout == 0 {
            break;
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn unknown_launch(record: &Value) -> bool {
    record["phase"] == "unknown" && record["activity"] == "unknown"
        && string(record, "conversation_id").is_empty()
}

// Directory activity alone does not mean another session needs the writer.
// Retain the entire drain (including loss and control changes) and charge
// it to the next pass. Even a repeat of the original key gets a fresh read.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn wait_for_receipt(
    batch: &mut changes::Batch,
    mut missing: impl FnMut() -> bool,
    mut sample: impl FnMut(usize, Duration) -> anyhow::Result<Option<changes::Batch>>,
) -> anyhow::Result<()> {
    let stop = Instant::now() + Duration::from_millis(275);
    for _ in 0..11 {
        let left = stop.saturating_duration_since(Instant::now());
        if left.is_zero() || batch.entries >= STEP_ENTRIES || !missing() {
            break;
        }
        let timeout = left.min(Duration::from_millis(25));
        if let Some(extra) = sample(STEP_ENTRIES - batch.entries, timeout)? {
            extend_batch(batch, extra);
            if batch.restart || batch.keys.len() != 1 {
                break;
            }
        }
    }
    Ok(())
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[test]
fn receipt_wait_retains_wakeups_and_yields_to_another_key_or_loss() {
    let first = Key("first.json".into());
    for stop in ["loss", "other", "budget", "timeout"] {
        let mut batch = changes::Batch { keys: vec![first.clone()], ..Default::default() };
        let mut calls = 0;
        wait_for_receipt(&mut batch, || true, |limit, _| {
            calls += 1;
            assert_eq!(limit, STEP_ENTRIES - calls + 1);
            let mut next = changes::Batch { entries: 1, ..Default::default() };
            match calls {
                1 => (), // Unrelated directory activity.
                2 => next.keys.push(first.clone()),
                3 if stop == "other" => next.keys.push(Key("second.json".into())),
                3 if stop == "loss" => next.restart = true,
                3 if stop == "budget" => next.entries = limit,
                _ => assert_eq!(stop, "timeout"),
            }
            Ok(Some(next))
        }).unwrap();
        assert_eq!(calls, if stop == "timeout" { 11 } else { 3 });
        assert_eq!(batch.entries, if stop == "budget" { STEP_ENTRIES } else { calls });
        assert_eq!(batch.restart, stop == "loss");
        assert_eq!(batch.keys.len(), if stop == "other" { 2 } else { 1 });
    }
}

// Keep one deadline outside the gate. A launch can publish a second
// unknown record before the native session reports its conversation.
// The rename and close can arrive in separate inotify drains. Allow a
// probe for each, sharing one byte budget. A further hint, a second key,
// loss or an inconclusive read all return to ordinary admission.
#[cfg(target_os = "linux")]
fn wait_for_launch_change(
    root: &Path,
    pending: &mut Prepared,
    mut sample: impl FnMut(usize, i32) -> anyhow::Result<changes::Batch>,
) -> anyhow::Result<()> {
    let batch = &mut pending.batch;
    let until = Instant::now() + Duration::from_millis(300);
    let mut probes = 0;
    while batch.entries < STEP_ENTRIES {
        let millis = until.saturating_duration_since(Instant::now()).as_millis();
        if millis == 0 {
            break;
        }
        let extra = sample(STEP_ENTRIES - batch.entries, millis as i32)?;
        let binding = !extra.keys.is_empty();
        if !extend_batch(batch, extra) || batch.restart || !batch.caught_up {
            break;
        }
        if !binding {
            continue;
        }
        if batch.keys.len() != 1 || probes == 2 || batch.entries == STEP_ENTRIES || Instant::now() >= until {
            break;
        }
        probes += 1;
        let charged = pending.inputs.bytes;
        pending.inputs = PointInputs::read_bounded(root, batch, point::PROOF_BYTES as usize - charged);
        pending.inputs.bytes += charged;
        let key = &batch.keys[0];
        let Some((_, row)) = pending.inputs.rows.get(&key.0) else { break };
        let Ok(seed) = &row.seed else { break };
        let Ok(decoded) = Seed::decode(key, seed) else { break };
        if decoded["record"]["startup_kind"] != "new" || !unknown_launch(&decoded["record"]) {
            break;
        }
        // The intermediate bytes still count against the next slice.
        // A ready row follows the usual stamp and route checks instead.
        pending.inputs.rows.clear();
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn launch_wait_can_span_one_intermediate_startup_write() {
    let tmp = tempfile::tempdir().unwrap();
    let root = crate::platform::canonical(tmp.path()).unwrap();
    let name = "codex/example/launch";
    let key = Key(format!("{}.json", storage::label_key(name)));
    let path = root.join(&key.0);
    let mut record = json!({"version":1,"name":name,"agent":"codex","startup_kind":"new",
        "phase":"unknown","activity":"unknown","conversation_id":""});
    let hint = || changes::Batch {
        entries: 1, keys: vec![key.clone()], caught_up: true, ..Default::default()
    };
    let mut pending = Prepared::new(hint(), PointPass::AfterLaunchWait);
    let mut hints = 0;
    wait_for_launch_change(&root, &mut pending, |limit, _| {
        hints += 1;
        assert_eq!(limit, STEP_ENTRIES - hints);
        if hints == 3 {
            record["phase"] = json!("idle");
            record["activity"] = json!("idle");
            record["conversation_id"] = json!("ready");
        }
        assert!(hints <= 3);
        if hints != 2 {
            storage::atomic(&path, &record.to_string()).unwrap();
        }
        Ok(hint())
    }).unwrap();
    assert_eq!(hints, 3);
    assert_eq!(pending.batch.entries, 4);
    assert!(pending.inputs.bytes > 0 && pending.inputs.rows.is_empty());

    // A ready first hint is immediately available for normal admission.
    let mut pending = Prepared::new(hint(), PointPass::AfterLaunchWait);
    wait_for_launch_change(&root, &mut pending, |limit, _| {
        assert_eq!(limit, STEP_ENTRIES - 1);
        Ok(hint())
    }).unwrap();
    assert!(pending.inputs.rows.contains_key(&key.0));

    // The same unknown record cannot spend a second interval. Keep
    // the raw read charge, even when the hint describes a duplicate.
    record["phase"] = json!("unknown");
    record["activity"] = json!("unknown");
    record["conversation_id"] = json!("");
    storage::atomic(&path, &record.to_string()).unwrap();
    let mut pending = Prepared::new(hint(), PointPass::AfterLaunchWait);
    wait_for_launch_change(&root, &mut pending, |_, _| Ok(hint())).unwrap();
    assert_eq!(pending.batch.entries, 4);
    assert_eq!(pending.inputs.bytes, 2 * record.to_string().len());
    assert!(pending.inputs.rows.is_empty());

    for mut extra in [
        changes::Batch { restart: true, ..hint() },
        changes::Batch { entries: STEP_ENTRIES - 1, ..hint() },
        changes::Batch { keys: vec![Key("second".into())], ..hint() },
    ] {
        let mut pending = Prepared::new(hint(), PointPass::AfterLaunchWait);
        wait_for_launch_change(&root, &mut pending, |limit, _| {
            assert_eq!(limit, STEP_ENTRIES - 1);
            Ok(std::mem::take(&mut extra))
        }).unwrap();
        assert_eq!(pending.inputs.bytes, 0);
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn root_retry_only_waits_for_unkeyed_events_and_preserves_every_drain() {
    for stop in ["quiet", "binding", "loss", "budget", "burst"] {
        let mut batch = changes::Batch::default();
        let mut calls = 0;
        settle_root_retry(&mut batch, |limit, timeout| {
            assert_eq!(limit, STEP_ENTRIES - calls);
            assert_eq!(timeout == 0, calls == 0);
            assert!(timeout <= IDLE_POLL_MS);
            calls += 1;
            let mut next = changes::Batch { entries: 1, caught_up: true, ..Default::default() };
            match (stop, calls) {
                ("quiet", 1) | ("burst", 3) => next.entries = 0,
                ("binding", 2) => next.keys.push(Key("late.json".into())),
                ("loss", 2) => next.restart = true,
                ("budget", 2) => next.entries = limit,
                (_, 1) | ("burst", 2) => (),
                _ => panic!("unexpected drain for {stop}"),
            }
            Ok(next)
        }).unwrap();
        assert_eq!(batch.entries, match stop { "quiet" => 0, "budget" => STEP_ENTRIES, _ => 2 });
        assert_eq!(batch.restart, stop == "loss");
        assert_eq!(batch.keys.len(), usize::from(stop == "binding"));
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn burst_drains_stop_on_quiet_loss_or_budget_and_deduplicate_across_samples() {
    let events = |entries, key: &str| changes::Batch {
        entries, keys: vec![Key(key.into())], caught_up: true, ..Default::default()
    };
    let mut batch = events(1, "first");
    let mut samples = [events(2, "second"), events(1, "first"), events(3, "third"),
        changes::Batch { caught_up: true, ..Default::default() }].into_iter();
    settle_batch(&mut batch, |_, _| Ok(samples.next().unwrap())).unwrap();
    assert_eq!((batch.entries, batch.keys.len()), (7, 3));
    let mut batch = events(1, "first");
    settle_batch(&mut batch, |_, _| Ok(events(1, "first"))).unwrap();
    assert_eq!((batch.entries, batch.keys.len()), (9, 1));
    let mut batch = events(STEP_ENTRIES - 2, "first");
    settle_batch(&mut batch, |left, _| {
        assert_eq!(left, 2);
        Ok(events(left, "second"))
    }).unwrap();
    assert_eq!(batch.entries, STEP_ENTRIES);
    let mut batch = events(1, "first");
    settle_batch(&mut batch, |_, _| Ok(changes::Batch { restart: true, ..events(1, "lost") })).unwrap();
    assert!(batch.restart);
    assert_eq!(batch.entries, 2);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn point_delivery(
    changes: &mut changes::Changes, batch: &mut changes::Batch, _until: Instant,
) -> anyhow::Result<bool> {
    #[cfg(target_os = "linux")]
    let extra = changes.drain(STEP_ENTRIES - batch.entries)?;
    #[cfg(target_os = "macos")]
    let extra = changes.point_barrier(STEP_ENTRIES - batch.entries, _until)?;
    // Both inotify and the Darwin barrier can report unrelated files.
    // Callers still require a complete drain, no restart and unchanged
    // directories, coverage, gap and source stamps before publication.
    let quiet = extra.keys.is_empty();
    extend_batch(batch, extra);
    // A replacement may have arrived after the sentinel was written.
    // Require a new delivery barrier for the enlarged set before retrying.
    #[cfg(target_os = "macos")]
    if !quiet {
        batch.caught_up = false;
    }
    Ok(quiet)
}

// Only an entirely new, unambiguous binding can have an absent predecessor.
// In particular a failed join against a tombstone, shadow, issue or damaged
// snapshot is not evidence that the source was absent.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn unused_identity(
    store: &Store, generation: i64, key: &Key, record: &Value,
) -> anyhow::Result<bool> {
    let absent: bool = store.db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sources WHERE source=?1)
            AND NOT EXISTS(SELECT 1 FROM snapshots WHERE generation=?2 AND source=?1)",
        params![key.0, generation], |r| r.get(0),
    )?;
    Ok(absent && unique_identity(store, generation, key, record)?)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn unique_identity(
    store: &Store, generation: i64, key: &Key, record: &Value,
) -> anyhow::Result<bool> {
    Ok(store.db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sources INDEXED BY sources_name
                WHERE tombstone=0 AND json_extract(seed,'$.record.name')=?3 AND source<>?1)
            AND NOT EXISTS(SELECT 1 FROM snapshots INDEXED BY snapshots_session
                WHERE generation=?2 AND json_extract(seed,'$.record.session_id')=?4 AND source<>?1)
            AND NOT EXISTS(SELECT 1 FROM snapshots INDEXED BY snapshots_conversation
                WHERE generation=?2 AND json_extract(seed,'$.record.conversation_id')=?5)",
        params![key.0, generation, string(record, "name"), string(record, "session_id"),
            record["conversation_id"].as_str().filter(|id| !id.is_empty())],
        |r| r.get(0),
    )?)
}

pub(super) fn plain_saved(key: &Key, record: &Value) -> bool {
    saved_prompt_eligible(key, record)
        && record["activity"] == "idle"
        && record["phase"] == "interrupted"
        && matches!(string(record, "state"), "" | "stopped" | "paused")
        && ["starting", "clearing", "resuming", "terminating"].iter()
            .all(|field| record[*field].is_null() || record[*field] == false)
        && record["startup_kind"].is_null() && record["launch_id"].is_null()
        && record["supervisor"].is_null() && record["rename_target"].is_null()
        && !string(record, "run_id").is_empty()
        && uuid::Uuid::parse_str(string(record, "session_id")).is_ok_and(|id| !id.is_nil())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn launch_identity(record: &Value) -> bool {
    record["startup_kind"] == "new" && record["run_identity_version"] == 1
        && matches!(string(record, "agent"), "codex" | "claude")
        && matches!(string(record, "backend"), "" | "tmux")
        && record["rename_shadow"] != true
        && ["session_id", "run_id", "launch_id"].iter().all(|field| {
            let text = string(record, field);
            uuid::Uuid::parse_str(text).is_ok_and(|id| !id.is_nil() && id.to_string() == text)
        })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn pending_launch(key: &Key, record: &Value) -> bool {
    launch_identity(record) && unknown_launch(record)
        && !key.0.starts_with("dsh/") && !key.0.starts_with("opencode/")
        && matches!(string(record, "state"), "" | "running")
        && !string(record, "pane").is_empty()
        && record["_listing"]["pending_launch"] == true
        && record["_listing"]["live_public"] == false
        && record["_listing"]["requires_canonical"] == false
        && record["_listing"]["process_pin_checked"] == true
        && process_index::pins::Pin::display_seed(record).is_some()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn launch_proof(store: &Store, key: &Key, record: &Value, stats: &mut Stats, retry_missing: bool)
    -> std::result::Result<(), PointResult>
{
    let reject = PointResult::Rejected(CloneReason::MissingBase);
    let Ok(id) = string(record, "session_id").parse() else { return Err(reject) };
    let pending = pending_launch(key, record);
    if STEP_BYTES - stats.bytes < 4097 || !pending && (!live_activity_eligible(key, record)
        || record["_listing"]["live_public"] != true)
    {
        return Err(reject);
    }
    stats.bytes += 4097; // Maximum receipt read, including the overflow probe.
    let folder = launches::folder_in(&store.root.path);
    match watch_source::initial_receipt(&folder, id, record) {
        Some(true) => Ok(()),
        None if retry_missing && !pending => Err(PointResult::AwaitReceipt(
            folder.join(format!("{}.json", string(record, "launch_id"))),
        )),
        _ => Err(reject),
    }
}

// The first native event supplies a conversation, never a new launch.
// Compare the entire remaining projection, including the original child and
// supervisor pins. Do not expand the ordinary live or saved change classes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn first_idle(key: &Key, mut before: Value, mut after: Value) -> bool {
    if !pending_launch(key, &before) || !launch_identity(&after)
        || after["phase"] != "idle" || !live_activity_eligible(key, &after)
        || after["_listing"]["live_public"] != true
        || !before["transcript"].is_null()
        || !["active_tools", "subagents"].iter().all(|field| {
            [&before, &after].iter().all(|r| r[*field].is_null() || r[*field].as_object().is_some_and(|v| v.is_empty()))
        })
    {
        return false;
    }
    for row in [&mut before, &mut after] {
        let fields = row.as_object_mut().unwrap();
        for field in ["conversation_id", "conversation_state", "transcript", "activity", "phase",
            "updated", "last_event_at", "last_main_progress_at", "main_done", "active_tools", "subagents"]
        {
            fields.remove(field);
        }
        let classification = fields.get_mut("_listing").unwrap().as_object_mut().unwrap();
        for field in ["pending_launch", "live_public", "saved_before_first_message"] {
            classification.remove(field);
        }
    }
    before == after
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct Edit {
    key: Key,
    old_seed: String,
    old_stamp: String,
    from_revision: i64,
    row: Option<(String, String)>,
    charge: i64,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg_attr(test, allow(clippy::too_many_arguments))]
fn try_point(
    store: &Store,
    coverage: &Directory,
    changes: &mut changes::Changes,
    candidate: &mut Prepared,
    stats: &mut Stats,
    point_proof: &mut Option<PointProof>,
    #[cfg(test)] before_commit: &mut Option<PointCommitHook>,
    until: Instant,
) -> anyhow::Result<PointResult> {
    let batch = &mut candidate.batch;
    if store.index != store::Index::Certified || !batch.caught_up || batch.restart || batch.keys.is_empty() {
        return Ok(PointResult::Rejected(CloneReason::FeedBehind));
    }
    if batch.keys.len() > point::PROOF_ROWS as usize {
        return Ok(PointResult::Rejected(CloneReason::KeyLimit));
    }
    let Some(cut) = store.active_cut()? else { return Ok(PointResult::Rejected(CloneReason::Cut)) };
    let (ready, revision, old_dirs, old_gap): (bool, i64, String, String) = store.db.query_row(
        "SELECT m.ready,m.revision,g.dirs,g.gap FROM meta m JOIN generations g ON g.generation=m.generation WHERE m.id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    if !ready || revision != cut.high_water || !store.matches_certificate(&cut) {
        return Ok(PointResult::Rejected(CloneReason::Cut));
    }
    let dirs = directories(store)?;
    let gap = gap_stamp(store)?;
    let mut replacements = Vec::new();
    let mut replacement_charge = 0;
    let mut retained_charge = 0;
    let mut seed_bytes = 0;
    let mut kind = None;
    for key in &batch.keys {
        if Instant::now() >= until {
            return Ok(PointResult::Rejected(CloneReason::Deadline));
        }
        if gap != old_gap {
            return Ok(PointResult::Rejected(CloneReason::Gap));
        }
        if !same_point_namespace(&old_dirs, &dirs, key)? {
            return Ok(PointResult::Rejected(CloneReason::Namespace));
        }
        let base: Option<(String, String, i64)> = store.db.prepare_cached(
            "SELECT p.seed,p.stamp,s.revision FROM snapshots p JOIN sources s ON s.source=p.source
             WHERE p.generation=?1 AND p.source=?2 AND s.tombstone=0 AND s.issue IS NULL
               AND s.seed=p.seed AND s.stamp=p.stamp AND s.revision BETWEEN 1 AND ?3
               AND length(CAST(p.seed AS BLOB))<=262144 AND length(CAST(p.stamp AS BLOB))<=1024",
        )?.query_row(
            params![cut.generation, key.0, revision],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?;
        // A single hint can be a delayed duplicate. Compare against freshly
        // decoded bytes, never a seed looked up by the very stamp in question.
        let single = batch.keys.len() == 1;
        if base.is_none() && (!single || dirs == old_dirs) {
            return Ok(PointResult::Rejected(CloneReason::MissingBase));
        }
        let observed = observe_binding(store, key, stats, None, !single, candidate.inputs.rows.remove(&key.0));
        let (seed, stamp) = match observed {
            Ok(Observation::Known { seed: Some(seed), stamp: Some(stamp), .. }) => (seed, stamp),
            Ok(Observation::Known { seed: None, stamp: None, shadow: false }) if single && dirs != old_dirs => {
                let Some((old_seed, old_stamp, from_revision)) = base else {
                    return Ok(PointResult::Rejected(CloneReason::Observation));
                };
                if !store::valid_version(&old_stamp)
                    || !Seed::decode(key, &old_seed).is_ok_and(|old| plain_saved(key, &old["record"]))
                {
                    return Ok(PointResult::Rejected(CloneReason::Observation));
                }
                let charge = (key.0.len() + old_seed.len() + old_stamp.len() + 64) as i64;
                retained_charge = charge;
                seed_bytes = old_seed.len();
                replacements.push(Edit { key: key.clone(), old_seed, old_stamp, from_revision, row: None, charge });
                break;
            }
            _ => return Ok(PointResult::Rejected(CloneReason::Observation)),
        };
        let (old_seed, old_stamp, from_revision, change) = if let Some((old_seed, old_stamp, from)) = base {
            let Ok(Some(change)) = point_change(key, &old_seed, &seed) else {
                return Ok(PointResult::Rejected(CloneReason::UnsupportedChange));
            };
            if change == PointChange::FirstIdle {
                if !single || !store::valid_version(&old_stamp) {
                    return Ok(PointResult::Rejected(CloneReason::UnsupportedChange));
                }
                let record = &Seed::decode(key, &seed)?["record"];
                if launch_proof(store, key, record, stats, false).is_err()
                    || !unique_identity(store, cut.generation, key, record)?
                {
                    return Ok(PointResult::Rejected(CloneReason::UnsupportedChange));
                }
            }
            (old_seed, old_stamp, from, change)
        } else {
            let Ok(decoded) = Seed::decode(key, &seed) else {
                return Ok(PointResult::Rejected(CloneReason::MissingBase));
            };
            let record = &decoded["record"];
            let saved = plain_saved(key, record);
            if !(saved || launch_identity(record)) || !unused_identity(store, cut.generation, key, record)? {
                return Ok(PointResult::Rejected(CloneReason::MissingBase));
            }
            let change = if saved {
                PointChange::Saved
            } else {
                // A marker can lag the launch file. In that case the first
                // successful read is on the redrain, before the launch has
                // ever yielded to its writer. Never repeat a launch wait or
                // reuse a staged certificate to grant one.
                let may_wait = candidate.pass == PointPass::Initial;
                #[cfg(target_os = "macos")]
                let may_wait = may_wait || (candidate.pass == PointPass::Redrain && candidate.synced.is_none());
                if may_wait && unknown_launch(record) {
                    return Ok(PointResult::AwaitLaunch);
                }
                let retry = matches!(candidate.pass, PointPass::Initial | PointPass::AfterLaunchWait);
                if let Err(outcome) = launch_proof(store, key, record, stats, retry) {
                    return Ok(outcome);
                }
                PointChange::Live
            };
            (point::ABSENT.to_owned(), String::new(), 0, change)
        };
        if stamp == old_stamp {
            // IN_CLOSE_WRITE can arrive without a write. Retain the exact
            // cut only if there is no other key, settlement or namespace
            // change to account for. A late event stays in the retry batch.
            if single && seed == old_seed && dirs == old_dirs && Instant::now() < until {
                let key = key.clone();
                if point_delivery(changes, batch, until)? && batch.caught_up && !batch.restart
                    && !watch::WatchIndexDisabled::observed(&store.root.path)
                    && directories(store)? == dirs && gap_stamp(store)? == gap
                    && store.covers(&cut) && store.source_stamp(&key)?.as_ref() == Some(&stamp)
                    && Instant::now() < until
                {
                    store.verify()?;
                    stats.entries = batch.entries;
                    stats.seed_bytes = seed.len() + old_seed.len();
                    stats.done = true;
                    stats.complete = true;
                    return Ok(PointResult::Unchanged);
                }
            }
            return Ok(PointResult::Rejected(CloneReason::SameStamp));
        }
        if kind.replace(change).is_some_and(|previous| previous != change) {
            return Ok(PointResult::Rejected(CloneReason::MixedChanges));
        }
        let charge = (key.0.len() + old_seed.len() + old_stamp.len() + 64) as i64;
        retained_charge += charge;
        replacement_charge += (key.0.len() + seed.len() + stamp.len() + 64) as i64;
        seed_bytes += seed.len() + old_seed.len();
        if seed_bytes > 512 << 10 || retained_charge > point::PROOF_BYTES || replacement_charge > point::PROOF_BYTES {
            return Ok(PointResult::Rejected(CloneReason::PayloadLimit));
        }
        replacements.push(Edit {
            key: key.clone(), old_seed, old_stamp, from_revision, row: Some((seed, stamp)), charge,
        });
    }
    let removal = replacements[0].row.is_none();
    let insertion = replacements[0].from_revision == 0;
    let first_event = kind == Some(PointChange::FirstIdle);
    let canonical = if removal || (insertion && kind == Some(PointChange::Saved)) {
        store.saved_membership_fence(&cut)?
    } else {
        let stamps = replacements.iter().filter_map(|edit| {
            edit.row.as_ref().map(|(_, stamp)| (edit.key.0.as_str(), stamp.as_str()))
        }).collect();
        // A newly learned conversation requires the same complete writer
        // history and exact projection as a new launch.
        let addition = replacements[0].row.as_ref().filter(|_| insertion || first_event).map(|(seed, _)| seed.as_str());
        store.point_fence(&cut, &stamps, addition)?
    };
    let Some(canonical) = canonical else {
        // A settled writer can precede its FSEvents callback. Demand
        // another delivery cut outside the gate, then prove the whole
        // union again. On a second mismatch even a clone could omit a
        // settled key, so rediscover the sources instead.
        #[cfg(target_os = "macos")]
        {
            batch.caught_up = false;
            batch.restart = candidate.pass != PointPass::Initial;
        }
        return Ok(PointResult::Rejected(CloneReason::Settlement));
    };
    // A second burst can replace a file before the old interval needs
    // renewal. Only this worker's prior commit proves that old file. The
    // incoming stamp is checked independently here and again at commit.
    let mut rewritten = BTreeMap::new();
    if let Some(prior) = point_proof.as_ref().filter(|proof| proof.cut == cut) {
        for Edit { key, old_seed, old_stamp, from_revision: from, row, .. } in &replacements {
            if prior.rows.get(&key.0).is_some_and(|(revision, seed, version)| {
                revision == from && seed == old_seed && version == old_stamp
            }) {
                rewritten.insert(key.0.as_str(), row.as_ref().map(|(_, stamp)| stamp.as_str()));
            }
        }
    }
    // A single commit and certificate cover the entire burst. Each key gets
    // its own contiguous revision so older journal readers can still follow.
    let tx = store.db.unchecked_transaction()?;
    let count = replacements.len() as i64;
    let proved = if removal {
        point::removal_base(store, &cut, &rewritten, until)?
    } else {
        point::reserve_proof(store, &cut, replacement_charge, count, &rewritten, until)?
    };
    if !proved {
        return Ok(PointResult::Rejected(CloneReason::Proof));
    }
    if !point::reserve(store, retained_charge, count)? {
        return Ok(PointResult::Rejected(CloneReason::History));
    }
    let frontier: i64 = tx.query_row(
        "SELECT base_revision FROM point_frontier WHERE id=1 AND epoch=?1 AND generation=?2",
        params![cut.epoch, cut.generation], |row| row.get(0),
    )?;
    let mut next = revision;
    for Edit { key, old_seed, old_stamp, from_revision, row, charge } in &replacements {
        if Instant::now() >= until {
            return Ok(PointResult::Rejected(CloneReason::Deadline));
        }
        next = next.checked_add(1).ok_or_else(|| anyhow::anyhow!("Display revision is exhausted"))?;
        tx.prepare_cached("INSERT INTO point_versions VALUES(?1,?2,?3,?4,?5,?6,?7)")?.execute(
            params![next, cut.generation, key.0, from_revision, old_seed, old_stamp, charge],
        )?;
        tx.prepare_cached("UPDATE meta SET revision=?1 WHERE id=1")?.execute([next])?;
        if *from_revision == 0 || row.is_none() || first_event {
            // A new conversation can change visible membership. Invalidate
            // direct saved-row projection even in an older running Watch.
            tx.execute("UPDATE meta SET writes=writes+1 WHERE id=1", [])?;
        }
        let Some((seed, stamp)) = row else {
            anyhow::ensure!(tx.execute(
                "UPDATE sources SET seed=NULL,stamp=NULL,revision=?2,tombstone=1 WHERE source=?1 AND revision=?3",
                params![key.0, next, from_revision],
            )? == 1 && tx.execute(
                "DELETE FROM snapshots WHERE generation=?1 AND source=?2", params![cut.generation, key.0],
            )? == 1, "Saved binding changed during removal");
            Store::record_change(&tx, key, None, None, true)?;
            continue;
        };
        if *from_revision == 0 {
            tx.execute("INSERT INTO sources(source,seed,stamp,revision,tombstone) VALUES(?1,?2,?3,?4,0)",
                params![key.0, seed, stamp, next])?;
            tx.execute("INSERT INTO snapshots(generation,source,seed,stamp) VALUES(?1,?2,?3,?4)",
                params![cut.generation, key.0, seed, stamp])?;
        } else {
            tx.prepare_cached("UPDATE sources SET seed=?2,stamp=?3,revision=?4 WHERE source=?1")?.execute(
                params![key.0, seed, stamp, next],
            )?;
            tx.prepare_cached("UPDATE snapshots SET seed=?3,stamp=?4 WHERE generation=?1 AND source=?2")?.execute(
                params![cut.generation, key.0, seed, stamp],
            )?;
        }
        Store::record_change(&tx, key, Some(seed), Some(stamp), false)?;
    }
    tx.execute(
        "UPDATE generations SET high_water=?2,dirs=?3 WHERE generation=?1",
        params![cut.generation, next, dirs],
    )?;
    let marker = if removal {
        Some(format!("-{}", batch.keys[0].0))
    } else {
        insertion.then(|| format!("+{}", batch.keys[0].0))
    };
    let published = store.certify(
        coverage, Some(canonical), Some(&cut), Some(marker.as_deref().unwrap_or(&batch.keys[0].0)),
        #[cfg(target_os = "macos")]
        Some(&mut candidate.synced),
    )?;
    #[cfg(test)]
    if let Some(hook) = before_commit.take() {
        hook()?;
    }
    let quiet = point_delivery(changes, batch, until)?;
    let stable = quiet && batch.caught_up && !batch.restart;
    // The certificate is staged, but neither cut metadata nor closed
    // versions are visible until the source, fence and namespace recheck.
    store.verify()?;
    #[cfg(target_os = "macos")]
    if !stable && !batch.restart {
        return Ok(PointResult::Interrupted(if quiet {
            CloneReason::StageBarrier
        } else {
            CloneReason::StageEvent
        }));
    }
    #[cfg(target_os = "linux")]
    if quiet && !batch.caught_up {
        return Ok(PointResult::Rejected(CloneReason::FeedBehind));
    }
    if !stable || watch::WatchIndexDisabled::observed(&store.root.path) {
        return Ok(PointResult::Rejected(CloneReason::StageEvent));
    }
    if directories(store)? != dirs {
        // Just as at idle, a replacement can land between the empty drain
        // and the directory check. Only queued evidence permits a retry.
        let late = changes.drain(STEP_ENTRIES - batch.entries)?;
        #[cfg(target_os = "macos")]
        let interrupted = !late.keys.is_empty();
        extend_batch(batch, late);
        #[cfg(target_os = "macos")]
        if interrupted {
            // Require a fresh marker even if this delivery finished a drain.
            batch.caught_up = false;
            return Ok(PointResult::Interrupted(CloneReason::StageEvent));
        }
        return Ok(PointResult::Rejected(CloneReason::StageDirectory));
    }
    if gap_stamp(store)? != gap || !store.covers(&published) {
        return Ok(PointResult::Rejected(CloneReason::StageCoverage));
    }
    for edit in &replacements {
        if store.source_stamp(&edit.key)?.as_deref() != edit.row.as_ref().map(|(_, stamp)| stamp.as_str()) {
            return Ok(PointResult::Rejected(CloneReason::StageVersion));
        }
    }
    tx.commit()?;
    stats.entries = batch.entries;
    stats.rows = replacements.len();
    // Install witnesses only after the transaction succeeds. A failed
    // attempt cannot discharge any of the next attempt's obligations.
    let mut rows = point_proof.take().filter(|previous| previous.cut == cut)
        .map(|previous| previous.rows).unwrap_or_default();
    rows.retain(|_, (at, _, _)| !removal && *at > frontier);
    for (offset, edit) in replacements.into_iter().enumerate() {
        if let Some((seed, stamp)) = edit.row {
            rows.insert(edit.key.0, (revision + offset as i64 + 1, seed, stamp));
        }
    }
    *point_proof = Some(PointProof { cut: published.clone(), rows });
    stats.seed_bytes = seed_bytes;
    stats.complete = true;
    stats.done = true;
    stats.published_cut = Some(published);
    Ok(PointResult::Published)
}

impl Background {
    #[cfg(all(test, target_os = "macos"))]
    pub(super) fn await_points(&mut self, count: usize) -> &mut Vec<Key> {
        let until = Instant::now() + changes::Changes::TEST_DELIVERY;
        let batch = self.changes.as_mut().unwrap().point_barrier(STEP_ENTRIES, until).unwrap();
        assert!(batch.caught_up && !batch.restart && batch.keys.len() == count);
        self.next_point_budget = Some(changes::Changes::TEST_DELIVERY);
        let prior = self.prepared.take();
        let pass = prior.as_ref().map_or(PointPass::Initial, |p| p.pass);
        let mut next = Prepared::new(batch, pass);
        next.first_root_check = prior.and_then(|p| p.first_root_check);
        &mut self.prepared.insert(next).batch.keys
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(super) fn exhaust_marker_page(&mut self) {
        // The post-stage marker cannot fit in this slice, even if its
        // callback arrives immediately. Leave it for the real next drain.
        self.prepared.as_mut().unwrap().batch.entries = STEP_ENTRIES;
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(super) fn deliver_key(&self, key: &Key) {
        self.changes.as_ref().unwrap().inject_at(&self.root.join(&key.0), 0);
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(super) fn repeat_after_staging(&mut self, key: &Key) {
        let deliver = self.changes.as_ref().unwrap().injector(&self.root.join(&key.0), 0);
        self.before_point_commit = Some(Box::new(move || {
            deliver();
            Ok(())
        }));
    }

    #[cfg(target_os = "macos")]
    pub(super) fn retained_cut(&self) -> Option<&coverage::Cut> {
        self.covered_cut.as_ref()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn quiet(&self) -> bool {
        self.storage == store::Index::Certified && self.covered_cut.is_some()
            && self.prepared.is_none() && self.membership.is_none() && self.deferred_rename.is_none()
            && self.iterator.is_none() && self.census_reader.is_none() && self.census_pager.is_none()
            && self.changes.as_ref().is_some_and(changes::Changes::quiet)
    }

    pub(super) fn wait_for_activity(&self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(changes) = &self.changes {
            #[cfg(target_os = "linux")]
            {
                changes.wait_for_activity(IDLE_POLL_MS);
                std::thread::sleep(Duration::from_millis(60));
            }
            #[cfg(target_os = "macos")]
            changes.wait_for_activity();
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn census_connection(&self) -> Option<&Connection> {
        self.census_reader.as_ref().map(|reader| &reader.db)
    }

    fn keep_census_wal(&mut self, store: &Store) {
        if self.storage != store::Index::Certified {
            return;
        }
        let Ok(object) = store.object() else { return };
        if self.census_reader.as_ref().is_some_and(|r| r.object().ok() == Some(object)) {
            return;
        }
        self.census_reader = Store::read_watch_index(&self.root, Some(object))
            .ok()
            .filter(|reader| reader.db.execute_batch("ROLLBACK").is_ok() && reader.db.is_autocommit());
    }

    fn reset_feed(&mut self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        { self.membership = None; }
        self.census_reader = None;
        self.decoders = decode::Pool::default();
        self.iterator = None;
        self.changes = None;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        { self.prepared = None; }
        self.covered_cut = None;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        { self.point_proof = None; }
        self.index = None;
        self.deferred_rename = None;
    }
    fn control_step(
        &mut self, store: &Store, batch: changes::Batch, reason: CensusReason,
    ) -> anyhow::Result<Stats> {
        if batch.keys.is_empty() && (!batch.restart || batch.rename) {
            if let Some(next) = defer_rename(&self.root, self.deferred_rename.as_ref())? {
                self.deferred_rename = Some(next);
                return Ok(Stats {
                    entries: batch.entries,
                    done: true,
                    complete: true,
                    ..Stats::default()
                });
            }
        }
        store.db.execute("UPDATE meta SET ready=0 WHERE id=1", [])?;
        self.reset_feed();
        self.next_census = reason;
        Ok(Stats {
            entries: batch.entries,
            feed_restart: (reason == CensusReason::FeedRestart)
                .then_some(batch.restart_reason.unwrap_or(FeedRestart::DeferredRename)),
            ..Stats::default()
        })
    }
    // Collect the burst before opening the writer gate. Canonical
    // publishers need that same gate to settle each replacement. Keep
    // the consumed events across a busy open, even if a scan has begun
    // by the time we acquire it. Feed replacement drops both together.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn prepare_idle(&mut self) -> anyhow::Result<()> {
        if self.storage != store::Index::Certified || self.covered_cut.is_none()
            || self.deferred_rename.is_some() || self.census_reader.is_some()
        {
            return Ok(());
        }
        let Some(changes) = self.changes.as_mut() else { return Ok(()) };
        if self.prepared.is_some() {
            #[cfg(target_os = "linux")]
            if let Some(p) = self.prepared.as_mut().filter(|p| {
                p.first_root_check.is_some() && self.membership.is_some() && p.batch.entries == 0
            }) {
                settle_root_retry(&mut p.batch, |limit, millis| {
                    if millis > 0 {
                        changes.wait_for_activity(millis);
                    }
                    changes.drain(limit)
                })?;
            }
            #[cfg(target_os = "macos")]
            if let Some(p) = self.prepared.as_mut().filter(|p| {
                (p.pass != PointPass::Initial || self.membership.is_some()) && p.batch.entries == 0
            }) {
                let budget = Duration::from_millis(40);
                // Tests targeting a particular staging race already allow
                // time for real FSEvents delivery at commit. Give their
                // preflight marker the same allowance to reach that race.
                #[cfg(test)]
                let budget = budget.max(self.next_point_budget.unwrap_or_default());
                let until = Instant::now() + budget;
                extend_batch(&mut p.batch, changes.point_barrier(STEP_ENTRIES, until)?);
                // Reread the union outside the gate, including any late
                // writers. A busy reopen must not spend this budget twice.
                if p.batch.entries > 0 && p.pass != PointPass::Initial {
                    p.inputs = PointInputs::read(&self.root, &p.batch);
                }
            }
            return Ok(());
        }
        let mut batch = changes.drain(STEP_ENTRIES)?;
        if batch.entries > 0 || batch.restart {
            #[cfg(target_os = "linux")]
            settle_batch(&mut batch, |limit, delay| {
                #[cfg(test)]
                if let Some(hook) = self.during_idle_settle.take() {
                    hook()?;
                }
                std::thread::sleep(delay);
                changes.drain(limit)
            })?;
            #[cfg(target_os = "macos")]
            if !batch.restart && !batch.caught_up && batch.entries < STEP_ENTRIES
                && (1..=point::PROOF_ROWS as usize).contains(&batch.keys.len())
            {
                // A callback can include both the sentinel and newer
                // bindings. Let a burst finish before competing with the
                // remaining writers, within one time and input budget.
                // A page already too large for a point update can start
                // checking its files while the marker is in flight.
                let until = Instant::now() + Duration::from_millis(60);
                loop {
                    let extra = changes.point_barrier(STEP_ENTRIES - batch.entries, until)?;
                    let more = !extra.keys.is_empty();
                    extend_batch(&mut batch, extra);
                    if !more || batch.restart || !batch.caught_up || batch.entries >= STEP_ENTRIES
                        || batch.keys.len() > point::PROOF_ROWS as usize || Instant::now() >= until
                    {
                        break;
                    }
                }
            }
            let mut pending = Prepared::new(batch, PointPass::Initial);
            pending.inputs = PointInputs::read(&self.root, &pending.batch);
            self.prepared = Some(pending);
        }
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn drain_prepared(&mut self, limit: usize) -> anyhow::Result<Prepared> {
        let changes = self.changes.as_mut().expect("active native feed");
        let Some(mut pending) = self.prepared.take() else {
            return Ok(Prepared::new(changes.drain(limit)?, PointPass::Initial));
        };
        let batch = &mut pending.batch;
        anyhow::ensure!(batch.entries <= limit, "Prepared change batch exceeded the step budget");
        if batch.entries < limit && !batch.restart {
            let extra = changes.drain(limit - batch.entries)?;
            // Even a duplicate hint requires a new observation. Keep its
            // original byte charge when discarding the speculative read.
            for key in &extra.keys {
                pending.inputs.rows.remove(&key.0);
            }
            extend_batch(batch, extra);
        }
        Ok(pending)
    }

    fn hints(
        &mut self,
        store: &Store,
        s: &Scan,
        stats: &mut Stats,
    ) -> anyhow::Result<(bool, bool)> {
        if self.changes.is_none() {
            return Ok((true, false));
        }
        let limit = STEP_ENTRIES - stats.entries;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let batch = self.drain_prepared(limit)?.batch;
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let batch = self.changes.as_mut().unwrap().drain(limit)?;
        stats.entries += batch.entries;
        if batch.restart {
            store.db.execute("UPDATE meta SET ready=0 WHERE id=1", [])?;
            store.db.execute("DELETE FROM scan WHERE id=1", [])?;
            self.reset_feed();
            self.next_census = CensusReason::FeedRestart;
            stats.feed_restart = batch.restart_reason;
            return Ok((false, true));
        }
        for key in batch.keys {
            store.db.execute(
                "INSERT OR IGNORE INTO dirty VALUES(?1,?2)",
                params![s.generation, key.0],
            )?;
        }
        Ok((batch.caught_up, false))
    }
    fn step(&mut self, mode: RepairMode) -> anyhow::Result<Stats> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.prepare_idle()?;
        #[cfg(target_os = "macos")]
        if self.storage == store::Index::Certified
            && self.prepared.as_ref().is_some_and(|p| p.needs_recheck(&self.membership))
        {
            return self.check_burst(false);
        }
        let store = match Store::open_for(
            &self.root, self.storage, false, #[cfg(unix)] self.census_pager.take(),
        ) {
            Ok(store) => store,
            // Keep any prepared batch and discovery progress while a
            // publisher holds the lease or a status reader recovers the WAL.
            Err(error) if error.is::<store::PublisherBusy>() || sqlite_busy(&error) => {
                return Ok(Stats {
                    #[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
                    publisher_busy: self.storage == store::Index::Certified
                        && self.covered_cut.is_some() && error.is::<store::PublisherBusy>(),
                    ..Stats::default()
                });
            }
            Err(error) => return Err(error),
        };
        store.verify()?;
        let skip_seeds = match mode {
            RepairMode::Reconcile { skip_seeds } => skip_seeds,
            RepairMode::AbandonedIntents => {
                // maintain_shared may have seen a live publisher between
                // reserve and settle. Only an intent that survives acquisition
                // of that same writer gate warrants a compatibility scan.
                let pending: bool = store.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM intents)", [], |row| row.get(0),
                )?;
                if !pending {
                    return Ok(Stats::default());
                }
                false
            }
        };
        // A Watch walk can pin the WAL across many clone slices. Check
        // before applying a prepared batch. A busy reader can finish
        // without dropping events or restarting a census at the hard limit.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.storage == store::Index::Certified && !store.wal_headroom()? && !store.checkpoint()? {
            return Ok(Stats { wal_busy: true, ..Stats::default() });
        }
        checked(store.root.ensure_listing_metadata_child("renames"))?;
        let active = store.active_cut()?;
        // A retained cut can still have a valid certificate after an in-place
        // rollback. The feed has only covered the cut it actually published.
        let coverage_mismatch = self
            .covered_cut
            .as_ref()
            .is_some_and(|covered| active.as_ref() != Some(covered));
        if self.deferred_rename.is_some() && !coverage_mismatch {
            let batch = self.changes.as_mut().unwrap().drain(STEP_ENTRIES)?;
            return self.control_step(&store, batch, CensusReason::FeedRestart);
        }
        // Initialize the separate directory before capturing the root's
        // membership stamp. Subsequent certificates only change that child.
        let coverage = store.coverage_directory()?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        point::reclaim(&store)?;
        let mut epoch: String = store
            .db
            .query_row("SELECT epoch FROM meta WHERE id=1", [], |r| r.get(0))?;
        let reset_coverage = coverage_mismatch || active.as_ref().is_some_and(|cut| !store.matches_certificate(cut));
        if reset_coverage {
            // An unverified base must never be cloned or re-certified using
            // events already consumed by a resident feed. Change the cursor
            // epoch before any generation number can be reused.
            epoch = uuid::Uuid::new_v4().to_string();
            let reset = store.db.unchecked_transaction()?;
            reset.execute(
                "UPDATE meta SET epoch=?1,generation=0,ready=0 WHERE id=1",
                [&epoch],
            )?;
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            {
                point::unbind(&store)?;
                reset.execute("DELETE FROM source_changes", [])?;
                reset.execute(
                    "UPDATE source_change_state SET floor=(SELECT revision FROM meta WHERE id=1) WHERE id=1",
                    [],
                )?;
            }
            reset.execute("DELETE FROM scan", [])?;
            reset.commit()?;
            self.next_census = CensusReason::Coverage;
        }
        // Even a reset that discards every prepared row consumes its
        // original raw input budget before discovery can start.
        #[allow(unused_mut)]
        let mut point_stats = Stats::default();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(prepared) = &self.prepared {
            point_stats.bytes = prepared.inputs.bytes;
        }
        let index = (epoch, store.object()?);
        if self.index.as_ref() != Some(&index) {
            if !reset_coverage && self.index.is_some() {
                self.next_census = CensusReason::IndexChanged;
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            store.discard_staged(&coverage)?;
            self.reset_feed();
            self.changes = match changes::Changes::new(&store.root.path) {
                Ok(changes) => changes,
                Err(error) => {
                    store.db.execute("UPDATE meta SET ready=0 WHERE id=1", [])?;
                    let gap = publisher_trace::Gap::mark(
                        &store.root.path,
                        self.storage,
                        publisher_trace::Phase::Repair,
                        Some(&error),
                    );
                    if self.storage == store::Index::Shared {
                        gap.record(&store.root.path, None);
                    }
                    return Err(error);
                }
            };
            if self.changes.is_some() {
                // A new native stream cannot certify changes from its gap.
                // Restart discovery, retaining only version-checked sources.
                store.db.execute_batch("BEGIN IMMEDIATE; UPDATE meta SET ready=0 WHERE id=1; DELETE FROM scan; COMMIT;")?;
            }
            self.index = Some(index);
        }
        // An idle feed does not copy snapshots. A pulse with unchanged
        // directory stamps does not enumerate bindings either.
        let pending_scan = scan(&store.db)?.is_some();
        let mut clone_reason = CloneReason::IdleCoverage;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let membership = self.membership.take();
        let idle = if !pending_scan && self.covered_cut.is_some() {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let mut candidate = self.drain_prepared(STEP_ENTRIES)?;
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let (mut batch, pass) = (candidate.batch, candidate.pass);
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            let batch = self.changes.as_mut().unwrap().drain(STEP_ENTRIES)?;
            #[cfg(target_os = "macos")]
            let continued = pass != PointPass::Initial;
            #[cfg(target_os = "macos")]
            let mut interrupted = false;
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let changes = self.changes.as_mut().unwrap();
            #[cfg(target_os = "macos")]
            if continued && !batch.restart && !batch.caught_up
                && batch.entries < STEP_ENTRIES && !batch.keys.is_empty()
            {
                let until = Instant::now() + Duration::from_millis(15);
                let extra = changes.point_barrier(STEP_ENTRIES - batch.entries, until)?;
                extend_batch(&mut batch, extra);
            }
            #[cfg(all(test, target_os = "linux"))]
            if let Some(hook) = self.after_idle_drain.take() {
                hook()?;
            }
            // An atomic replacement can land after an empty drain, before
            // the directory observation. Check for its queued event before
            // paying for a census or cloning the entire generation. Reuse
            // this observation below unless more events arrive.
            let current: Option<(bool, String, String)> = if batch.caught_up && batch.keys.is_empty() && !batch.restart {
                store.db.query_row(
                    "SELECT m.ready,g.dirs,g.gap FROM meta m JOIN generations g
                     ON g.generation=m.generation AND g.complete=1 WHERE m.id=1",
                    [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                ).optional()?
            } else {
                None
            };
            #[allow(unused_mut)]
            let mut observed = current.as_ref().and_then(|_| directories(&store).ok());
            #[cfg(target_os = "linux")]
            let raced = current.as_ref().is_some_and(|(ready, dirs, _)| {
                *ready && observed.as_ref().is_some_and(|now| now != dirs)
            });
            #[cfg(target_os = "linux")]
            if raced && store.index == store::Index::Certified && batch.entries < STEP_ENTRIES {
                let before = batch.entries;
                let extra = changes.drain(STEP_ENTRIES - before)?;
                extend_batch(&mut batch, extra);
                if batch.entries != before && batch.keys.is_empty() && batch.caught_up && !batch.restart {
                    observed = current.as_ref().and_then(|_| directories(&store).ok());
                }
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if !batch.keys.is_empty() && store.index == store::Index::Certified {
                candidate.batch = batch;
                #[cfg(target_os = "macos")]
                if candidate.needs_recheck(&membership) {
                    // The gate drain itself can deliver the first keys or
                    // push a page over the point limit. Recheck outside it.
                    drop(store);
                    self.prepared = Some(candidate);
                    self.membership = membership;
                    return self.check_burst(true);
                }
                // Leave headroom for canonical publishers on Darwin, where
                // the post-staging marker itself needs a delivery interval.
                let budget = Duration::from_millis(if cfg!(target_os = "macos") { 32 } else { 50 });
                #[cfg(test)]
                let budget = self.next_point_budget.take().unwrap_or(budget);
                let until = Instant::now() + budget;
                // A late event invalidates the staged certificate. Roll back
                // and re-read the entire union, sharing one time, raw input
                // and native event budget across at most three attempts.
                for _ in 0..3 {
                    let entries = candidate.batch.entries;
                    match try_point(
                        &store, &coverage, changes, &mut candidate, &mut point_stats, &mut self.point_proof,
                        #[cfg(test)]
                        &mut self.before_point_commit,
                        until,
                    )? {
                        PointResult::Unchanged => return Ok(point_stats),
                        PointResult::AwaitReceipt(path) => {
                            // The tmux client can return after its child sent
                            // SessionStart. The receipt is outside the binding
                            // feed. Yield the gate and keep no staged inputs.
                            drop(store);
                            point_stats.entries = candidate.batch.entries;
                            candidate.batch.entries = 0;
                            candidate.batch.caught_up = false;
                            wait_for_receipt(&mut candidate.batch,
                                || matches!(path.try_exists(), Ok(false)),
                                |limit, timeout| {
                                    #[cfg(target_os = "linux")]
                                    let ready = changes.wait_for_activity(timeout.as_millis() as i32);
                                    #[cfg(target_os = "macos")]
                                    let ready = changes.receipt_wait_interrupted(timeout);
                                    ready.then(|| changes.drain(limit)).transpose()
                                },
                            )?;
                            self.prepared = Some(Prepared::new(candidate.batch, PointPass::AfterReceiptWait));
                            point_stats.continuing = true;
                            return Ok(point_stats);
                        }
                        PointResult::AwaitLaunch => {
                            // A new launch can write the same binding several
                            // times before the first native session event.
                            // Yield the gate for one bounded wait. Redrain
                            // and revalidate under normal admission.
                            drop(store);
                            point_stats.entries = candidate.batch.entries;
                            candidate.batch.entries = 0;
                            candidate.batch.caught_up = false;
                            let next = Prepared::new(candidate.batch, PointPass::AfterLaunchWait);
                            #[cfg(target_os = "linux")]
                            let next = {
                                let mut next = next;
                                wait_for_launch_change(&self.root, &mut next, |limit, millis| {
                                    changes.wait_for_activity(millis);
                                    changes.drain(limit)
                                })?;
                                next
                            };
                            #[cfg(target_os = "macos")]
                            changes.wait_for_activity();
                            self.prepared = Some(next);
                            point_stats.continuing = true;
                            return Ok(point_stats);
                        }
                        PointResult::Published => {
                            self.covered_cut = point_stats.published_cut.clone();
                            return Ok(point_stats);
                        }
                        #[cfg(target_os = "macos")]
                        PointResult::Interrupted(reason) => {
                            clone_reason = reason;
                            interrupted = true;
                            break;
                        }
                        PointResult::Rejected(reason) => clone_reason = reason,
                    }
                    if candidate.batch.entries == entries || candidate.batch.restart || !candidate.batch.caught_up
                        || Instant::now() >= until || watch::WatchIndexDisabled::observed(&self.root)
                    {
                        break;
                    }
                }
                batch = candidate.batch;
            }
            if store.index == store::Index::Certified && watch::WatchIndexDisabled::observed(&self.root) {
                return Ok(point_stats);
            }
            if batch.restart {
                let reason = if clone_reason == CloneReason::Settlement {
                    CensusReason::Settlement
                } else {
                    CensusReason::FeedRestart
                };
                return self.control_step(&store, batch, reason);
            }
            let idle_cut = batch.caught_up
                && batch.keys.is_empty()
                && (self.storage == store::Index::Shared
                    || store.active_cut()?.is_some_and(|cut| store.covers(&cut)));
            // A settled replacement can be visible before the first
            // native key. Give it the same single continuation. Never
            // clone an empty set across a persistent coverage mismatch.
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let missing_keys = cfg!(target_os = "macos") && !idle_cut && batch.keys.is_empty()
                && store.index == store::Index::Certified;
            #[cfg(target_os = "macos")]
            if continued && missing_keys {
                batch.restart = true;
                return self.control_step(&store, batch, CensusReason::MissingKeys);
            }
            // One burst can exceed a raw event page even for a handful of
            // bindings. Carry candidate keys across a yield. A Mac marker
            // timeout may also retain a synced file, never staged rows.
            // The next slice must reacquire the gate, drain the same feed
            // through its barrier and validate the full union from scratch.
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let next_pass = match pass {
                PointPass::Initial if missing_keys || (!batch.caught_up && !batch.keys.is_empty()) => {
                    Some(PointPass::Redrain)
                }
                // A proven writer interval can be invalidated while the
                // certificate is staged. Only this race gets a final pass.
                // A second settlement mismatch still requires a census.
                #[cfg(target_os = "macos")]
                PointPass::Redrain | PointPass::AfterLaunchWait if interrupted => Some(PointPass::Restage),
                _ => None,
            };
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if let Some(pass) = next_pass.filter(|_| {
                batch.keys.len() <= point::PROOF_ROWS as usize && store.index == store::Index::Certified
            }) {
                point_stats.entries = batch.entries;
                point_stats.continuing = true;
                batch.entries = 0;
                #[cfg(target_os = "macos")]
                if let (true, Some(MembershipCheck::Verified { idle, .. })) =
                    (missing_keys && !batch.caught_up, &membership)
                {
                    // The marker for a pinned roster can outlive the first
                    // drain. Keep the check for the single redrain, still
                    // subject to the same cut, stamps and coverage below.
                    drop(store);
                    changes.wait_for_membership_marker(idle.as_ref());
                    self.membership = membership;
                } else if batch.keys.len() > 1 {
                    // A second wave of hooks can still be writing. Let
                    // them reserve their bindings before the next drain.
                    // Wait only on this yield, never on a busy reopen.
                    drop(store);
                    changes.finish_burst(clone_reason == CloneReason::StageBarrier);
                }
                candidate.batch = batch;
                candidate.pass = pass;
                candidate.inputs = PointInputs::default();
                #[cfg(target_os = "macos")]
                if clone_reason != CloneReason::StageBarrier {
                    candidate.synced = None;
                }
                self.prepared = Some(candidate);
                return Ok(point_stats);
            }
            if let (true, Some((true, dirs, gap))) = (idle_cut, current.as_ref()) {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if let Some(new) = observed.as_ref().filter(|new| {
                    if *new == dirs || store.index != store::Index::Certified {
                        return false;
                    }
                    // First use can create several cache directories in the
                    // legacy binding root while the writer is released. If
                    // only that same root changed again, discard the stale
                    // check and allow one fresh roster and native drain.
                    if candidate.first_root_check.as_ref().is_some_and(|first| {
                        first != *new && same_namespace_except(first, new, "").unwrap_or(false)
                    }) {
                        return true;
                    }
                    membership.is_none()
                }) {
                    drop(store);
                    #[cfg(test)]
                    if let Some(hook) = self.before_membership.take() {
                        hook()?;
                    }
                    let cut = self.covered_cut.as_ref().expect("idle publication");
                    self.membership = Some(MembershipCheck::read(&self.root, cut, dirs, new)
                        .unwrap_or(MembershipCheck::Unverified));
                    // Reacquire through the normal admission path. A new
                    // binding, control or lost event wins over this result.
                    point_stats.entries = batch.entries;
                    point_stats.continuing = true;
                    batch.entries = 0;
                    batch.caught_up = false;
                    self.prepared = Some(Prepared {
                        first_root_check: (membership.is_none() && same_namespace_except(dirs, new, "").unwrap_or(false))
                            .then(|| new.clone()),
                        ..Prepared::new(batch, pass)
                    });
                    return Ok(point_stats);
                }
                clone_reason = CloneReason::Membership;
                if let Some(observed) = observed.filter(|observed| {
                    // The resident publisher can finish a bounded large roster
                    // while foreground readers retain their shorter deadline.
                    #[cfg(any(target_os = "linux", target_os = "macos"))]
                    let matches = observed == dirs || membership.as_ref()
                        .is_some_and(|check| check.matches(self.covered_cut.as_ref(), dirs, observed));
                    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                    let matches = recorded_membership_matches(&store, dirs, observed, Membership::Worker)
                        .unwrap_or(false);
                    if !matches {
                        return false;
                    }
                    if gap_stamp(&store).ok().as_ref() != Some(gap) {
                        clone_reason = CloneReason::Gap;
                        return false;
                    }
                    clone_reason = CloneReason::IdleCoverage;
                    observed == dirs || self.covered_cut.as_ref().is_some_and(|cut| store.covers(cut))
                }) {
                    // Retain the certified cut after metadata-only changes.
                    // Updating its directory witness keeps the idle path cheap.
                    if observed != *dirs {
                        store.db.execute(
                            "UPDATE generations SET dirs=?1 WHERE complete=1 AND generation=(SELECT generation FROM meta WHERE id=1)",
                            [observed],
                        )?;
                    }
                    return Ok(Stats {
                        entries: batch.entries,
                        done: true,
                        complete: true,
                        ..Stats::default()
                    });
                }
            }
            // The marker can precede a legacy addition that invalidated
            // the pinned roster. Without a key a clone would simply copy
            // every old row and attach the new directory stamp to it.
            #[cfg(target_os = "macos")]
            if idle_cut && self.storage == store::Index::Certified
                && clone_reason == CloneReason::Membership
            {
                batch.restart = true;
                return self.control_step(&store, batch, CensusReason::MissingKeys);
            }
            Some(batch)
        } else {
            None
        };
        self.keep_census_wal(&store);
        #[cfg(unix)]
        let before = store.census_files();
        #[cfg(target_os = "macos")]
        let mut awaiting_delivery = false;
        store.db.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| -> anyhow::Result<Stats> {
            let until = Instant::now() + Duration::from_millis(50);
            collect(&store, until)?;
            let mut s = match scan(&store.db)? {
                Some(s) => s,
                None => {
                    let base = self.covered_cut.as_ref().map_or(0, |cut| cut.generation);
                    // Only returned after COMMIT. A retry or resumed slice
                    // never accounts for the same scan a second time.
                    point_stats.started = Some(if base == 0 {
                        Started::Census(self.next_census)
                    } else {
                        Started::Clone(clone_reason)
                    });
                    begin(&store, base)?
                }
            };
            let mut stats = point_stats;
            if let Some(batch) = idle {
                stats.entries += batch.entries;
                for key in batch.keys {
                    store.db.execute(
                        "INSERT OR IGNORE INTO dirty VALUES(?1,?2)",
                        params![s.generation, key.0],
                    )?;
                }
            }
            let (_, restart) = self.hints(&store, &s, &mut stats)?;
            if restart {
                return Ok(stats);
            }
            let writers = if skip_seeds {
                WriterSeeds(std::cell::OnceCell::from(None))
            } else {
                WriterSeeds::default()
            };
            while stats.entries < STEP_ENTRIES && stats.rows < STEP_ROWS && Instant::now() < until {
                match s.phase {
                    0 => {
                        if s.folder as usize >= storage::BINDING_DIRS.len() + CONTROL_DIRS.len() {
                            s.phase = 1;
                            s.after.clear();
                            self.iterator = None;
                            continue;
                        }
                        let folder = storage::BINDING_DIRS
                            .into_iter()
                            .chain(CONTROL_DIRS)
                            .nth(s.folder as usize)
                            .unwrap();
                        if self.iterator.as_ref().is_none_or(|(generation, index, _)| {
                            *generation != s.generation || *index != s.folder
                        }) {
                            let path = store.root.path.join(folder);
                            match fs::read_dir(&path) {
                                Ok(iter) => self.iterator = Some((s.generation, s.folder, iter)),
                                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                                    s.folder += 1;
                                    continue;
                                }
                                Err(e) => return Err(e.into()),
                            }
                        }
                        let entry = self.iterator.as_mut().unwrap().2.next();
                        stats.entries += 1;
                        match entry {
                            Some(Ok(entry)) => {
                                if folder == "renames"
                                    && entry.path().extension().is_some_and(|v| v == "json")
                                {
                                    s.problems += 1;
                                }
                                if let Some(key) = Key::at(&store.root.path, &entry.path()) {
                                    store.db.prepare_cached("INSERT OR IGNORE INTO queue(generation,source) VALUES(?1,?2)")?
                                        .execute(params![s.generation, key.0])?;
                                }
                            }
                            Some(Err(e)) => return Err(e.into()),
                            None => {
                                s.folder += 1;
                                self.iterator = None;
                            }
                        }
                    }
                    1 => {
                        let names = keys(
                            &store,
                            "SELECT DISTINCT source FROM intents WHERE ?1>=0 AND source>?2 ORDER BY source LIMIT 128",
                            s.generation,
                            &s.after,
                        )?;
                        if names.is_empty() {
                            s.phase = 2;
                            s.after.clear();
                            continue;
                        }
                        for name in names {
                            if stats.entries == STEP_ENTRIES || Instant::now() >= until {
                                break;
                            }
                            store.db.execute(
                                "INSERT OR IGNORE INTO queue VALUES(?1,?2)",
                                params![s.generation, name],
                            )?;
                            s.after = name;
                            stats.entries += 1;
                        }
                    }
                    2 => {
                        let names = keys(
                            &store,
                            "SELECT source FROM queue WHERE generation=?1 AND source>?2 ORDER BY source LIMIT 128",
                            s.generation, &s.after,
                        )?;
                        if names.is_empty() {
                            self.decoders = decode::Pool::default();
                            s.phase += 1;
                            s.after.clear();
                            continue;
                        }
                        if !project_queue(
                            &store, &mut s, names, &mut stats, &writers, &mut self.decoders, until,
                        )? {
                            save(&store, &s)?;
                            return Ok(stats);
                        }
                    }
                    3 => {
                        // Limit the sources examined, including matching ones.
                        // Filtering with NOT EXISTS before LIMIT could scan
                        // the whole catalogue in one slice.
                        let names = store.db.prepare_cached(
                            "SELECT s.source, EXISTS(SELECT 1 FROM queue q
                               WHERE q.generation=?1 AND q.source=s.source)
                             FROM sources s WHERE s.source>?2 ORDER BY s.source LIMIT 128",
                        )?.query_map(params![s.generation, s.after], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
                        })?.collect::<rusqlite::Result<Vec<_>>>()?;
                        if names.is_empty() {
                            s.phase += 1;
                            s.after.clear();
                            continue;
                        }
                        for (name, visited) in names {
                            if stats.entries == STEP_ENTRIES
                                || stats.rows == STEP_ROWS
                                || Instant::now() >= until
                            {
                                break;
                            }
                            if visited {
                                s.after = name;
                                stats.entries += 1;
                                continue;
                            }
                            let key = Key(name.clone());
                            let item = observe(&store, &key, &mut stats, None);
                            if !project(&store, &mut s, &key, &mut stats, item)? {
                                save(&store, &s)?;
                                return Ok(stats);
                            }
                            s.after = name;
                            stats.entries += 1;
                        }
                    }
                    5 => {
                        let names = keys(
                            &store,
                            "SELECT source FROM dirty WHERE generation=?1 AND source>?2 ORDER BY source LIMIT 128",
                            s.generation,
                            "",
                        )?;
                        if names.is_empty() {
                            s.phase = 4;
                            continue;
                        }
                        for name in names {
                            if stats.entries == STEP_ENTRIES
                                || stats.rows == STEP_ROWS
                                || Instant::now() >= until
                            {
                                break;
                            }
                            let key = Key(name.clone());
                            let item = observe(&store, &key, &mut stats, None);
                            if !project(&store, &mut s, &key, &mut stats, item)? {
                                save(&store, &s)?;
                                return Ok(stats);
                            }
                            store.db.execute(
                                "DELETE FROM dirty WHERE generation=?1 AND source=?2",
                                params![s.generation, name],
                            )?;
                            stats.entries += 1;
                        }
                    }
                    6 => {
                        let mut statement=store.db.prepare_cached("SELECT substr(source,1,257),CASE WHEN length(CAST(seed AS BLOB))<=262144 THEN seed ELSE NULL END,substr(stamp,1,1025) FROM snapshots WHERE generation=?1 AND source>?2 ORDER BY source LIMIT 128")?;
                        let mut query = statement.query(params![s.base, s.after])?;
                        let mut found = false;
                        let mut bytes = 0;
                        while let Some(row) = query.next()? {
                            if stats.entries == STEP_ENTRIES
                                || stats.rows == STEP_ROWS
                                || Instant::now() >= until
                            {
                                break;
                            }
                            let (source, seed, stamp): (String, String, String) =
                                (row.get(0)?, row.get(1)?, row.get(2)?);
                            anyhow::ensure!(
                                source.len() <= 256
                                    && seed.len() <= model::SEED_BYTES
                                    && stamp.len() <= 1024,
                                "Invalid display snapshot clone"
                            );
                            // The clone may span several queries in this one
                            // step. Exhaustion retains this exact phase/cursor;
                            // it never means the base snapshot ended.
                            if seed.len() > (512 << 10) - stats.seed_bytes {
                                save(&store, &s)?;
                                return Ok(stats);
                            }
                            if bytes + source.len() + seed.len() + stamp.len() > 512 << 10 {
                                break;
                            }
                            found = true;
                            bytes += source.len() + seed.len() + stamp.len();
                            stats.seed_bytes += seed.len();
                            Seed::decode(&Key(source.clone()), &seed)?;
                            store.db.execute("INSERT INTO snapshots(generation,source,seed,stamp) VALUES(?1,?2,?3,?4)",params![s.generation,source,seed,stamp])?;
                            s.after = source;
                            stats.entries += 1;
                            stats.rows += 1;
                            stats.cloned_rows += 1;
                        }
                        if !found && stats.rows < STEP_ROWS && Instant::now() < until {
                            s.phase = 5;
                            s.after.clear();
                        }
                    }
                    4 => {
                        let native = self.changes.is_some();
                        let (caught_up, restart) = self.hints(&store, &s, &mut stats)?;
                        if restart {
                            return Ok(stats);
                        }
                        let dirty: bool = store.db.query_row(
                            "SELECT EXISTS(SELECT 1 FROM dirty WHERE generation=?1)",
                            [s.generation],
                            |r| r.get(0),
                        )?;
                        if dirty {
                            s.phase = 5;
                            continue;
                        }
                        if !caught_up {
                            #[cfg(target_os = "macos")]
                            { awaiting_delivery = true; }
                            break;
                        }
                        let dirs = directories(&store)?;
                        let gap = gap_stamp(&store)?;
                        let (caught_up, restart) = self.hints(&store, &s, &mut stats)?;
                        if restart {
                            return Ok(stats);
                        }
                        let dirty: bool = store.db.query_row(
                            "SELECT EXISTS(SELECT 1 FROM dirty WHERE generation=?1)",
                            [s.generation],
                            |r| r.get(0),
                        )?;
                        if dirty {
                            s.phase = 5;
                            continue;
                        }
                        if !caught_up || directories(&store)? != dirs || gap_stamp(&store)? != gap {
                            #[cfg(target_os = "macos")]
                            { awaiting_delivery = !caught_up; }
                            break;
                        }
                        #[cfg(target_os = "macos")]
                        if store.index == store::Index::Certified
                            && self.changes.as_mut().is_some_and(|feed| !feed.covers_directories(&dirs))
                        {
                            break;
                        }
                        let writes: i64 =
                            store
                                .db
                                .query_row("SELECT writes FROM meta WHERE id=1", [], |r| {
                                    r.get(0)
                                })?;
                        let pending: bool = store.db.query_row(
                            "SELECT EXISTS(SELECT 1 FROM intents)",
                            [],
                            |r| r.get(0),
                        )?;
                        let issues: bool = store.db.query_row(
                            "SELECT EXISTS(SELECT 1 FROM sources WHERE issue IS NOT NULL)",
                            [],
                            |r| r.get(0),
                        )?;
                        let canonical = store.publication_fence()?;
                        stats.complete = s.problems == 0
                            && !issues
                            && !pending
                            && canonical.as_ref().is_none_or(|position| !position.state.pending)
                            && (native || (writes == s.writes && dirs == s.dirs && gap == s.gap));
                        store.db.execute(
                            "UPDATE generations SET complete=?2,dirs=?3,gap=?4,high_water=(SELECT revision FROM meta WHERE id=1) WHERE generation=?1",
                            params![s.generation, i64::from(stats.complete), dirs, gap],
                        )?;
                        if stats.complete {
                            let previous = store.active_cut()?;
                            store.db.execute(
                                "UPDATE meta SET generation=?1,ready=1 WHERE id=1",
                                [s.generation],
                            )?;
                            // Under the publisher gate, certify before COMMIT.
                            // Certified publication stages into a spare slot.
                            stats.published_cut = Some(store.certify(
                                &coverage, canonical, previous.as_ref(), None,
                                #[cfg(target_os = "macos")]
                                None,
                            )?);
                        }
                        store.db.execute("DELETE FROM scan WHERE id=1", [])?;
                        stats.done = true;
                        break;
                    }
                    _ => anyhow::bail!("Unknown display repair phase"),
                }
            }
            if !stats.done {
                save(&store, &s)?;
            }
            store.verify()?;
            Ok(stats)
        })();
        match result {
            Ok(stats) => {
                store
                    .db
                    .execute_batch("COMMIT")
                    .context("Display repair COMMIT failed")?;
                if stats.done {
                    self.census_reader = None;
                    #[cfg(any(target_os = "linux", target_os = "macos"))]
                    { self.point_proof = None; }
                    self.covered_cut = stats.published_cut.clone().filter(|_| self.changes.is_some());
                    if !stats.complete {
                        self.next_census = CensusReason::Incomplete;
                    }
                }
                #[cfg(unix)]
                if !stats.done && stats.entries != 0 && self.census_reader.is_some() {
                    self.census_pager = before.and_then(|files| store.park_census(&files));
                } else {
                    drop(store);
                }
                #[cfg(target_os = "macos")]
                if awaiting_delivery {
                    // The marker is the only remaining work. Avoid repeatedly
                    // reopening the database while the native queue is empty.
                    if let Some(changes) = &self.changes {
                        changes.wait_for_scan_delivery();
                    }
                }
                Ok(stats)
            }
            Err(error) => {
                let _ = store.db.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }
}
enum RepairMode {
    Reconcile { skip_seeds: bool },
    AbandonedIntents,
}

pub(super) fn settle_abandoned(
    root: &Path,
    state: &mut Option<Background>,
) -> anyhow::Result<Stats> {
    background(root, store::Index::Shared, state, RepairMode::AbandonedIntents)
}

#[cfg(any(test, not(any(target_os = "linux", target_os = "macos"))))]
pub(in crate::state) fn background_at(
    root: &Path,
    state: &mut Option<Background>,
) -> anyhow::Result<Stats> {
    background_for(root, store::Index::Shared, state)
}

#[cfg(any(test, not(any(target_os = "linux", target_os = "macos"))))]
pub(super) fn background_for(
    root: &Path,
    storage: store::Index,
    state: &mut Option<Background>,
) -> anyhow::Result<Stats> {
    background_with_hint(root, storage, state, false)
}

pub(super) fn background_with_hint(
    root: &Path,
    storage: store::Index,
    state: &mut Option<Background>,
    skip_seeds: bool,
) -> anyhow::Result<Stats> {
    background(root, storage, state, RepairMode::Reconcile { skip_seeds })
}

fn background(
    root: &Path,
    storage: store::Index,
    state: &mut Option<Background>,
    mode: RepairMode,
) -> anyhow::Result<Stats> {
    if !enabled(root) {
        *state = None;
        return Ok(Stats::default());
    }
    let canonical = crate::platform::canonical(root)?;
    if state.as_ref().is_none_or(|work| work.root != canonical || work.storage != storage) {
        *state = Some(Background {
            root: canonical,
            storage,
            index: None,
            iterator: None,
            changes: None,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            prepared: None,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            membership: None,
            covered_cut: None,
            next_census: CensusReason::StreamStart,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            point_proof: None,
            deferred_rename: None,
            decoders: decode::Pool::default(),
            #[cfg(unix)]
            census_pager: None,
            census_reader: None,
            #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
            before_point_commit: None,
            #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
            next_point_budget: None,
            #[cfg(all(test, target_os = "linux"))]
            after_idle_drain: None,
            #[cfg(all(test, target_os = "linux"))]
            during_idle_settle: None,
            #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
            before_membership: None,
        });
    }
    let mut result = state.as_mut().unwrap().step(mode);
    if let Err(error) = &result {
        let selected = state.as_ref().unwrap().root.clone();
        // An unexpected step may already have consumed native events. Discard
        // before fallible recovery too: callers other than worker::entry retain
        // their slot on Err. Only typed open contention preserves a prepared batch.
        *state = None;
        if Store::recover(&selected, storage, error)? {
            result = Ok(Stats::default());
        }
    }
    if result.is_err() || (result.as_ref().is_ok_and(|s| s.done) && !changes::qualified()) {
        *state = None;
    }
    result
}
