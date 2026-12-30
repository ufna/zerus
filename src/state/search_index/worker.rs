//! A search starts one private, finite catch-up owner. Its bounded slices resume
//! persisted queue/cursors; no session action or canonical write uses this cache.
use super::*;
use fs2::FileExt;

fn guard(state: &Path, name: &str) -> Result<Option<storage::Guard>> {
    let root = super::super::repositories::directory::Directory::open(state)?;
    let directory = root.ensure_child("content-search-v1")?;
    let file = directory.open_private_lock(name)?;
    match file.try_lock_exclusive() {
        Ok(()) => Ok(Some(storage::Guard::held(file))),
        Err(error) if crate::platform::lock_contended(&error) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

// A persisted "running" report alone survives a crash. Only a contended
// worker lock proves current work. Return aggregates, never paths or errors.
pub(super) fn status(state: &Path, store: &Store, status: &Value, requested: bool) -> Result<Value> {
    let report = labels::read_file(&state.join("content-search-v1/worker.json"), 4096)
        .ok().flatten().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .unwrap_or_default();
    // Avoid racing a newly spawned owner for its first lock.
    let running = !requested && report["state"] == "running" && guard(state, "worker.lock")?.is_none();
    let catalog = &status["catalog"];
    let pending = catalog["pending_paths"].as_u64().unwrap_or(0);
    let outstanding = pending > 0 || catalog["decoder_pending"] == true
        || catalog["replay_pending"] == true || catalog["fts_migration_pending"] == true;
    let phase = if running { "running" }
        else if requested { "starting" }
        else if report["state"] == "unavailable" { "unavailable" }
        else if outstanding || report["state"] == "pending" || report["state"] == "running" { "paused" }
        else { "complete" };
    let started = report["started"].as_f64().filter(|n| *n > 0.);
    let end = if running && report["state"] == "running" { Some(now()) } else { report["finished"].as_f64() };
    let elapsed = started.zip(end).map(|(a,b)| (b - a).max(0.) as u64);
    // Only estimate when the whole remaining queue fits this bounded probe
    // and every path already has a known cursor. Never stat history files.
    let remaining: Option<u64> = if (1..=500).contains(&pending) {
        store.index.connection().query_row(
            "WITH batch AS (SELECT source FROM catalog_queue INDEXED BY catalog_pending
                WHERE done=0 ORDER BY id LIMIT 501),
            files AS (SELECT json_extract(cursor,'$.stamp.len') AS total,
                json_extract(cursor,'$.offset') AS consumed
                FROM batch LEFT JOIN input_cursors USING(source) WHERE length(CAST(cursor AS BLOB)) <= 65536)
            SELECT CASE WHEN count(total)=?1 AND count(consumed)=?1
                THEN sum(max(0,total-consumed)) END FROM files",
            [pending], |row| row.get(0)).ok().flatten()
    } else { None };
    Ok(json!({"state":phase,"started":started,"elapsed_seconds":elapsed,
        "remaining_bytes":remaining,"pass_seconds":PASS_SECONDS}))
}

const PASS_SECONDS: u64 = 120;

#[cfg(test)]
pub(in crate::state) fn request(_: &Path) -> bool { false }
#[cfg(not(test))]
pub(in crate::state) fn request(state: &Path) -> bool {
    use std::process::{Command, Stdio};
    (|| -> Result<bool> {
        let state = crate::platform::canonical(state).map_err(|e| e.to_string())?;
        let Some(_launch) = guard(&state, "launch.lock")? else {
            // A launch reservation alone does not establish a running worker.
            return Ok(false);
        };
        let Some(probe) = guard(&state, "worker.lock")? else {
            return Ok(true);
        };
        let attempt = state.join("content-search-v1/worker-attempt.json");
        let at = labels::read_file(&attempt, 4096)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
            .and_then(|value| value["at"].as_f64())
            .unwrap_or(0.);
        if (0.0..1.0).contains(&(now() - at)) {
            return Ok(false);
        }
        atomic(&attempt, &json!({"at":now()}).to_string())?;
        let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        for (key, _) in
            std::env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("HGS_"))
        {
            command.env_remove(key);
        }
        // An isolated Windows test can run __state without installing a
        // session host. Retain only its verified opt-in for this same state.
        // The child's normal session gate checks isolation again.
        #[cfg(windows)]
        if crate::host::gate::unstaged_allowed(&state) {
            command.env(crate::host::gate::ALLOW_UNSTAGED, "1");
        }
        command
            .args(["__state", "content-search-worker"])
            .env("HGS_STATE_DIR", &state)
            .current_dir(&state)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        drop(probe);
        let mut child = crate::platform::spawn_detached(&mut command).map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(true)
    })().unwrap_or(false)
}

