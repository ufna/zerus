use super::*;

fn index() -> Index {
    Index::new(Connection::open_in_memory().unwrap(), DEFAULT_FILE_BYTES).unwrap()
}
fn target(run: &str, archive: bool) -> Target {
    Target {
        name: "codex/example/search".into(),
        run_id: run.into(),
        conversation_id: format!("conversation-{run}"),
        archive_id: if archive {
            "10000000-0000-4000-8000-000000000001".into()
        } else {
            String::new()
        },
        agent: "codex".into(),
        cwd: "/work/example".into(),
        archived_at: if archive { 42.0 } else { 0.0 },
    }
}
fn message(id: usize, text: &str) -> Message {
    Message {
        id: format!("message-{id}"),
        at: id as f64,
        role: Role::Assistant,
        kind: "AgentMessage".into(),
        source: "codex_transcript".into(),
        seq: 0,
        text: text.into(),
    }
}
fn fill(index: &mut Index, key: &str, start: usize, count: usize, text: &str) {
    for chunk in (start..start + count)
        .collect::<Vec<_>>()
        .chunks(BATCH_DOCUMENTS)
    {
        index
            .ingest(
                key,
                &chunk.iter().map(|i| message(*i, text)).collect::<Vec<_>>(),
            )
            .unwrap();
    }
}

#[test]
fn unchanged_source_pages_skip_writes_and_still_reject_retired_sources() {
    let index = index();
    let source = target("one", false);
    let key = index.register(&source).unwrap();
    index.catalog_ready(true).unwrap();
    let changes = index.connection().total_changes();
    assert_eq!(index.register(&source).unwrap(), key);
    index.source_progress(&key, false, false).unwrap();
    index.catalog_ready(true).unwrap();
    assert_eq!(index.connection().total_changes(), changes);

    index.source_progress(&key, true, false).unwrap();
    assert!(index.connection().total_changes() > changes);
    index.retire(&key).unwrap();
    assert!(index.source_progress(&key, true, false).is_err());
    assert!(index.source_progress("missing", false, false).is_err());
    assert!(index.register(&source).is_err());
}

#[test]
fn unicode_literal_substrings_match_regex_simple_case_folding() {
    let mut index = index();
    let key = index.register(&target("one", false)).unwrap();
    index
        .ingest(
            &key,
            &[message(
                1,
                "МИГРАЦИЯ / ſource / Kelvin / ςigma / emoji 🦀🦀 / literal [.*]",
            )],
        )
        .unwrap();
    for query in ["миграция", "SOURCE", "kelvin", "ΣIGMA", "🦀🦀", "[.*]"] {
        let result = index.query(query, 100, None).unwrap();
        assert_eq!(result.hits.len(), 1, "{query}");
        assert!(
            !result.hits[0].message.text[result.hits[0].match_start..result.hits[0].match_end]
                .is_empty()
        );
    }
    assert!(index.query(".*absent", 100, None).unwrap().hits.is_empty());
    assert!(index.query("a", 100, None).is_err());
    assert!(index.query("a\nb", 100, None).is_err());
}

#[test]
fn cursor_is_query_limit_database_and_snapshot_bound() {
    let mut index = index();
    let key = index.register(&target("one", false)).unwrap();
    fill(&mut index, &key, 1, 12, "needle");
    let first = index.query("needle", 4, None).unwrap();
    assert_eq!(
        first
            .hits
            .iter()
            .map(|h| h.message.id.as_str())
            .collect::<Vec<_>>(),
        ["message-12", "message-11", "message-10", "message-9"]
    );
    let cursor = first.next_cursor.as_deref().unwrap();
    // Both newer and backdated insertions are excluded from this snapshot.
    index
        .ingest(&key, &[message(1000, "needle"), message(0, "needle")])
        .unwrap();
    let second = index.query("needle", 4, Some(cursor)).unwrap();
    assert_eq!(
        second
            .hits
            .iter()
            .map(|h| h.message.id.as_str())
            .collect::<Vec<_>>(),
        ["message-8", "message-7", "message-6", "message-5"]
    );
    let third = index
        .query("needle", 4, second.next_cursor.as_deref())
        .unwrap();
    assert_eq!(third.hits.len(), 4);
    // A later backdated candidate may require an empty final bounded page.
    let last = index
        .query("needle", 4, third.next_cursor.as_deref())
        .unwrap();
    assert!(last.hits.is_empty());
    assert!(last.next_cursor.is_none());
    assert!(index.query("NEEDLE", 4, Some(cursor)).is_err());
    assert!(index.query("needle", 5, Some(cursor)).is_err());
    assert!(super::tests::index()
        .query("needle", 4, Some(cursor))
        .is_err());
    assert!(index.query("needle", 4, Some("malformed")).is_err());
}

