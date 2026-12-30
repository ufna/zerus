use super::*;

fn fixture(archive: bool) -> (tempfile::TempDir, PathBuf, Store) {
    let temp = crate::platform::user_tempdir();
    let state = temp.path().join("state");
    fs::create_dir(&state).unwrap();
    let conversation = uuid::Uuid::new_v4().to_string();
    let transcript = temp.path().join(format!("{conversation}.jsonl"));
    let rows=(1..=6).map(|id|json!({"type":"event_msg","timestamp":id,"payload":{"type":"agent_message","id":format!("m{id}"),"message":format!("needle {id}"),"phase":"final"}}).to_string()+"\n").collect::<String>();
    fs::write(&transcript, rows).unwrap();
    let mut record = json!({"version":1,"name":"codex/example/search","run_id":"fixture-run","conversation_id":conversation,"agent":"codex","cwd":state,"transcript":transcript,"updated":42});
    let path = if archive {
        let id = uuid::Uuid::new_v4().to_string();
        record["archive_id"] = json!(id);
        record["archived_at"] = json!(42);
        fs::create_dir(state.join("archives")).unwrap();
        state.join("archives").join(format!("{id}.json"))
    } else {
        state.join(format!(
            "{:x}.json",
            Sha256::digest(b"codex/example/search")
        ))
    };
    fs::write(path, record.to_string()).unwrap();
    let store = Store::open(&state.join("content-search-v1")).unwrap();
    (temp, state, store)
}
fn budget(records: usize) -> Budget {
    Budget {
        files: 32,
        directory_entries: 2000,
        records,
        bytes: 4 << 20,
        deadline: Instant::now() + Duration::from_secs(1),
    }
}
fn discover(store: &Store, state: &Path) {
    for _ in 0..32 {
        let progress = store
            .discover(
                state,
                &DiscoveryBudget {
                    entries: 100,
                    path_bytes: 8 << 20,
                    deadline: Instant::now() + Duration::from_secs(1),
                },
                &AtomicBool::new(false),
            )
            .unwrap();
        if progress.complete {
            return;
        }
    }
    panic!("fixture discovery did not finish within 32 bounded passes");
}
fn consume_until(store: &mut Store, state: &Path, ready: impl Fn(&Store) -> bool) {
    for _ in 0..32 {
        store
            .consume(state, &budget(128), &AtomicBool::new(false))
            .unwrap();
        if ready(store) {
            return;
        }
    }
    panic!("fixture consumption did not finish within 32 bounded passes");
}
fn totals(store: &Store) -> (i64, i64) {
    store
        .index
        .connection()
        .query_row(
            "SELECT pending,fallback FROM catalog_totals WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

#[test]
fn queue_consumption_resumes_public_archive_content_and_updates_fallback_counters() {
    let (_temp, state, mut store) = fixture(true);
    discover(&store, &state);
    let mut records = 0;
    let mut visited = false;
    for _ in 0..32 {
        let first = store
            .consume(&state, &budget(2 - records), &AtomicBool::new(false))
            .unwrap();
        assert!(first.visited_paths <= 1);
        visited |= first.visited_paths == 1;
        records += first.ingestion.records;
        assert!(records <= 2);
        assert!(first.ingestion.files <= 32);
        assert!(first.ingestion.bytes <= 4 << 20);
        if records == 2 {
            break;
        }
    }
    assert!(visited);
    assert_eq!(records, 2);
    assert_eq!(
        store.index.query("needle", 100, None).unwrap().hits.len(),
        2
    );
    consume_until(&mut store, &state, |store| totals(store) == (0, 0));
    assert_eq!(
        store.index.query("needle", 100, None).unwrap().hits.len(),
        6
    );
    let (pending, fallback) = totals(&store);
    assert_eq!((pending, fallback), (0, 0));
}

#[test]
fn live_history_keeps_fresh_legacy_fallback_after_cache_ingestion() {
    let (_temp, state, mut store) = fixture(false);
    discover(&store, &state);
    consume_until(&mut store, &state, |store| {
        totals(store) == (0, 1) && store.index.status().unwrap().messages == 6
    });
    assert_eq!(
        store.index.query("needle", 100, None).unwrap().hits.len(),
        6
    );
    let fallback: i64 = store
        .index
        .connection()
        .query_row("SELECT fallback FROM catalog_totals WHERE id=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(fallback, 1);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn late_activity_keeps_archive_search_partial_without_rewalking_bindings() {
    for mode in ["TRUNCATE", "WAL"] {
        let (_temp, state, mut store) = fixture(true);
        let path = fs::read_dir(state.join("archives"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let record: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let db = Connection::open(state.join("events.sqlite3")).unwrap();
        db.execute_batch(&format!(
            "PRAGMA journal_mode={mode};
             CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
             CREATE INDEX events_session ON events(name,conversation,seq);"
        ))
        .unwrap();
        let append = |id: &str| {
            let event = json!({"type":"Stop","message_id":id,"detail":id,"at":7});
            db.execute(
                "INSERT INTO events(name,conversation,payload) VALUES(?,?,?)",
                params![
                    record["name"].as_str(),
                    record["conversation_id"].as_str(),
                    event.to_string()
                ],
            )
            .unwrap();
        };
        append("original");
        discover(&store, &state);
        consume_until(&mut store, &state, |store| totals(store) == (0, 0));
        let query = |store: &mut Store| {
            store
                .publish(
                    &state,
                    "latearrival",
                    10,
                    None,
                    &budget(128),
                    &AtomicBool::new(false),
                )
                .unwrap()
        };
        assert_eq!(
            query(&mut store)["index_coverage"]["state"],
            "ready",
            "{mode}"
        );
        append("latearrival");
        assert_eq!(store.catalog_status().unwrap()["discovery"], "complete");
        assert_ne!(
            query(&mut store)["index_coverage"]["state"],
            "ready",
            "{mode}"
        );
        fs::write(state.join("desktop-presence.json"), "{}").unwrap();
        discover(&store, &state);
        consume_until(&mut store, &state, |store| totals(store) == (0, 0));
        assert_ne!(
            query(&mut store)["index_coverage"]["state"],
            "ready",
            "{mode}"
        );
        store
            .index
            .connection()
            .execute("DELETE FROM meta WHERE key='catalog_activity'", [])
            .unwrap();
        assert_ne!(query(&mut store)["index_coverage"]["state"], "ready");
    }
}

#[test]
fn live_completion_leaves_legacy_fallback_indexes_untouched() {
    let (_temp, state, mut store) = fixture(false);
    discover(&store, &state);
    store
        .index
        .connection()
        .execute_batch(
            "DROP INDEX catalog_known;
         DROP INDEX catalog_source_fallback;
         DROP INDEX catalog_skipped;
         CREATE INDEX catalog_known ON catalog_queue(identity,id);
         CREATE INDEX catalog_source_fallback ON catalog_queue(source,fallback,id);
         CREATE INDEX catalog_skipped ON catalog_queue(skipped,id);
         CREATE INDEX catalog_fallback ON catalog_queue(fallback,updated DESC,id DESC);
         CREATE TEMP TRIGGER no_fallback_rewrite BEFORE UPDATE OF fallback ON catalog_queue
            WHEN OLD.fallback=NEW.fallback
            BEGIN SELECT RAISE(ABORT,'unchanged fallback rewritten'); END;",
        )
        .unwrap();
    consume_until(&mut store, &state, |store| totals(store) == (0, 1));
    let full: usize = store.index.connection().query_row(
        "SELECT count(*) FROM pragma_index_list('catalog_queue')
         WHERE name IN ('catalog_known','catalog_source_fallback','catalog_skipped','catalog_fallback')
         AND partial=0",
        [], |row| row.get(0),
    ).unwrap();
    assert_eq!(full, 4);
    assert_eq!(store.index.status().unwrap().messages, 6);
}

#[test]
fn large_job_records_progress_through_discovery_and_catchup() {
    for archive in [false, true] {
        let (_temp, state, mut store) = fixture(archive);
        let path = if archive {
            fs::read_dir(state.join("archives"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path()
        } else {
            state.join(format!(
                "{:x}.json",
                Sha256::digest(b"codex/example/search")
            ))
        };
        let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record["shell_jobs"] = json!({"command":"private-shell-command ".repeat(70_000)});
        fs::write(&path, record.to_string()).unwrap();
        assert!(fs::metadata(&path).unwrap().len() > RECORD_BYTES as u64);
        discover(&store, &state);
        let mut small = budget(2);
        small.bytes = RECORD_BYTES;
        let deferred = store
            .consume(&state, &small, &AtomicBool::new(false))
            .unwrap();
        assert!(deferred.ingestion.stopped && deferred.ingestion.errors.is_empty());
        assert!(deferred.ingestion.bytes <= small.bytes);
        assert_eq!(totals(&store).0, 1);
        for _ in 0..32 {
            let progress = store
                .consume(&state, &budget(2), &AtomicBool::new(false))
                .unwrap();
            assert!(progress.ingestion.bytes <= 4 << 20);
            assert!(progress.ingestion.files <= 32 && progress.ingestion.records <= 2);
            if totals(&store).0 == 0 {
                break;
            }
        }
        assert_eq!(totals(&store), (0, i64::from(!archive)));
        assert_eq!(store.index.query("needle", 50, None).unwrap().hits.len(), 6);
    }
}

#[test]
fn a_record_beyond_this_slice_stays_pending_without_blocking_other_sessions() {
    let (_temp, state, mut store) = fixture(false);
    let path = state.join(format!(
        "{:x}.json",
        Sha256::digest(b"codex/example/search")
    ));
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["shell_jobs"] = json!({"command":"private command ".repeat(300_000)});
    fs::write(&path, record.to_string()).unwrap();
    assert!(fs::metadata(&path).unwrap().len() > (4 << 20));
    discover(&store, &state);
    // Ensure the expensive path is staged before a healthy session.
    record["name"] = json!("codex/example/other");
    record.as_object_mut().unwrap().remove("shell_jobs");
    record.as_object_mut().unwrap().remove("last_message");
    fs::write(
        state.join(format!("{:x}.json", Sha256::digest(b"codex/example/other"))),
        record.to_string(),
    )
    .unwrap();
    discover(&store, &state);
    for _ in 0..32 {
        let progress = store
            .consume(&state, &budget(2), &AtomicBool::new(false))
            .unwrap();
        assert!(progress.ingestion.bytes <= 4 << 20);
        assert!(progress.ingestion.files <= 32 && progress.ingestion.records <= 2);
        if totals(&store).0 == 1 && store.index.query("needle", 50, None).unwrap().hits.len() == 6 {
            break;
        }
    }
    assert_eq!(store.index.query("needle", 50, None).unwrap().hits.len(), 6);
    assert_eq!(totals(&store).0, 1);
    let skipped: i64 = store
        .index
        .connection()
        .query_row("SELECT sum(skipped) FROM catalog_queue", [], |r| r.get(0))
        .unwrap();
    assert_eq!(skipped, 0);
}

#[test]
fn invalid_metadata_is_marked_unavailable_without_a_fake_source_or_body() {
    invalid_metadata_preparation(false);
}

#[test]
fn invalid_metadata_preparation_resumes_after_an_expired_slice() {
    invalid_metadata_preparation(true);
}

fn invalid_metadata_preparation(expire_first: bool) {
    let (_temp, state, mut store) = fixture(false);
    let path = state.join(format!(
        "{:x}.json",
        Sha256::digest(b"codex/example/search")
    ));
    fs::write(&path, "PRIVATE_INVALID_BODY").unwrap();
    discover(&store, &state);
    let done = |store: &Store| -> bool {
        store
            .index
            .connection()
            .query_row(
                "SELECT done FROM catalog_queue WHERE path=?",
                [path.to_str().unwrap()],
                |row| row.get(0),
            )
            .unwrap()
    };
    let mut first = budget(128);
    if expire_first {
        first.deadline = Instant::now();
    }
    let progress = store
        .consume(&state, &first, &AtomicBool::new(false))
        .unwrap();
    if expire_first {
        assert!(progress.ingestion.stopped);
        assert!(
            !done(&store),
            "an expired slice must leave preparation pending"
        );
    }
    // A valid bounded consume may yield before this row. Preparation waits
    // for the exact queue outcome, retaining every slice's original limits.
    if !done(&store) {
        consume_until(&mut store, &state, done);
    }
    let (done, skipped): (bool, i64) = store
        .index
        .connection()
        .query_row("SELECT done,skipped FROM catalog_queue LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert!(done);
    assert_eq!(skipped, 1);
    assert_eq!(store.index.status().unwrap().sources, 0);
}

#[test]
fn a_retired_source_marks_current_queue_references_for_fallback() {
    let (_temp, state, mut store) = fixture(true);
    discover(&store, &state);
    store
        .consume(&state, &budget(128), &AtomicBool::new(false))
        .unwrap();
    let key: String = store
        .index
        .connection()
        .query_row("SELECT source FROM catalog_queue LIMIT 1", [], |r| r.get(0))
        .unwrap();
    store.retire(&key).unwrap();
    let fallback: i64 = store
        .index
        .connection()
        .query_row("SELECT fallback FROM catalog_totals WHERE id=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(fallback, 1);
    assert!(store
        .index
        .query("needle", 100, None)
        .unwrap()
        .hits
        .is_empty());
}

#[test]
fn deleting_an_archive_prunes_its_queue_and_public_text_on_the_next_catchup() {
    let (_temp, state, mut store) = fixture(true);
    discover(&store, &state);
    store
        .consume(&state, &budget(128), &AtomicBool::new(false))
        .unwrap();
    let archive = fs::read_dir(state.join("archives"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::remove_file(archive).unwrap();
    discover(&store, &state);
    let progress = store
        .consume(&state, &budget(128), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(progress.pruned_paths, 1);
    assert_eq!(store.catalog_status().unwrap()["queued_paths"], 0);
    assert_eq!(store.index.status().unwrap().messages, 0);
}

#[test]
fn cancellation_does_not_consume_or_mark_a_source_complete() {
    let (_temp, state, mut store) = fixture(true);
    discover(&store, &state);
    let progress = store
        .consume(&state, &budget(128), &AtomicBool::new(true))
        .unwrap();
    assert_eq!(progress.visited_paths, 0);
    assert!(progress.ingestion.stopped);
    assert_eq!(store.catalog_status().unwrap()["pending_paths"], 1);
    assert_eq!(store.index.status().unwrap().messages, 0);
}

#[test]
fn queue_ranges_use_bounded_index_searches_including_retired_references() {
    let (_temp, state, store) = fixture(true);
    discover(&store, &state);
    let partial: usize = store
        .index
        .connection()
        .query_row(
            "SELECT count(*) FROM pragma_index_list('catalog_queue')
         WHERE name IN ('catalog_known','catalog_source_fallback','catalog_skipped') AND partial=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(partial, 3);
    for (sql, index) in [
        ("SELECT id FROM catalog_queue WHERE done=0 AND id>4 ORDER BY id LIMIT 16", "catalog_pending"),
        ("SELECT id FROM catalog_queue WHERE seen<'generation' ORDER BY seen,id LIMIT 16", "catalog_seen"),
        ("SELECT id FROM catalog_queue WHERE seen>'generation' ORDER BY seen,id LIMIT 16", "catalog_seen"),
        ("SELECT id FROM catalog_queue WHERE source='source' AND fallback=0 ORDER BY id LIMIT 16", "catalog_source_fallback"),
        ("SELECT id FROM catalog_queue WHERE identity IS NULL LIMIT 1", "catalog_known"),
        ("SELECT id FROM catalog_queue WHERE skipped=1 LIMIT 1", "catalog_skipped"),
    ] {
        let plan = store.index.connection().prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap()
            .query_map([], |r|r.get::<_,String>(3)).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap().join("\n");
        assert!(plan.contains(index) && plan.contains("SEARCH"), "{plan}");
        assert!(!plan.contains("SCAN catalog_queue"), "{plan}");
    }
}

// A saved binding can grow beyond every allowed publication slice.
#[test]
fn grown_public_snapshot_beyond_the_publication_budget_does_not_fence_later_hits() {
    let (_temp, state, mut store) = fixture(false);
    let path = state.join(format!(
        "{:x}.json",
        Sha256::digest(b"codex/example/search")
    ));
    discover(&store, &state);
    for _ in 0..32 {
        store
            .consume(&state, &budget(128), &AtomicBool::new(false))
            .unwrap();
        if totals(&store).0 == 0 {
            break;
        }
    }
    let publication = || Budget {
        files: 128,
        directory_entries: 2000,
        records: 512,
        bytes: 8 << 20,
        deadline: Instant::now() + Duration::from_millis(500),
    };
    let show = |label: &str, page: &Value| {
        eprintln!(
            "{label}: results={} next={} truncated={} coverage={} unavailable={}",
            page["results"].as_array().map_or(0, Vec::len),
            page["next_cursor"],
            page["truncated"],
            page["index_coverage"]["state"],
            page["unavailable_sessions"]
        )
    };
    let page = store
        .publish(
            &state,
            "needle",
            2,
            None,
            &publication(),
            &AtomicBool::new(false),
        )
        .unwrap();
    show("indexed, first page", &page);
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["last_message"] = json!("x".repeat(9 << 20));
    fs::write(&path, record.to_string()).unwrap();
    record["name"] = json!("codex/example/other");
    record["run_id"] = json!("fixture-other-run");
    record.as_object_mut().unwrap().remove("shell_jobs");
    record.as_object_mut().unwrap().remove("last_message");
    fs::write(
        state.join(format!("{:x}.json", Sha256::digest(b"codex/example/other"))),
        record.to_string(),
    )
    .unwrap();
    eprintln!("grown binding bytes={}", fs::metadata(&path).unwrap().len());
    // As read() does for a first page: discovery, one interactive consume, publish.
    discover(&store, &state);
    let consumed = store.consume(&state, &Budget::interactive(), &AtomicBool::new(false));
    eprintln!(
        "interactive consume ok={} progress={} pending={:?}",
        consumed.is_ok(),
        consumed
            .as_ref()
            .map_or(String::new(), |p| serde_json::to_string(p).unwrap()),
        totals(&store)
    );
    consumed.unwrap();
    // That pass has a 250 ms wall-clock deadline. Ingesting the later session
    // takes about 14 journaled index commits, so slow durable writes (Windows
    // under a full suite) can stop it mid-source with valid pending work.
    // Resume the fixture with bounded passes, as consume_until does, until the
    // later healthy session is fully indexed; the grown binding stays pending.
    let other = state.join(format!("{:x}.json", Sha256::digest(b"codex/example/other")));
    let other_done = |store: &Store| -> bool {
        store
            .index
            .connection()
            .query_row(
                "SELECT done FROM catalog_queue WHERE path=?",
                [other.to_str().unwrap()],
                |r| r.get(0),
            )
            .unwrap()
    };
    let mut passes = 0;
    while !other_done(&store) {
        assert!(
            passes < 32,
            "the later session was not indexed within 32 bounded passes"
        );
        store
            .consume(&state, &budget(128), &AtomicBool::new(false))
            .unwrap();
        passes += 1;
    }
    eprintln!("resumed passes={passes} pending={:?}", totals(&store));
    let mut cursor: Option<String> = None;
    let mut stalled = 0;
    let mut returned = 0;
    let mut unavailable = 0;
    for round in 0..4 {
        let page = store
            .publish(
                &state,
                "needle",
                2,
                cursor.as_deref(),
                &publication(),
                &AtomicBool::new(false),
            )
            .unwrap();
        show(&format!("after growth, page {round}"), &page);
        returned += page["results"].as_array().unwrap().len();
        unavailable += page["unavailable_sessions"].as_u64().unwrap();
        assert_ne!(page["index_coverage"]["state"], "ready");
        let next = page["next_cursor"].as_str().map(str::to_owned);
        if round > 0
            && next.is_some()
            && next == cursor
            && page["results"].as_array().unwrap().is_empty()
        {
            stalled += 1;
        }
        cursor = next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(
        stalled, 0,
        "pagination returned its own cursor with no results"
    );
    assert!(cursor.is_none());
    assert!(totals(&store).0 > 0);
    assert_eq!(
        returned, 6,
        "the later healthy session must remain reachable"
    );
    assert!(unavailable > 0);
    assert_eq!(
        store.index.query("needle", 50, None).unwrap().hits.len(),
        12,
        "unavailable proof must not retire the source"
    );
}

#[test]
fn a_fresh_slice_resumes_a_proof_that_only_exhausted_the_previous_slice() {
    let (_temp, state, mut store) = fixture(false);
    let path = state.join(format!(
        "{:x}.json",
        Sha256::digest(b"codex/example/search")
    ));
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["shell_jobs"] = json!({"command":"private command ".repeat(90_000)});
    fs::write(&path, record.to_string()).unwrap();
    record["name"] = json!("codex/example/other");
    record["run_id"] = json!("fixture-other-run");
    let other = state.join(format!("{:x}.json", Sha256::digest(b"codex/example/other")));
    fs::write(&other, record.to_string()).unwrap();
    let bytes = fs::metadata(&path)
        .unwrap()
        .len()
        .max(fs::metadata(&other).unwrap().len()) as usize
        + 1024;
    discover(&store, &state);
    for _ in 0..32 {
        store
            .consume(&state, &budget(128), &AtomicBool::new(false))
            .unwrap();
        if totals(&store).0 == 0 {
            break;
        }
    }
    assert_eq!(totals(&store).0, 0);
    let mut cursor: Option<String> = None;
    let mut returned = std::collections::BTreeSet::new();
    for _ in 0..16 {
        let mut slice = budget(128);
        slice.bytes = bytes;
        let page = store
            .publish(
                &state,
                "needle",
                50,
                cursor.as_deref(),
                &slice,
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(page["unavailable_sessions"], 0);
        assert!(page["proof"]["bytes"].as_u64().unwrap() <= bytes as u64);
        let hits = page["results"].as_array().unwrap();
        assert!(!hits.is_empty());
        for hit in hits {
            assert!(returned.insert((hit["name"].to_string(), hit["message_id"].to_string())));
        }
        let next = page["next_cursor"].as_str().map(str::to_owned);
        if next.is_none() {
            cursor = None;
            break;
        }
        assert_ne!(next, cursor);
        cursor = next;
    }
    assert!(cursor.is_none());
    assert_eq!(returned.len(), 12);
}

fn prepared_archives(count: usize) -> (tempfile::TempDir, PathBuf, Store) {
    let temp = crate::platform::user_tempdir();
    let state = temp.path().join("state");
    fs::create_dir_all(state.join("archives")).unwrap();
    for n in 0..count {
        let id = uuid::Uuid::new_v4().to_string();
        let history = temp.path().join(format!("{id}.jsonl"));
        let event = json!({"type":"event_msg","timestamp":n+1,
            "payload":{"type":"agent_message","id":"one","message":format!("needle {n}")}});
        fs::write(&history, format!("{event}\n")).unwrap();
        let record = json!({"version":1,"agent":"codex","name":format!("codex/example/{n}"),
            "run_id":format!("run-{n}"),"conversation_id":id,"archive_id":id,
            "archived_at":n+1,"transcript":history,"updated":n+1});
        fs::write(
            state.join("archives").join(format!("{id}.json")),
            record.to_string(),
        )
        .unwrap();
    }
    let mut store = Store::open(&state.join("content-search-v1")).unwrap();
    discover(&store, &state);
    for _ in 0..32 {
        store
            .prepare_metadata(&state, &budget(128), &AtomicBool::new(false))
            .unwrap();
        if store.catalog_status().unwrap()["decoder_pending"] == false {
            return (temp, state, store);
        }
    }
    panic!("archive headers did not converge");
}

#[test]
fn dense_source_windows_preserve_the_regular_head_and_query_priority() {
    let (_temp, state, mut store) = prepared_archives(520);
    let limit = Pass::Worker.limit();
    let cancel = AtomicBool::new(false);
    let mut rows = store.queue_page(0, Pass::Worker).unwrap();
    let head = rows[0].0;
    assert_eq!(store.group_worker_rows(&mut rows).unwrap(), Some(head));
    assert_eq!(rows[0].0, head);
    assert!((limit - 1..=limit).contains(&rows.len()));
    let db = store.index.connection();
    let plan = db
        .prepare(&format!("EXPLAIN QUERY PLAN {SOURCE_WINDOW}"))
        .unwrap()
        .query_map(params!["", limit - 1], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .join("\n");
    assert!(
        plan.contains("SEARCH catalog_queue USING INDEX catalog_source"),
        "{plan}"
    );
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    let mut previous = String::new();
    for (id, _, _) in &rows[1..] {
        assert_ne!(*id, head);
        let source: String = db
            .query_row("SELECT source FROM catalog_queue WHERE id=?", [id], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(source > previous);
        previous = source;
    }

    // A real page must leave the durable cursor at the first regular id.
    // Missing the hint after a restart cannot strand the rest of the queue.
    store.source_hint.clear();
    for _ in 0..16 {
        if store
            .consume_worker_page(&state, &cancel)
            .unwrap()
            .visited_paths
            > 0
        {
            break;
        }
    }
    let db = store.index.connection();
    let cursor: i64 = db
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM meta WHERE key='queue_cursor'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(cursor, head);
    let next = store.queue_page(head, Pass::Worker).unwrap()[0].0;
    let priority: i64 = db
        .query_row("SELECT max(id) FROM catalog_queue WHERE done=0", [], |r| {
            r.get(0)
        })
        .unwrap();
    db.execute(
        "INSERT INTO meta VALUES('query_revisit', ?)",
        [priority.to_string()],
    )
    .unwrap();
    drop(store);
    let mut store = Store::open(&state.join("content-search-v1")).unwrap();
    for expected in [priority, next] {
        let mut visited = false;
        for _ in 0..16 {
            let page = store
                .consume_mode(&state, &budget(1), &cancel, Pass::Worker)
                .unwrap();
            if page.ingestion.records == 1 {
                visited = true;
                break;
            }
        }
        assert!(visited);
        let indexed: bool = store.index.connection().query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE source=(SELECT source FROM catalog_queue WHERE id=?))",
            [expected], |r| r.get(0),
        ).unwrap();
        assert!(indexed);
    }
    for _ in 0..600 {
        if totals(&store) == (0, 0) {
            assert_eq!(store.index.status().unwrap().messages, 520);
            return;
        }
        store.consume_worker_page(&state, &cancel).unwrap();
    }
    panic!("worker restart stranded pending sources");
}

#[test]
fn worker_page_bounds_include_the_priority_visit_and_resume_the_regular_queue() {
    let (_temp, state, mut store) = prepared_archives(65);
    let db = store.index.connection();
    let last: i64 = db
        .query_row("SELECT max(id) FROM catalog_queue", [], |row| row.get(0))
        .unwrap();
    db.execute(
        "INSERT INTO meta VALUES('query_revisit', ?)",
        [last.to_string()],
    )
    .unwrap();
    for (pass, limit) in [(Pass::Interactive, 16), (Pass::Worker, 32)] {
        let mut rows = store.queue_page(0, pass).unwrap();
        let first = rows[0].0;
        store.prioritize_revisit(&mut rows, pass).unwrap();
        assert_eq!(rows.len(), limit);
        assert_eq!((rows[0].0, rows[1].0), (last, first));
    }
    let cancel = AtomicBool::new(false);
    for _ in 0..96 {
        let page = store.consume_worker_page(&state, &cancel).unwrap();
        assert!(page.visited_paths <= 32 && page.ingestion.files <= 96);
        assert!(page.ingestion.records <= 128 && page.ingestion.bytes <= 4 << 20);
        assert!(page.ingestion.errors.is_empty());
        if totals(&store) == (0, 0) {
            assert_eq!(store.index.status().unwrap().messages, 65);
            return;
        }
    }
    panic!("worker did not drain the queue after the priority visit");
}

#[test]
fn short_histories_share_one_commit_and_one_sweep_per_queue_page() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc,
    };

    let (_temp, state, mut store) = prepared_archives(24);
    store
        .index
        .connection()
        .execute_batch(
            "CREATE TEMP TABLE sweeps(n INTEGER);
         -- Count each sweep before the upsert resolves to an insert, update or no-op.
         CREATE TEMP TRIGGER count_sweeps BEFORE INSERT ON meta WHEN NEW.key='source_sweep'
            BEGIN INSERT INTO sweeps VALUES(1); END;
         CREATE TEMP TRIGGER no_recache BEFORE UPDATE ON search_metadata
            BEGIN SELECT RAISE(ABORT,'unchanged projection rewritten'); END;
         CREATE TEMP TRIGGER no_restage BEFORE UPDATE OF identity ON catalog_queue
            BEGIN SELECT RAISE(ABORT,'unchanged header rewritten'); END;",
        )
        .unwrap();
    let writes = Arc::new(AtomicUsize::new(0));
    let commits = Arc::new(AtomicUsize::new(0));
    let (observed, committed) = (writes.clone(), commits.clone());
    store
        .index
        .connection_mut()
        .update_hook(Some(
            move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
                if table == "messages" {
                    observed.fetch_add(1, SeqCst);
                }
            },
        ))
        .unwrap();
    store
        .index
        .connection_mut()
        .commit_hook(Some(move || {
            if writes.swap(0, SeqCst) != 0 {
                committed.fetch_add(1, SeqCst);
            }
            false
        }))
        .unwrap();
    for page in 1..=32 {
        let progress = store
            .consume(&state, &budget(128), &AtomicBool::new(false))
            .unwrap();
        assert!(progress.visited_paths <= 16 && progress.ingestion.files <= 32);
        assert!(progress.ingestion.errors.is_empty());
        assert!(commits.swap(0, SeqCst) <= 1);
        let sweeps: usize = store
            .index
            .connection()
            .query_row("SELECT count(*) FROM sweeps", [], |row| row.get(0))
            .unwrap();
        assert_eq!(sweeps, page);
        if totals(&store).0 == 0 {
            assert_eq!(store.index.status().unwrap().messages, 24);
            return;
        }
    }
    panic!("archive history did not converge");
}

#[test]
fn a_failed_queue_page_retries_from_its_last_durable_boundary() {
    for failure in ["ABORT", "ROLLBACK"] {
        let (_temp, state, mut store) = prepared_archives(6);
        // Fail after the second cursor has been written. ABORT leaves the
        // transaction open. ROLLBACK cancels it inside SQLite.
        store
            .index
            .connection()
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER fail_second BEFORE UPDATE OF done ON catalog_queue
             WHEN NEW.done=1 AND (SELECT count(*) FROM input_cursors)=2
             BEGIN SELECT RAISE({failure},'injected page failure'); END;"
            ))
            .unwrap();
        let mut durable = None;
        for _ in 0..16 {
            let before = store.index.status().unwrap().messages;
            if let Err(error) = store.consume(&state, &budget(128), &AtomicBool::new(false)) {
                assert!(error.contains("injected page failure"), "{error}");
                durable = Some(before);
                break;
            }
        }
        let before = durable.expect("second source was never visited");
        assert!(store.index.connection().is_autocommit());
        assert!(!store.step);
        drop(store);
        let mut store = Store::open(&state.join("content-search-v1")).unwrap();
        assert_eq!(store.index.status().unwrap().messages, before);
        assert_eq!(totals(&store).0 as u64, 6 - before);
        let cursors: u64 = store
            .index
            .connection()
            .query_row("SELECT count(*) FROM input_cursors", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cursors, before);
        consume_until(&mut store, &state, |store| totals(store) == (0, 0));
        assert_eq!(
            store.index.query("needle", 100, None).unwrap().hits.len(),
            6
        );
    }
}

// Every journaled commit flushes the disk several times. A queued source step
// is one commit: its index rows never become durable without its input cursor,
// source row and queue completion, however many bounded passes it takes.
#[test]
fn a_queued_source_step_commits_rows_cursor_and_completion_together() {
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex};
    let (_temp, state, mut store) = fixture(false);
    discover(&store, &state);
    let open = Arc::new(Mutex::new(BTreeSet::<String>::new()));
    let commits = Arc::new(Mutex::new(Vec::<BTreeSet<String>>::new()));
    let (tables, committed) = (open.clone(), commits.clone());
    store.index.connection_mut().update_hook(Some(
        move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
            tables.lock().unwrap().insert(table.to_owned());
        },
    )).unwrap();
    store.index.connection_mut().commit_hook(Some(move || {
        committed
            .lock()
            .unwrap()
            .push(std::mem::take(&mut *open.lock().unwrap()));
        false
    })).unwrap();
    consume_until(&mut store, &state, |store| totals(store).0 == 0);
    store.index.connection_mut().commit_hook(None::<fn() -> bool>).unwrap();
    store
        .index
        .connection_mut()
        .update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>).unwrap();
    let commits = commits.lock().unwrap();
    let steps: Vec<_> = commits.iter().filter(|t| t.contains("messages")).collect();
    assert!(!steps.is_empty(), "{commits:?}");
    for step in steps {
        for table in ["input_cursors", "sources", "catalog_queue"] {
            assert!(
                step.contains(table),
                "{table} outside its step: {commits:?}"
            );
        }
    }
    assert_eq!(
        store.index.query("needle", 100, None).unwrap().hits.len(),
        6
    );
}

#[test]
fn an_interrupted_source_step_persists_nothing_and_a_new_step_commits_it_whole() {
    let (_temp, state, mut store) = fixture(false);
    let path = state.join(format!(
        "{:x}.json",
        Sha256::digest(b"codex/example/search")
    ));
    let record: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let identity = Identity {
        name: "codex/example/search".into(),
        run_id: "fixture-run".into(),
        conversation_id: record["conversation_id"].as_str().unwrap().into(),
        archive_id: String::new(),
    };
    let budget = || Budget {
        deadline: Instant::now() + Duration::from_secs(2),
        ..budget(128)
    };
    let database = state.join("content-search-v1/index.sqlite3");
    let durable = || {
        let other = rusqlite::Connection::open_with_flags(
            &database,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let count = |table: &str| -> i64 {
            other
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        (count("messages"), count("input_cursors"))
    };
    // A nested step joins the open one: nothing is durable before it commits.
    assert!(store.begin_step().unwrap());
    store
        .step(
            &state,
            std::slice::from_ref(&identity),
            &budget(),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert!(!store
        .index
        .query("needle", 100, None)
        .unwrap()
        .hits
        .is_empty());
    assert_eq!(durable(), (0, 0));
    // The process ends before its commit; SQLite rolls the whole step back.
    drop(store);
    assert_eq!(durable(), (0, 0));
    let mut store = Store::open(&state.join("content-search-v1")).unwrap();
    for _ in 0..32 {
        store
            .step(
                &state,
                std::slice::from_ref(&identity),
                &budget(),
                &AtomicBool::new(false),
            )
            .unwrap();
        let (messages, cursors) = durable();
        // Rows and their cursor only ever become durable together.
        assert_eq!(cursors, 1, "{messages} rows without a cursor");
        if messages == 6 {
            return;
        }
    }
    panic!("the source was not indexed within 32 bounded steps");
}

#[test]
fn a_step_that_sqlite_cancelled_refuses_further_step_writes() {
    let (_temp, state, mut store) = fixture(false);
    let path = state.join(format!("{:x}.json", Sha256::digest(b"codex/example/search")));
    let record = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let key = store.index.register(&record_target(&record)).unwrap();
    assert!(store.begin_step().unwrap());
    // SQLite can end the transaction itself after SQLITE_FULL, IOERR or NOMEM.
    store.index.connection().execute_batch("ROLLBACK").unwrap();
    assert!(store.step_open().is_err());
    let event = json!({"type":"AgentMessage","source":"snapshot","at":42,"detail":"late"});
    let result = store.put(
        &key,
        event,
        "assistant",
        &budget(128),
        &mut Progress::default(),
        &AtomicBool::new(false),
    );
    assert!(result.is_err());
    assert_eq!(store.index.status().unwrap().messages, 0);
    // A nested step must not silently open a fresh transaction.
    assert!(store.begin_step().is_err());
    assert!(store.end_step(true).is_err());
    assert!(!store.step);
    assert!(store.begin_step().unwrap());
    store.end_step(true).unwrap();
    assert!(store.index.connection().is_autocommit());
}

#[test]
fn a_cancelled_snapshot_put_never_persists_a_cursor_past_rolled_back_rows() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::Arc;
    let (_temp, state, mut store) = fixture(false);
    let path = state.join(format!(
        "{:x}.json",
        Sha256::digest(b"codex/example/search")
    ));
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["last_message"] = json!("needle snapshot");
    record["last_event_at"] = json!(43);
    fs::write(&path, record.to_string()).unwrap();
    let identity = Identity {
        name: "codex/example/search".into(),
        run_id: "fixture-run".into(),
        conversation_id: record["conversation_id"].as_str().unwrap().into(),
        archive_id: String::new(),
    };
    let budget = || Budget {
        deadline: Instant::now() + Duration::from_secs(2),
        ..budget(128)
    };
    let database = state.join("content-search-v1/index.sqlite3");
    let durable = || {
        let other = rusqlite::Connection::open_with_flags(
            &database,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let count = |table: &str| -> i64 {
            other
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        (count("messages"), count("input_cursors"))
    };
    let inserted = Arc::new(AtomicUsize::new(0));
    let armed = Arc::new(AtomicBool::new(false));
    let (count, arm, fire) = (inserted.clone(), armed.clone(), armed.clone());
    store.index.connection_mut().update_hook(Some(
        move |action: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
            if action == rusqlite::hooks::Action::SQLITE_INSERT
                && table == "messages"
                && count.fetch_add(1, SeqCst) == 6
            {
                arm.store(true, SeqCst);
            }
        },
    )).unwrap();
    store
        .index
        .connection_mut()
        .progress_handler(1, Some(move || fire.swap(false, SeqCst))).unwrap();
    let cancelled = store.step(
        &state,
        std::slice::from_ref(&identity),
        &budget(),
        &AtomicBool::new(false),
    );
    store
        .index
        .connection_mut()
        .progress_handler(1, None::<fn() -> bool>).unwrap();
    store
        .index
        .connection_mut()
        .update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>).unwrap();
    assert!(inserted.load(SeqCst) >= 7, "the snapshot put never ran");
    assert!(store.index.connection().is_autocommit());
    assert!(cancelled.is_err(), "the cancelled step reported success");
    let (messages, cursors) = durable();
    assert_eq!(
        cursors, 0,
        "cursor persisted past {} rolled-back rows (durable rows: {messages})",
        6
    );
    for _ in 0..32 {
        store
            .step(
                &state,
                std::slice::from_ref(&identity),
                &budget(),
                &AtomicBool::new(false),
            )
            .unwrap();
        if durable().0 == 7 {
            break;
        }
    }
    assert_eq!(
        store.index.query("needle", 100, None).unwrap().hits.len(),
        7
    );
}

#[test]
fn large_private_history_does_not_remain_permanently_pending() {
    let (_temp, state, mut store) = fixture(false);
    let path = state.join(format!(
        "{:x}.json",
        Sha256::digest(b"codex/example/search")
    ));
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["shell_jobs"] = json!({"job":{"output":"x".repeat(9 << 20)}});
    fs::write(&path, record.to_string()).unwrap();
    discover(&store, &state);
    for _ in 0..32 {
        store
            .consume(&state, &Budget::interactive(), &AtomicBool::new(false))
            .unwrap();
        if totals(&store).0 == 0 {
            return;
        }
    }
    panic!("large irrelevant job output permanently fences a healthy transcript");
}

#[test]
fn old_evictions_replay_once_without_trusting_a_replaced_transcript() {
    for replace in [false, true] {
        let (_temp, state, mut store) = fixture(true);
        discover(&store, &state);
        consume_until(&mut store, &state, |store| totals(store) == (0, 0));
        assert_eq!(store.index.evict().unwrap(), 6);
        store.index.connection().execute_batch(
            "DELETE FROM meta WHERE key='capacity_replay'; DROP TABLE activity_heads",
        ).unwrap();
        drop(store);
        if replace {
            let path = fs::read_dir(state.parent().unwrap()).unwrap()
                .filter_map(|entry| entry.ok().map(|e| e.path()))
                .find(|path| path.extension().is_some_and(|ext| ext == "jsonl")).unwrap();
            let replacement = path.with_extension("new");
            fs::copy(&path, &replacement).unwrap();
            fs::rename(replacement, path).unwrap();
        }
        let open = || Store::open(&state.join("content-search-v1")).unwrap();
        let mut store = open();
        assert_eq!(store.catalog_status().unwrap()["replay_pending"], true);
        consume_until(&mut store, &state, |store| {
            store.catalog_status().unwrap()["replay_pending"] == false && totals(store).0 == 0
        });
        let hits = store.index.query("needle", 100, None).unwrap().hits;
        assert_eq!(hits.len(), if replace { 0 } else { 6 });
        if !replace {
            assert_eq!(store.index.evict().unwrap(), 6);
            drop(store);
            let store = open();
            assert!(store.index.status().unwrap().evicted);
            assert_eq!(store.catalog_status().unwrap()["replay_pending"], false);
        }
    }
}

#[test]
fn fts_upgrade_fences_legacy_readers_and_rearms_evicted_history_only_once() {
    let (_temp, state, mut store) = fixture(true);
    discover(&store, &state);
    consume_until(&mut store, &state, |store| totals(store) == (0, 0));
    assert_eq!(store.index.evict().unwrap(), 6);
    let binding = |s: &Store| -> String {
        s.index.connection().query_row(
            "SELECT value FROM meta WHERE key='configuration'", [], |r| r.get(0)
        ).unwrap()
    };
    let current = binding(&store);
    let legacy = current.strip_prefix("fts5:").unwrap();
    store.index.connection().execute(
        "UPDATE meta SET value=? WHERE key='configuration'", [legacy]
    ).unwrap();
    drop(store);
    assert!(metadata_cache::open(&state).is_some());
    let open = || Store::open(&state.join("content-search-v1")).unwrap();
    let mut store = open();
    assert_eq!(binding(&store), current);
    assert!(metadata_cache::open(&state).is_some());
    assert_eq!(store.catalog_status().unwrap()["replay_pending"], true);
    consume_until(&mut store, &state, |store| {
        store.catalog_status().unwrap()["replay_pending"] == false && totals(store).0 == 0
    });
    assert_eq!(store.index.query("needle", 20, None).unwrap().hits.len(), 6);
    assert_eq!(store.index.evict().unwrap(), 6);
    drop(store);
    assert_eq!(open().catalog_status().unwrap()["replay_pending"], false);
}

#[test]
fn live_append_jumps_once_then_resumes_regular_work_across_slices() {
    use std::io::Write;
    let (temp, state, mut store) = fixture(false);
    let name = "codex/example/second";
    let conversation = uuid::Uuid::new_v4().to_string();
    let transcript = temp.path().join(format!("{conversation}.jsonl"));
    fs::write(&transcript, concat!(
        r#"{"type":"event_msg","payload":{"type":"agent_message","id":"m1","message":"needle"}}"#,
        "\n"
    )).unwrap();
    fs::write(
        state.join(format!("{:x}.json", Sha256::digest(name))),
        json!({
            "version":1,"name":name,"agent":"codex","run_id":"second",
            "conversation_id":conversation,"transcript":transcript,"cwd":state
        })
        .to_string(),
    )
    .unwrap();
    discover(&store, &state);
    consume_until(&mut store, &state, |store| totals(store) == (0, 2));
    let db = store.index.connection();
    db.execute("UPDATE catalog_queue SET done=0", []).unwrap();
    store.queue_cursor(0).unwrap();
    let rows = store.queue_page(0, Pass::Interactive).unwrap();
    assert_eq!(rows.len(), 2);
    let append = |index: usize, message: &str| {
        let binding: Value = serde_json::from_slice(&fs::read(&rows[index].1).unwrap()).unwrap();
        let line = json!({"type":"event_msg","timestamp":7,"payload":{
            "type":"agent_message","id":"m7","message":message
        }});
        writeln!(
            fs::OpenOptions::new()
                .append(true)
                .open(string(&binding, "transcript"))
                .unwrap(),
            "{line}"
        )
        .unwrap();
    };
    append(1, "priority");
    let cancel = AtomicBool::new(false);
    let page = store
        .publish(&state, "needle", 20, None, &budget(128), &cancel)
        .unwrap();
    assert_eq!(page["results"].as_array().unwrap().len(), 7);
    append(0, "ordinary");
    let hint = |store: &Store| {
        store
            .index
            .connection()
            .query_row(
                "SELECT CAST(value AS INTEGER) FROM meta WHERE key='query_revisit'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .unwrap()
    };
    assert_eq!(hint(&store), Some(rows[1].0));
    let first = store.consume(&state, &budget(1), &cancel).unwrap();
    assert_eq!(first.ingestion.records, 1);
    assert_eq!(
        store.index.query("priority", 10, None).unwrap().hits.len(),
        1
    );
    assert!(store
        .index
        .query("ordinary", 10, None)
        .unwrap()
        .hits
        .is_empty());
    drop(store);
    let mut store = Store::open(&state.join("content-search-v1")).unwrap();
    assert_eq!(hint(&store), Some(0));
    // Another request must not displace the ordinary row after a restart.
    append(1, "priority again");
    store
        .publish(&state, "needle", 20, None, &budget(128), &cancel)
        .unwrap();
    assert_eq!(hint(&store), Some(0));
    let next = store.consume(&state, &budget(1), &cancel).unwrap();
    assert_eq!(next.ingestion.records, 1);
    assert_eq!(
        store.index.query("ordinary", 10, None).unwrap().hits.len(),
        1
    );
    assert_eq!(hint(&store), None);
}