pub(in crate::state) fn run() -> Result<i32> {
    // This dedicated CLI process creates locks and SQLite sidecars as well
    // as the index. Elevated Windows tokens may default to Administrators.
    #[cfg(windows)]
    crate::host::token::private_creation::prepare()
        .map_err(|_| "Search index creation owner unavailable")?;
    let state = crate::platform::canonical(root()).map_err(|e| e.to_string())?;
    let original = super::super::repositories::directory::Directory::open(&state)?;
    let Some(_owner) = guard(&state, "worker.lock")? else {
        return Ok(0);
    };
    let directory = original.child("content-search-v1")?;
    let started = now();
    directory.replace_file(
        "worker.json",
        &serde_json::to_vec(&json!({"pid":std::process::id(),"started":started,"state":"running"}))
            .map_err(|e| e.to_string())?,
    )?;
    let result = workload(&state, &original, lower_own_priority);
    original.verify()?;
    let (phase, error) = match &result {
        Ok(true) => ("complete", String::new()),
        Ok(false) => ("pending", String::new()),
        Err(error) => ("unavailable", error.chars().take(512).collect()),
    };
    directory.replace_file("worker.json", &serde_json::to_vec(&json!({"pid":std::process::id(),"started":started,"finished":now(),"state":phase,"error":error})).map_err(|e|e.to_string())?)?;
    result.map(|_| 0)
}