#[test]
fn a_partial_page_keeps_one_cursor_identity_and_does_not_skip_unconsumed_hits() {
    let mut index = index();
    let key = index.register(&target("one", false)).unwrap();
    fill(&mut index, &key, 1, 6, "needle");
    let start = index.start_cursor("needle", 4).unwrap();
    let first = index.query_part("needle", 4, 1, Some(&start)).unwrap();
    assert_eq!(first.hits[0].message.id, "message-6");
    let second = index
        .query_part("needle", 4, 2, first.next_cursor.as_deref())
        .unwrap();
    assert_eq!(
        second
            .hits
            .iter()
            .map(|h| h.message.id.as_str())
            .collect::<Vec<_>>(),
        ["message-5", "message-4"]
    );
    let third = index
        .query_part("needle", 4, 3, second.next_cursor.as_deref())
        .unwrap();
    assert_eq!(
        third
            .hits
            .iter()
            .map(|h| h.message.id.as_str())
            .collect::<Vec<_>>(),
        ["message-3", "message-2", "message-1"]
    );
    assert!(third.next_cursor.is_none());
    assert!(index.query_part("needle", 4, 0, Some(&start)).is_err());
}

#[test]
fn common_grams_and_hidden_rows_cannot_scan_beyond_a_page() {
    let mut index = index();
    let key = index.register(&target("one", false)).unwrap();
    fill(&mut index, &key, 1, 300, "ab ac ab");
    let first = index.query("ab ab", 100, None).unwrap();
    assert_eq!(first.candidates, CANDIDATES);
    assert!(first.hits.is_empty());
    let second = index
        .query("ab ab", 100, first.next_cursor.as_deref())
        .unwrap();
    assert_eq!(second.candidates, CANDIDATES);
    index.retire(&key).unwrap();
    let last = index
        .query("ab ab", 100, second.next_cursor.as_deref())
        .unwrap();
    assert!(last.hits.is_empty());
    assert_eq!(last.candidates, 44);
    assert!(last.next_cursor.is_none());
}

#[test]
fn retirement_hides_content_immediately_purges_boundedly_and_fences_old_producers() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("index.sqlite3");
    let mut index = Index::new(Connection::open(&path).unwrap(), DEFAULT_FILE_BYTES).unwrap();
    let archived = target("archive", true);
    let live = target("live", false);
    let archived_key = index.register(&archived).unwrap();
    let live_key = index.register(&live).unwrap();
    fill(
        &mut index,
        &archived_key,
        1,
        70,
        "needle disposable public text",
    );
    fill(&mut index, &live_key, 1, 1, "needle live");
    index.retire(&archived_key).unwrap();
    let page = index.query("needle", 100, None).unwrap();
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].target, live);
    assert_eq!(index.status().unwrap().sources, 1);
    assert!(index
        .ingest(&archived_key, &[message(100, "delayed needle")])
        .is_err());
    assert!(index.register(&archived).is_err());
    assert!(index.purge(&live_key).is_err());
    assert_eq!(index.purge(&archived_key).unwrap(), 32);
    assert_eq!(index.purge(&archived_key).unwrap(), 32);
    assert_eq!(index.purge(&archived_key).unwrap(), 6);
    assert_eq!(index.purge(&archived_key).unwrap(), 0);
    assert_eq!(index.status().unwrap().messages, 1);
    drop(index);
    // secure_delete removes payload bytes, including from reusable free pages.
    assert!(!std::fs::read(&path)
        .unwrap()
        .windows(b"disposable public text".len())
        .any(|w| w == b"disposable public text"));
    let reopened = Index::new(Connection::open(path).unwrap(), DEFAULT_FILE_BYTES).unwrap();
    assert!(reopened.register(&archived).is_err());
    assert_eq!(reopened.query("needle", 100, None).unwrap().hits.len(), 1);
}