fn workload(
    state: &Path,
    original: &super::super::repositories::directory::Directory,
    lower_priority: fn(),
) -> Result<bool> {
    let launched = Instant::now();
    let mut store = None;
    let mut schedule = Schedule::default();
    let cancel = AtomicBool::new(false);
    let until = launched + Duration::from_secs(PASS_SECONDS);
    let mut background = false;
    for slice in 0..8192 {
        if Instant::now() >= until {
            return Ok(false);
        }
        original.verify()?;
        if store.is_none() {
            match Store::open(&state.join("content-search-v1")) {
                Ok(opened) => {
                    // Dirty page spills take an exclusive lock before commit.
                    // Give just the single writer more room to batch postings.
                    let db = opened.index.connection();
                    db.busy_timeout(Duration::from_millis(50)).map_err(|e| e.to_string())?;
                    db.execute_batch("PRAGMA cache_size=-16384").map_err(|e| e.to_string())?;
                    store = Some(opened);
                }
                Err(error) if contention(&error) => {
                    std::thread::sleep(Duration::from_millis(25));
                    continue;
                }
                Err(error) => return Err(error),
            }
        }
        let slice_started = Instant::now();
        let attempt = (|| -> Result<Value> {
            let current = store.as_mut().ok_or("Search worker lost its store")?;
            if !background && !preparation_priority(&current.catalog_status()?, launched.elapsed())
            {
                lower_priority();
                background = true;
            }
            // Keep fresh inventory and ingestion moving during a long
            // conversion. A migration commit also releases old tree pages.
            if slice % 32 != 31 && background {
                match current.index.migrate_page() {
                    Ok(true) => return Ok(json!({"discovery":"pending"})),
                    Ok(false) => {}
                    Err(error) => {
                        if matches!(error.downcast_ref::<rusqlite::Error>(),
                            Some(rusqlite::Error::SqliteFailure(code,_)) if code.code==rusqlite::ErrorCode::DiskFull)
                            && current.index.reclaim_if_needed().map_err(|e| e.to_string())?
                        {
                            return Ok(json!({"discovery":"pending"}));
                        }
                        return Err(error.to_string());
                    }
                }
            }
            if current.index.reclaim_if_needed().map_err(|e| e.to_string())? {
                // Commit only one bounded eviction batch per slice, outside
                // the source transaction that might need the freed pages.
                return Ok(json!({"discovery":"pending"}));
            }
            schedule.step(current, state, &cancel)?;
            let mut status = current.catalog_status()?;
            if current.index.migration_pending().map_err(|e| e.to_string())? {
                status["discovery"] = json!("pending");
            }
            Ok(status)
        })();
        let status = match attempt {
            Ok(status) => status,
            Err(error) if error == catalog::DISCOVERY_BUSY => {
                // A foreground slice still owns its iterator. No worker
                // cursor advanced. Keep this connection and the same deadline.
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(error) if contention(&error) => {
                // A failed census commit may have advanced its native iterator.
                // Drop it and reopen from incomplete coverage; never skip paths
                // or abandon the campaign because a foreground reader overlapped.
                store = None;
                schedule = Schedule::default();
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(error) => return Err(error),
        };
        if status["discovery"] == "complete"
            && status["replay_pending"] != true
            && status["pending_paths"] == 0
            && status["decoder_pending"] != true
        {
            return Ok(true);
        }
        // Yield only after the page transaction has released its locks.
        let delay = page_delay(&status, schedule.deferred(), slice_started.elapsed());
        std::thread::sleep(delay.min(until.saturating_duration_since(Instant::now())));
    }
    Ok(false)
}

fn bulk_history(catalog: &Value) -> bool {
    catalog["queued_paths"].as_u64().unwrap_or(0) > 500
        && catalog["pending_paths"].as_u64().unwrap_or(0) > 0
}

fn page_delay(status: &Value, deferred: bool, elapsed: Duration) -> Duration {
    let minimum = Duration::from_millis(1);
    if deferred && status["decoder_pending"] == false {
        if status["pending_paths"] == 0 {
            // Avoid polling a stale, otherwise drained queue every millisecond.
            return Duration::from_millis(25);
        }
        if bulk_history(status) {
            // Low process priority alone does not limit sustained disk writes.
            // Aim for one third duty during backfill, with a bound for slow I/O.
            return elapsed
                .saturating_mul(2)
                .clamp(minimum, Duration::from_millis(80));
        }
    }
    minimum
}

fn contention(error: &str) -> bool {
    matches!(
        error,
        "database is locked" | "database table is locked" | "database is busy"
    )
}

fn preparation_priority(catalog: &Value, elapsed: Duration) -> bool {
    // A waiting small search needs its headers promptly under CPU load. Bulk
    // work and history use idle priority; the initial window is finite even
    // when a missing/unreadable source never becomes ready.
    elapsed < Duration::from_secs(2)
        && catalog["queued_paths"]
            .as_u64()
            .is_some_and(|count| count <= 500)
        && (catalog["discovery"] != "complete" || catalog["decoder_pending"] == true)
}

/// An atomic replacement changes the parent directory stamp. Repeating the
/// entire census for every such write can starve the history queue forever.
/// Finish a walk and prepare all its headers first, then give already queued
/// sources a bounded interval between walks. This timer grants no coverage.
#[derive(Default)]
struct Schedule {
    refresh: Option<Instant>,
}

impl Schedule {
    fn deferred(&self) -> bool {
        self.refresh.is_some_and(|at| Instant::now() < at)
    }

    fn step(
        &mut self,
        store: &mut Store,
        state: &Path,
        cancel: &AtomicBool,
    ) -> Result<DiscoveryProgress> {
        let discovery = if self.deferred() {
            DiscoveryProgress::default()
        } else {
            let progress = store.discover_for_worker(state, cancel)?;
            self.refresh = if progress.exhausted {
                // Root timestamps also change for unrelated journal traffic.
                // Coalesce new walks while a large queue is being ingested.
                // Never use the delay as evidence of complete coverage.
                let catalog = store.catalog_status()?;
                let busy = bulk_history(&catalog);
                Some(Instant::now() + Duration::from_secs(if busy { 10 } else { 1 }))
            } else {
                None
            };
            progress
        };
        self.prepare_or_ingest(store, state, cancel)?;
        Ok(discovery)
    }

    fn prepare_or_ingest(
        &self,
        store: &mut Store,
        state: &Path,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let catalog = store.catalog_status()?;
        if catalog["decoder_pending"] == true {
            store.prepare_metadata(state, &Budget::interactive(), cancel)?;
        } else if catalog["discovery"] == "complete"
            || (self.refresh.is_some() && catalog["pending_paths"] != 0)
        {
            // consume verifies each binding independently. Pruning and catalog
            // readiness still require a complete, current discovery stamp.
            store.consume_worker_page(state, cancel)?;
        }
        Ok(())
    }
}

/// A small cold computer may finish preparation during its first search. Large
/// inventories leave immediately for bounded fallback; their helper continues.
pub(in crate::state) fn wait_small(state: &Path) {
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        if let Some(db) = metadata_cache::open(state) {
            let totals: Option<(i64, i64)> = db
                .query_row(
                    "SELECT paths,pending FROM catalog_totals WHERE id=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            if let Some((paths, _pending)) = totals {
                if paths > 500 {
                    return;
                }
                let complete: bool = db.query_row("SELECT COALESCE((SELECT value='1' FROM meta WHERE key='catalog_complete'),0)", [], |r|r.get(0)).unwrap_or(false);
                let outdated: bool = db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM catalog_queue WHERE reader_version<? LIMIT 1)",
                        [metadata_cache::VERSION],
                        |r| r.get(0),
                    )
                    .unwrap_or(true);
                let known: bool = db.query_row("SELECT NOT EXISTS(SELECT 1 FROM catalog_queue WHERE identity IS NULL LIMIT 1)",[],|r|r.get(0)).unwrap_or(false);
                if complete && !outdated && known && catalog::discovery_current(state, &db) {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bulk_history_is_paced_after_preparation() {
        let mut status = json!({"queued_paths":501,"pending_paths":460,"decoder_pending":false});
        let ms = Duration::from_millis;
        assert_eq!(page_delay(&status, true, ms(12)), ms(24));
        assert_eq!(page_delay(&status, true, ms(0)), ms(1));
        assert_eq!(page_delay(&status, true, ms(150)), ms(80));
        assert_eq!(page_delay(&status, false, ms(12)), ms(1));
        status["decoder_pending"] = json!(true);
        assert_eq!(page_delay(&status, true, ms(12)), ms(1));
        status["decoder_pending"] = json!(false);
        status["queued_paths"] = json!(500);
        assert_eq!(page_delay(&status, true, ms(12)), ms(1));
        status["pending_paths"] = json!(0);
        assert_eq!(page_delay(&status, true, ms(12)), ms(25));
    }

    fn metadata_fixture(count: usize) -> (tempfile::TempDir, Store) {
        let temp = crate::platform::user_tempdir();
        let state = temp.path();
        for n in 0..count {
            let name = format!("codex/example/page-{n}");
            let record = json!({"version":1,"name":name,"agent":"codex","run_id":format!("run-{n}"),"conversation_id":uuid::Uuid::new_v4().to_string()});
            fs::write(
                state.join(format!("{:x}.json", Sha256::digest(name.as_bytes()))),
                record.to_string(),
            )
            .unwrap();
        }
        let store = Store::open(&state.join("content-search-v1")).unwrap();
        (temp, store)
    }

    fn discovered_metadata_fixture(count: usize) -> (tempfile::TempDir, Store) {
        let (temp, store) = metadata_fixture(count);
        let discovery = DiscoveryBudget {
            deadline: Instant::now() + Duration::from_secs(2),
            ..DiscoveryBudget::interactive()
        };
        let progress = store
            .discover(temp.path(), &discovery, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(progress.staged, count);
        (temp, store)
    }

    #[test]
    fn slow_discovery_setup_does_not_starve_the_worker_census() {
        use std::sync::Arc;

        let (temp, mut store) = metadata_fixture(3);
        let delay_setup = Arc::new(AtomicBool::new(false));
        let delay = delay_setup.clone();
        store.index.connection_mut().update_hook(Some(
            move |action: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
                if table == "meta"
                    && action == rusqlite::hooks::Action::SQLITE_INSERT
                    && delay.swap(false, Ordering::Relaxed)
                {
                    std::thread::sleep(Duration::from_millis(40));
                }
            },
        )).unwrap();

        let cancel = AtomicBool::new(false);
        for _ in 0..8 {
            delay_setup.store(true, Ordering::Relaxed);
            Schedule::default()
                .step(&mut store, temp.path(), &cancel)
                .unwrap();
            assert!(
                !delay_setup.load(Ordering::Relaxed),
                "setup delay did not run"
            );
            let status = store.catalog_status().unwrap();
            if status["discovery"] == "complete" {
                assert_eq!(status["queued_paths"], 3);
                return;
            }
        }
        panic!(
            "slow setup starved search discovery: {}",
            store.catalog_status().unwrap()
        );
    }

    #[test]
    fn a_churning_walk_can_feed_history_but_cannot_prune_or_claim_coverage() {
        let (temp, mut store) = discovered_metadata_fixture(5);
        let state = temp.path();
        let cancel = AtomicBool::new(false);
        let mut schedule = Schedule::default();
        let path = state.join(format!(
            "{:x}.json",
            Sha256::digest(b"codex/example/page-0")
        ));
        let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let history = state.join(format!("{}.jsonl", string(&record, "conversation_id")));
        record["transcript"] = json!(history);
        fs::write(&path, record.to_string()).unwrap();
        let event = json!({"type":"event_msg","timestamp":1,
            "payload":{"type":"agent_message","id":"one","message":"public result"}});
        fs::write(&history, format!("{event}\n")).unwrap();
        fs::remove_file(state.join(format!(
            "{:x}.json",
            Sha256::digest(b"codex/example/page-4")
        )))
        .unwrap();

        // Begin a real walk, then change the directory before it finishes.
        let first = DiscoveryBudget {
            entries: 1,
            deadline: Instant::now() + Duration::from_secs(2),
            ..DiscoveryBudget::interactive()
        };
        assert_eq!(store.discover(state, &first, &cancel).unwrap().entries, 1);
        let hot = state.join("writer.tmp");
        fs::write(&hot, "changed").unwrap();
        let finish_walk = |schedule: &mut Schedule, store: &mut Store| {
            for _ in 0..16 {
                let progress = schedule.step(store, state, &cancel).unwrap();
                if progress.exhausted {
                    return progress;
                }
            }
            panic!("small discovery walk did not finish");
        };
        let pass = finish_walk(&mut schedule, &mut store);
        assert!(pass.changed && !pass.complete);
        // Keep the cadence deterministic even on a slow filesystem.
        schedule.refresh = Some(Instant::now() + Duration::from_secs(60));
        for n in 0..16 {
            atomic(&hot, &n.to_string()).unwrap();
            let progress = schedule.step(&mut store, state, &cancel).unwrap();
            assert_eq!(progress.entries, 0);
            let catalog = store.catalog_status().unwrap();
            assert_eq!(catalog["discovery"], "incomplete");
            assert_eq!(catalog["queued_paths"], 5);
            if store.index.status().unwrap().messages == 1 {
                break;
            }
        }
        assert_eq!(store.index.status().unwrap().messages, 1);
        assert_ne!(store.index.status().unwrap().state, "ready");

        // A new walk remains necessary even with an empty history queue.
        schedule.refresh = Some(Instant::now());
        assert!(finish_walk(&mut schedule, &mut store).complete);
        let catalog = store.catalog_status().unwrap();
        assert_eq!(catalog["discovery"], "complete");
        assert_eq!(catalog["queued_paths"], 4);
    }

    #[test]
    fn preparation_does_not_rewrite_untaken_metadata_rows() {
        use std::{
            collections::BTreeSet,
            sync::{Arc, Mutex},
        };
        let (temp, mut store) = discovered_metadata_fixture(50);
        let touched = Arc::new(Mutex::new(BTreeSet::new()));
        let collect = touched.clone();
        store.index.connection_mut().update_hook(Some(
            move |_: rusqlite::hooks::Action, _: &str, table: &str, id: i64| {
                if table == "catalog_queue" {
                    collect.lock().unwrap().insert(id);
                }
            },
        )).unwrap();
        let budget = Budget {
            files: 8,
            deadline: Instant::now() + Duration::from_secs(2),
            ..Budget::interactive()
        };
        let progress = store
            .prepare_metadata(temp.path(), &budget, &AtomicBool::new(false))
            .unwrap();
        store
            .index
            .connection_mut()
            .update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>).unwrap();
        assert!((1..=budget.files).contains(&progress.visited_paths));
        assert!(
            touched.lock().unwrap().len() <= progress.visited_paths,
            "preparation dirtied rows outside its page"
        );
    }
    #[test]
    fn an_already_prepared_catalog_does_not_commit_unchanged_readiness() {
        let (temp, mut store) = discovered_metadata_fixture(30);
        for _ in 0..8 {
            store
                .prepare_metadata(temp.path(), &Budget::interactive(), &AtomicBool::new(false))
                .unwrap();
            if store.catalog_status().unwrap()["decoder_pending"] == false {
                break;
            }
        }
        assert_eq!(store.catalog_status().unwrap()["decoder_pending"], false);
        let observer = Connection::open_with_flags(
            temp.path().join("content-search-v1/index.sqlite3"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let version = || {
            observer
                .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        let before = version();
        store
            .prepare_metadata(temp.path(), &Budget::interactive(), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(
            version(),
            before,
            "a read-only preparation pass changed durable data"
        );
    }

    #[test]
    fn an_overlapping_index_writer_does_not_abandon_the_worker() {
        let temp = crate::platform::user_tempdir();
        let state = temp.path().to_owned();
        let store = Store::open(&state.join("content-search-v1")).unwrap();
        store
            .discover(
                &state,
                &DiscoveryBudget::interactive(),
                &AtomicBool::new(false),
            )
            .unwrap();
        store
            .index
            .connection()
            .execute_batch("BEGIN IMMEDIATE")
            .unwrap();
        let (sent, received) = std::sync::mpsc::channel();
        let selected = state.clone();
        let child = std::thread::spawn(move || {
            let original =
                super::super::super::repositories::directory::Directory::open(&selected).unwrap();
            sent.send(workload(&selected, &original, || {})).unwrap();
        });
        std::thread::sleep(Duration::from_millis(200));
        store.index.connection().execute_batch("ROLLBACK").unwrap();
        // A slow foreground slice may also own the discovery iterator.
        // Release both resources before waiting for background completion.
        drop(store);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            Ok(true)
        );
        child.join().unwrap();
    }

    #[test]
    fn an_unfinished_foreground_census_yields_to_the_worker_on_close() {
        let temp = crate::platform::user_tempdir();
        let state = temp.path();
        let foreground = Store::open(&state.join("content-search-v1")).unwrap();
        // Stop after a single entry even on a fast local filesystem.
        let slice = DiscoveryBudget {
            entries: 1,
            deadline: Instant::now() + Duration::from_secs(2),
            ..DiscoveryBudget::interactive()
        };
        let progress = foreground
            .discover(state, &slice, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(progress.entries, 1);
        assert!(!progress.complete);
        assert!(guard(state, "discovery.lock").unwrap().is_none());

        let (sent, received) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let original =
                    super::super::super::repositories::directory::Directory::open(state).unwrap();
                sent.send(workload(state, &original, || {})).unwrap();
            });
            let early = received.recv_timeout(Duration::from_millis(200));
            drop(foreground);
            assert_eq!(early, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
            assert_eq!(
                received.recv_timeout(Duration::from_secs(5)).unwrap(),
                Ok(true)
            );
        });
    }

    #[test]
    fn interactive_preparation_yields_on_time_size_or_completed_headers() {
        let pending = json!({"queued_paths":200,"discovery":"incomplete","decoder_pending":true});
        assert!(preparation_priority(&pending, Duration::ZERO));
        assert!(!preparation_priority(&pending, Duration::from_secs(2)));
        assert!(!preparation_priority(
            &json!({"queued_paths":501,"discovery":"incomplete","decoder_pending":true}),
            Duration::ZERO
        ));
        assert!(!preparation_priority(
            &json!({"queued_paths":200,"discovery":"complete","decoder_pending":false}),
            Duration::ZERO
        ));
        assert!(!preparation_priority(
            &json!({"discovery":"incomplete"}),
            Duration::ZERO
        ));
    }
    #[test]
    fn worker_sorts_each_discovery_window_and_keeps_staging_commits_small() {
        use std::sync::{atomic::AtomicUsize, Arc};
        let (temp, mut store) = metadata_fixture(1100);
        let batch = Arc::new(AtomicUsize::new(0));
        let largest = Arc::new(AtomicUsize::new(0));
        let observed = batch.clone();
        store
            .index
            .connection_mut()
            .update_hook(Some(
                move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
                    if table == "catalog_queue" {
                        observed.fetch_add(1, Ordering::Relaxed);
                    }
                },
            ))
            .unwrap();
        let peak = largest.clone();
        store
            .index
            .connection_mut()
            .commit_hook(Some(move || {
                peak.fetch_max(batch.swap(0, Ordering::Relaxed), Ordering::Relaxed);
                false
            }))
            .unwrap();
        let cancel = AtomicBool::new(false);
        let mut last = 0i64;
        let mut total = 0;
        for _ in 0..256 {
            let progress = store.discover_for_worker(temp.path(), &cancel).unwrap();
            assert!(progress.entries <= 1024 && progress.staged <= 1024);
            assert!(progress.path_bytes <= 1 << 20);
            let mut query = store
                .index
                .connection()
                .prepare("SELECT id,path FROM catalog_queue WHERE id>? ORDER BY id LIMIT 1025")
                .unwrap();
            let mut rows = query.query([last]).unwrap();
            let mut previous = String::new();
            let mut count = 0;
            while let Some(row) = rows.next().unwrap() {
                last = row.get(0).unwrap();
                let path: String = row.get(1).unwrap();
                assert!(path > previous);
                previous = path;
                count += 1;
            }
            assert_eq!(count, progress.staged);
            total += count;
            if progress.complete {
                assert_eq!(total, 1100);
                assert!((1..=256).contains(&largest.load(Ordering::Relaxed)));
                return;
            }
        }
        panic!("worker census did not converge");
    }

    #[test]
    fn one_preparation_slice_has_a_bounded_number_of_durable_commits() {
        use std::sync::{atomic::AtomicUsize, Arc};
        let temp = crate::platform::user_tempdir();
        let state = temp.path();
        for n in 0..30 {
            let name = format!("codex/example/commits-{n}");
            let record = json!({"version":1,"name":name,"agent":"codex","run_id":format!("run-{n}"),
                "conversation_id":uuid::Uuid::new_v4().to_string()});
            fs::write(
                state.join(format!("{:x}.json", Sha256::digest(name.as_bytes()))),
                record.to_string(),
            )
            .unwrap();
        }
        let mut store = Store::open(&state.join("content-search-v1")).unwrap();
        let cancel = AtomicBool::new(false);
        // Measure the commit count for a full page. A cold filesystem can
        // exhaust an interactive slice before even the first row is read.
        let discovery = DiscoveryBudget {
            deadline: Instant::now() + Duration::from_secs(2),
            ..DiscoveryBudget::interactive()
        };
        assert_eq!(store.discover(state, &discovery, &cancel).unwrap().staged, 30);
        let commits = Arc::new(AtomicUsize::new(0));
        let count = commits.clone();
        store.index.connection_mut().commit_hook(Some(move || {
            count.fetch_add(1, Ordering::Relaxed);
            false
        })).unwrap();
        let preparation = Budget {
            deadline: Instant::now() + Duration::from_secs(2),
            ..Budget::interactive()
        };
        let result = store.prepare_metadata(state, &preparation, &cancel);
        store.index.connection_mut().commit_hook(None::<fn() -> bool>).unwrap();
        assert_eq!(result.unwrap().visited_paths, 30);
        assert!(
            commits.load(Ordering::Relaxed) <= 8,
            "metadata performed {} durable commits for one bounded slice",
            commits.load(Ordering::Relaxed)
        );
    }

    #[test]
    fn a_partial_metadata_slice_retries_its_unprepared_header() {
        let temp = crate::platform::user_tempdir();
        let state = temp.path();
        for n in 0..24 {
            let name = format!("codex/example/partial-{n}");
            let record = json!({"version":1,"name":name,"agent":"codex","run_id":format!("run-{n}"),
                "conversation_id":uuid::Uuid::new_v4().to_string()});
            fs::write(
                state.join(format!("{:x}.json", Sha256::digest(name.as_bytes()))),
                record.to_string(),
            )
            .unwrap();
        }
        let mut store = Store::open(&state.join("content-search-v1")).unwrap();
        let cancel = AtomicBool::new(false);
        store
            .discover(state, &DiscoveryBudget::interactive(), &cancel)
            .unwrap();
        for _ in 0..32 {
            let mut budget = Budget::interactive();
            budget.bytes = 400; // Individual headers fit; only this slice fills.
            store.prepare_metadata(state, &budget, &cancel).unwrap();
            let status = store.catalog_status().unwrap();
            if status["decoder_pending"] == false {
                assert_eq!(
                    status["unknown_metadata"], false,
                    "partial slices postponed headers until history ingestion"
                );
                assert_eq!(store.index.status().unwrap().sources, 0);
                return;
            }
        }
        panic!("partial metadata slices did not converge");
    }

    #[test]
    fn a_deferred_header_does_not_pin_the_preparation_frontier() {
        let temp = crate::platform::user_tempdir();
        let state = temp.path();
        for n in 0..24 {
            let name = format!("codex/example/deferred-{n}");
            let record = json!({"version":1,"name":name,"agent":"codex","run_id":format!("run-{n}"),
                "conversation_id":uuid::Uuid::new_v4().to_string()});
            fs::write(
                state.join(format!("{:x}.json", Sha256::digest(name.as_bytes()))),
                record.to_string(),
            )
            .unwrap();
        }
        let mut store = Store::open(&state.join("content-search-v1")).unwrap();
        let cancel = AtomicBool::new(false);
        store
            .discover(state, &DiscoveryBudget::interactive(), &cancel)
            .unwrap();
        for _ in 0..32 {
            let mut budget = Budget::interactive();
            budget.bytes = 1; // None fits this slice; all remain honestly unknown.
            store.prepare_metadata(state, &budget, &cancel).unwrap();
            if store.catalog_status().unwrap()["decoder_pending"] == false {
                assert_eq!(store.catalog_status().unwrap()["unknown_metadata"], true);
                assert_eq!(store.catalog_status().unwrap()["pending_paths"], 24);
                return;
            }
        }
        panic!("a deferred header starved later bounded preparation attempts");
    }

    #[test]
    fn an_incomplete_census_with_prepared_headers_cannot_ingest_history() {
        let temp = crate::platform::user_tempdir();
        let state = temp.path();
        for n in 0..20 {
            let name = format!("codex/example/incomplete-{n}");
            let record = json!({"version":1,"name":name,"agent":"codex","run_id":format!("run-{n}"),
                "conversation_id":uuid::Uuid::new_v4().to_string(),"transcript":state.join("not-yet-opened.jsonl")});
            fs::write(
                state.join(format!("{:x}.json", Sha256::digest(name.as_bytes()))),
                record.to_string(),
            )
            .unwrap();
        }
        let mut store = Store::open(&state.join("content-search-v1")).unwrap();
        let cancel = AtomicBool::new(false);
        let partial = DiscoveryBudget {
            entries: 12,
            deadline: Instant::now() + Duration::from_secs(2),
            ..DiscoveryBudget::interactive()
        };
        let observed = store.discover(state, &partial, &cancel).unwrap();
        assert!(observed.staged > 0 && !observed.complete);
        let prepare = Budget {
            deadline: Instant::now() + Duration::from_secs(2),
            ..Budget::interactive()
        };
        store.prepare_metadata(state, &prepare, &cancel).unwrap();
        let status = store.catalog_status().unwrap();
        assert_eq!(status["discovery"], "incomplete");
        assert_eq!(status["decoder_pending"], false);

        // Model a discovery slice that had no time to stage any more paths.
        let no_progress = DiscoveryBudget {
            entries: 0,
            ..DiscoveryBudget::interactive()
        };
        assert_eq!(
            store
                .discover(state, &no_progress, &cancel)
                .unwrap()
                .entries,
            0
        );
        Schedule::default()
            .prepare_or_ingest(&mut store, state, &cancel)
            .unwrap();
        assert_eq!(store.catalog_status().unwrap()["discovery"], "incomplete");
        assert_eq!(store.index.status().unwrap().sources, 0);
    }

    #[test]
    fn every_small_catalog_header_precedes_historical_ingestion() {
        let temp = crate::platform::user_tempdir();
        let state = temp.path();
        for n in 0..200 {
            let name = format!("codex/example/session-{n}");
            let record = json!({"version":1,"name":name,"agent":"codex","run_id":format!("run-{n}"),
                "conversation_id":uuid::Uuid::new_v4().to_string(),"transcript":state.join("not-yet-opened.jsonl"),
                "shell_jobs":{"job":{"output":"x".repeat(270_000)}}});
            fs::write(
                state.join(format!("{:x}.json", Sha256::digest(name.as_bytes()))),
                record.to_string(),
            )
            .unwrap();
        }
        let mut store = Store::open(&state.join("content-search-v1")).unwrap();
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let mut steps = 0;
        let mut entries = 0;
        let mut staged = 0;
        let mut stalled_discovery_steps = 0;
        let mut schedule = Schedule::default();
        while started.elapsed() < Duration::from_secs(60) {
            let discovery = schedule.step(&mut store, state, &cancel).unwrap();
            steps += 1;
            entries += discovery.entries;
            staged += discovery.staged;
            stalled_discovery_steps +=
                usize::from(!discovery.complete && discovery.entries == 0 && discovery.staged == 0);
            let status = store.catalog_status().unwrap();
            if status["discovery"] == "complete" && status["decoder_pending"] == false {
                assert_eq!(discovery::legacy_sources(state).unwrap().records.len(), 200);
                return;
            }
            assert_eq!(
                store.index.status().unwrap().sources,
                0,
                "history work delayed metadata needed by fresh fallback"
            );
        }
        let headers_prepared: u64 = store
            .index
            .connection()
            .query_row(
                "SELECT count(*) FROM catalog_queue WHERE reader_version>=?",
                [metadata_cache::VERSION],
                |row| row.get(0),
            )
            .unwrap();
        panic!(
            "bounded header preparation did not converge after {steps} steps in {:?}: \
             scanned {entries}, staged {staged}, {stalled_discovery_steps} incomplete discovery steps without progress, \
             {headers_prepared}/200 headers prepared, status {}",
            started.elapsed(),
            store.catalog_status().unwrap()
        );
    }
}