#[test]
fn coverage_and_constant_size_counters_do_not_claim_completeness() {
    let mut index = index();
    assert_eq!(index.status().unwrap().state, "cold");
    let key = index.register(&target("one", false)).unwrap();
    assert_eq!(index.status().unwrap().state, "indexing");
    index.catalog_ready(true).unwrap();
    index.source_progress(&key, false, true).unwrap();
    assert_eq!(index.status().unwrap().state, "partial");
    index.source_progress(&key, true, false).unwrap();
    assert_eq!(index.status().unwrap().state, "ready");
    let value = message(1, "needle");
    assert_eq!(index.ingest(&key, std::slice::from_ref(&value)).unwrap(), 1);
    assert_eq!(index.ingest(&key, &[value]).unwrap(), 0);
    assert_eq!(index.status().unwrap().messages, 1);
    assert_eq!(index.evict().unwrap(), 1);
    assert_eq!(index.status().unwrap().messages, 0);
    assert_eq!(index.status().unwrap().state, "partial");
    index.catalog_ready(false).unwrap();
    assert!(index.status().unwrap().evicted);
}

#[test]
fn failed_batches_do_not_commit_partial_text_and_replacement_keeps_one_message() {
    let mut index = index();
    let key = index.register(&target("one", false)).unwrap();
    let oversized = message(2, &"x".repeat(DOCUMENT_BYTES + 1));
    assert!(index
        .ingest(&key, &[message(1, "needle"), oversized])
        .is_err());
    assert_eq!(index.status().unwrap().messages, 0);
    assert!(index
        .ingest(&key, &vec![message(1, "needle"); BATCH_DOCUMENTS + 1])
        .is_err());
    index.ingest(&key, &[message(1, "old needle")]).unwrap();
    index.ingest(&key, &[message(1, "new needle")]).unwrap();
    let page = index.query("needle", 100, None).unwrap();
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].message.text, "new needle");
    assert!(index
        .query("old needle", 100, None)
        .unwrap()
        .hits
        .is_empty());
}

#[test]
fn file_size_is_hard_capped_and_eviction_reuses_pages() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("index.sqlite3");
    let mut index = Index::new(Connection::open(&path).unwrap(), MIN_FILE_BYTES).unwrap();
    let key = index.register(&target("one", false)).unwrap();
    let large = "needle public text ".repeat(6000);
    let mut full = false;
    for id in 0..100 {
        if index.ingest(&key, &[message(id, &large)]).is_err() {
            full = true;
            break;
        }
    }
    assert!(full);
    let status = index.status().unwrap();
    assert!(status.file_bytes <= status.file_cap_bytes);
    assert!(std::fs::metadata(&path).unwrap().len() <= MIN_FILE_BYTES);
    assert!(index.evict().unwrap() > 0);
    index.ingest(&key, &[message(1000, &large)]).unwrap();
    assert!(index.status().unwrap().file_bytes <= MIN_FILE_BYTES);
    assert_eq!(index.status().unwrap().state, "partial");
}

#[test]
fn large_catalog_plans_bound_candidate_source_and_purge_lookups() {
    let mut index = index();
    let key = index.register(&target("one", false)).unwrap();
    // 30,000 indexed rows: the query plan must not depend on catalog size.
    fill(&mut index, &key, 1, 30_000, "common public message");
    // Source lookup must remain indexed with tens of thousands of sessions too.
    let tx = index.db.transaction().unwrap();
    for i in 0..30_000 {
        let target = target(&format!("catalog-{i}"), false);
        tx.execute(
            "INSERT INTO sources VALUES(?,?,1,1,0)",
            params![
                target.key().unwrap(),
                serde_json::to_string(&target).unwrap()
            ],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    assert_eq!(index.status().unwrap().sources, 30_001);
    for sql in fts::MESSAGES.queries() {
        let mut statement = index
            .db
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let rows = statement.raw_query();
        let plan = rows
            .mapped(|r| r.get::<_, String>(3))
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join("\n");
        println!("{plan}");
        assert!(!plan.contains("TEMP B-TREE"));
        if sql.contains("CROSS JOIN") {
            assert!(plan.contains("VIRTUAL TABLE INDEX") && plan.contains("M1<"));
            assert!(plan.contains("SEARCH o USING INTEGER PRIMARY KEY"));
        } else {
            assert!(plan.contains("SEARCH grams USING PRIMARY KEY") && plan.contains("gram=?"));
        }
    }
    let purge_plan: Vec<String> = index
        .db
        .prepare(
            "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE source=? ORDER BY message LIMIT 32",
        )
        .unwrap()
        .query_map([key], |r| r.get(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    println!("purge query plan: {purge_plan:?}");
    assert!(purge_plan
        .iter()
        .any(|line| line.contains("COVERING INDEX sqlite_autoindex_messages_1 (source=?)")));
    assert!(!purge_plan.iter().any(|line| line.contains("TEMP B-TREE")));
    let page = index.query("commmon", 100, None).unwrap();
    assert_eq!(page.candidates, CANDIDATES);
    assert!(page.next_cursor.is_some());
}

#[test]
fn a_full_batch_inside_a_caller_transaction_rolls_back_alone() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("index.sqlite3");
    let mut index = Index::new(Connection::open(&path).unwrap(), MIN_FILE_BYTES).unwrap();
    let key = index.register(&target("one", false)).unwrap();
    let large = "needle public text ".repeat(6000);
    index.db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let mut stored = 0;
    let mut full = false;
    for id in 0..100 {
        match index.ingest(&key, &[message(id, &large)]) {
            Ok(_) => stored += 1,
            Err(error) => {
                assert!(
                    matches!(error.downcast_ref::<rusqlite::Error>(),
                        Some(rusqlite::Error::SqliteFailure(code, _)) if code.code == rusqlite::ErrorCode::DiskFull),
                    "{error}"
                );
                full = true;
                break;
            }
        }
    }
    assert!(full && stored > 0);
    // Only the failed batch was undone; the caller's transaction is still open
    // and eviction inside it makes room for the next batch.
    assert!(!index.db.is_autocommit());
    assert!(index.evict().unwrap() > 0);
    index.ingest(&key, &[message(1000, &large)]).unwrap();
    index.db.execute_batch("COMMIT").unwrap();
    assert!(std::fs::metadata(&path).unwrap().len() <= MIN_FILE_BYTES);
    assert_eq!(index.status().unwrap().state, "partial");
    assert!(!index.query("needle", 1, None).unwrap().hits.is_empty());
}

#[test]
fn public_consumer_resumes_v1_parts_and_only_publishes_the_complete_message() {
    use consumer::{part_window, Allowance, Delivery};
    use std::{
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    let mut index = index();
    let key = index.register(&target("worker", false)).unwrap();
    let original = message(1, &("needle ".to_owned() + &"x".repeat(DOCUMENT_BYTES)));
    let fingerprint = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(1, &key, &original)).unwrap())
    );
    let (end, next) = part_window(&original.text, 0).unwrap();
    let mut header = original.clone();
    header.text.truncate(end);
    index
        .ingest_part(
            &key,
            &header,
            Part {
                fingerprint: &fingerprint,
                start: 0,
                next,
                total: original.text.len(),
            },
        )
        .unwrap();

    let cancel = AtomicBool::new(false);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut first = Allowance::new(1, deadline, &cancel);
    assert_eq!(
        index.consume(&key, original.clone(), &mut first).unwrap(),
        Delivery::Paused
    );
    assert_eq!(first.used(), 1);
    let receipt = || {
        index
            .part_offset(&key, &original.id, &fingerprint, original.text.len())
            .unwrap()
            .unwrap()
    };
    assert!(receipt() > next);
    assert!(index.query("needle", 5, None).unwrap().hits.is_empty());
    let mut rest = Allowance::new(32, deadline, &cancel);
    assert_eq!(
        index.consume(&key, original.clone(), &mut rest).unwrap(),
        Delivery::Complete
    );
    assert_eq!(
        index.consume(&key, original, &mut rest).unwrap(),
        Delivery::Complete
    );
    assert_eq!(index.query("needle", 5, None).unwrap().hits.len(), 1);
}

#[test]
fn revoked_or_spent_slices_cannot_publish_and_replayed_snapshots_leave_room() {
    use consumer::{Allowance, Delivery};
    use std::{
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    let mut index = index();
    let key = index.register(&target("worker", false)).unwrap();
    let cancel = AtomicBool::new(false);
    let revoked = AtomicBool::new(true);
    let now = Instant::now();
    let deadline = now + Duration::from_secs(30);
    let mut prompt = message(1, "question");
    prompt.source = "snapshot".into();
    for mut blocked in [
        Allowance::new(0, deadline, &cancel),
        Allowance::new(1, now, &cancel),
        Allowance::new(1, deadline, &revoked),
    ] {
        assert_eq!(
            index.consume(&key, prompt.clone(), &mut blocked).unwrap(),
            Delivery::Paused
        );
        assert_eq!(blocked.used(), 0);
    }
    assert_eq!(index.status().unwrap().messages, 0);
    let mut first = Allowance::new(1, deadline, &cancel);
    assert_eq!(
        index.consume(&key, prompt.clone(), &mut first).unwrap(),
        Delivery::Complete
    );
    let mut second = Allowance::new(1, deadline, &cancel);
    assert_eq!(
        index.consume(&key, prompt, &mut second).unwrap(),
        Delivery::Complete
    );
    assert_eq!(second.used(), 0);
    assert_eq!(
        index
            .consume(&key, message(2, "reply"), &mut second)
            .unwrap(),
        Delivery::Complete
    );
    assert_eq!(second.used(), 1);
    assert_eq!(index.status().unwrap().messages, 2);
}

#[test]
fn an_out_of_range_part_receipt_cannot_complete_a_delivery() {
    use consumer::{Allowance, Delivery};
    use std::{
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    let mut index = index();
    let key = index.register(&target("worker", false)).unwrap();
    let original = message(1, &"x".repeat(DOCUMENT_BYTES + 1));
    let cancel = AtomicBool::new(false);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut slice = Allowance::new(1, deadline, &cancel);
    assert_eq!(
        index.consume(&key, original.clone(), &mut slice).unwrap(),
        Delivery::Paused
    );
    index
        .connection()
        .execute("UPDATE message_groups SET next_offset=total+1", [])
        .unwrap();
    let mut retry = Allowance::new(1, deadline, &cancel);
    assert!(index.consume(&key, original, &mut retry).is_err());
    assert_eq!(retry.used(), 0);
    assert_eq!(index.status().unwrap().messages, 0);
}

#[test]
fn selective_pair_finds_an_old_phrase_behind_thousands_of_common_prefixes() {
    let mut index = index();
    let key = index.register(&target("one", false)).unwrap();
    fill(&mut index, &key, 1, 2, "Боты Думдога");
    fill(&mut index, &key, 3, 3000, "Боты для поиска");
    let page = index.query("боты думдога", 1, None).unwrap();
    assert_eq!(page.candidates, 1);
    assert_eq!(page.hits[0].message.id, "message-2");
    let cursor = page.next_cursor.unwrap();
    // Inserting more postings must not change this cursor's anchor.
    fill(&mut index, &key, 3003, 20, "Думдога");
    let page = index.query("боты думдога", 1, Some(&cursor)).unwrap();
    assert_eq!(page.hits[0].message.id, "message-1");
    assert_eq!(page.candidates, 1);
    assert_eq!(index.query("боты ㊙", 1, None).unwrap().candidates, 0);
}

#[test]
fn ordinary_writes_cannot_consume_the_startup_schema_reserve() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("index.sqlite3");
    let open = || Index::new(Connection::open(&path).unwrap(), MIN_FILE_BYTES).unwrap();
    let mut index = open();
    index.finish_schema().unwrap();
    let key = index.register(&target("one", false)).unwrap();
    let large = "public needle ".repeat(6000);
    for id in 0..100 {
        if index.ingest(&key, &[message(id, &large)]).is_err() {
            break;
        }
    }
    let status = index.status().unwrap();
    assert!(status.file_bytes <= index.data_limit());
    assert!(status.messages > 0);
    drop(index);
    let mut index = open();
    index
        .db
        .execute_batch("CREATE TABLE new_heads(id TEXT PRIMARY KEY, version INTEGER)")
        .unwrap();
    index.finish_schema().unwrap();
    assert_eq!(index.status().unwrap().messages, status.messages);
    assert!(index.reclaim_if_needed().unwrap());
    assert!(!index.reclaim_if_needed().unwrap());
    index.ingest(&key, &[message(1000, &large)]).unwrap();
    assert!(index.status().unwrap().file_bytes <= MIN_FILE_BYTES);
}

#[test]
fn legacy_upgrade_resumes_across_readers_and_restores_after_failed_conversion() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("migration.sqlite3");
    let open = || Index::new(Connection::open(&path).unwrap(), DEFAULT_FILE_BYTES).unwrap();
    let mut index = open();
    let key = index.register(&target("legacy", false)).unwrap();
    // Start from the old layout, including an already published multipart hit.
    let text = "Я🌍";
    let mut part = message(99, text);
    part.at = 20.0;
    index
        .ingest_part(
            &key,
            &part,
            Part {
                fingerprint: &"a".repeat(64),
                start: 0,
                next: text.len(),
                total: text.len(),
            },
        )
        .unwrap();
    index
        .db
        .execute_batch(
            "DROP TRIGGER terms_delete; DROP TRIGGER part_terms_delete;
        DROP TABLE terms; DROP TABLE part_terms; DROP TABLE terms_order;
        DROP TABLE part_terms_order; DROP TABLE fts_migration;",
        )
        .unwrap();
    let pair = grams(text).pop_first().unwrap();
    index
        .db
        .execute("INSERT INTO part_grams VALUES(?,20,1,1)", [&pair])
        .unwrap();
    for i in 1..=35 {
        let m = message(i, text);
        index
            .db
            .execute(
                "INSERT INTO messages(source,message,body) VALUES(?,?,?)",
                params![key, m.id, serde_json::to_string(&m).unwrap()],
            )
            .unwrap();
        index
            .db
            .execute("INSERT INTO grams VALUES(?,?,?)", params![pair, m.at, i])
            .unwrap();
    }
    drop(index);
    let mut writer = open();
    let reader = open();
    let read = |cursor: Option<&str>| reader.query("я🌍", 7, cursor).unwrap();
    let mut page = read(None);
    let mut results = Vec::new();
    let mut save = |page: Page| {
        results.extend(page.hits.into_iter().map(|h| h.message.id));
        page.next_cursor
    };
    let mut next = save(page);
    assert!(writer.migrate_page().unwrap()); // parts first
    writer
        .db
        .execute_batch(
            "CREATE TRIGGER interrupt BEFORE DELETE ON grams
        WHEN old.id=3 BEGIN SELECT RAISE(ABORT,'interrupt conversion'); END;",
        )
        .unwrap();
    assert!(writer.migrate_page().is_err());
    assert_eq!(
        reader
            .db
            .query_row("SELECT count(*) FROM terms_order", [], |r| r
                .get::<_, usize>(0))
            .unwrap(),
        0
    );
    writer.db.execute_batch("DROP TRIGGER interrupt").unwrap();
    assert!(writer.migrate_page().unwrap());
    assert!(writer.migration_pending().unwrap());
    drop(writer);
    let mut writer = open();
    // A new backdated hit between the converted and unconverted ranges must
    // be available immediately, yet excluded from the saved cursor.
    let mut late = message(100, text);
    late.at = 17.5;
    writer.ingest(&key, &[late]).unwrap();
    assert_eq!(reader.query(text, 100, None).unwrap().hits.len(), 37);
    while let Some(cursor) = next {
        page = read(Some(&cursor));
        next = save(page);
        writer.migrate_page().unwrap();
    }
    assert!(!writer.migration_pending().unwrap());
    let mut expected: Vec<_> = (1..=35).rev().map(|i| message(i, text).id).collect();
    expected.insert(16, part.id);
    assert_eq!(results, expected);
    assert_eq!(
        writer
            .db
            .query_row(
                "SELECT (SELECT count(*) FROM grams)+(SELECT count(*) FROM part_grams)",
                [],
                |r| r.get::<_, usize>(0)
            )
            .unwrap(),
        0
    );
    writer.retire(&key).unwrap();
    while writer.purge(&key).unwrap() > 0 {}
    for table in ["terms", "part_terms"] {
        let sql = format!("SELECT count(*) FROM {table}(?)");
        assert_eq!(
            writer
                .db
                .query_row(&sql, ["d0aff09f8c8d"], |r| r.get::<_, usize>(0))
                .unwrap(),
            0
        );
    }
}

#[test]
fn interleaved_backdates_equal_times_and_dense_ranges_keep_logical_order() {
    let mut index = index();
    let key = index.register(&target("dense", false)).unwrap();
    let mut expected = Vec::new();
    for i in 1..=305 {
        let mut m = message(i, "[?");
        // Consecutive floats leave no slot between the first two documents.
        m.at = match i {
            1 | 3 => 1.0,
            2 => f64::from_bits(1.0f64.to_bits() + 1),
            4 => 0.0,
            5 => 2.0,
            _ => 1.5,
        };
        index.ingest(&key, std::slice::from_ref(&m)).unwrap();
        expected.push((m.at, i, m.id));
    }
    assert_eq!(
        index
            .db
            .query_row("SELECT COUNT(*) FROM grams", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    expected.sort_by(|a, b| b.partial_cmp(a).unwrap());
    let mut results = Vec::new();
    let mut cursor = None;
    loop {
        let p = index.query("[?", 13, cursor.as_deref()).unwrap();
        results.extend(p.hits.into_iter().map(|h| h.message.id));
        cursor = p.next_cursor;
        if cursor.is_none() {
            break;
        }
        assert!(results.len() <= 305);
    }
    assert_eq!(
        results,
        expected.into_iter().map(|m| m.2).collect::<Vec<_>>()
    );
}

#[test]
fn replacement_and_retirement_erase_the_actual_fts_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("erase.sqlite3");
    let mut index = Index::new(Connection::open(&path).unwrap(), DEFAULT_FILE_BYTES).unwrap();
    let key = index.register(&target("erase", false)).unwrap();
    let count = |db: &Connection| {
        db.query_row("SELECT count(*) FROM terms('f09fa680f09fa680')", [], |r| {
            r.get::<_, usize>(0)
        })
        .unwrap()
    };
    index.ingest(&key, &[message(1, "🦀🦀")]).unwrap();
    assert_eq!(count(&index.db), 1);
    index.ingest(&key, &[message(1, "ab")]).unwrap();
    assert_eq!(count(&index.db), 0);
    index.ingest(&key, &[message(1, "🦀🦀")]).unwrap();
    index.retire(&key).unwrap();
    assert_eq!(count(&index.db), 1);
    assert!(index.query("🦀🦀", 1, None).unwrap().hits.is_empty());
    index.purge(&key).unwrap();
    assert_eq!(count(&index.db), 0);
    drop(index);
    let bytes = std::fs::read(path).unwrap();
    assert!(!bytes.windows(16).any(|s| s == b"f09fa680f09fa680"));
}
