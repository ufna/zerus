use super::*;
use rusqlite::StatementStatus;

#[test]
fn one_activity_page_seeks_only_the_requested_range_in_a_busy_fleet() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
        CREATE INDEX events_session ON events(name,conversation,seq);
        WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<50000)
        INSERT INTO events SELECT i,'session-'||(i%10000),'conversation-'||(i%10000),'{}' FROM n;",
    )
    .unwrap();
    for (sql, expected) in [(SEEK, [20019, 30019]), (PREVIOUS, [10019, 19])] {
        let mut statement = db.prepare(sql).unwrap();
        let seqs = statement
            .query_map(params!["session-19", "conversation-19", 15000, 2], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(seqs, expected);
        assert_eq!(statement.get_status(StatementStatus::FullscanStep), 0);
        assert_eq!(statement.get_status(StatementStatus::Sort), 0);
        assert!(statement.get_status(StatementStatus::VmStep) < 100);
    }
}

fn fixture(indexed: bool) -> (tempfile::TempDir, Connection, Value) {
    let dir = tempfile::tempdir().unwrap();
    let db = Connection::open(dir.path().join("events.sqlite3")).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=DELETE;
        CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);",
    )
    .unwrap();
    if indexed {
        db.execute_batch("CREATE INDEX events_session ON events(name,conversation,seq);")
            .unwrap();
    }
    for (i, id) in [
        "current", "foreign", "before", "current", "before", "current", "current",
    ]
    .iter()
    .enumerate()
    {
        let seq = i + 1;
        let name = if seq == 6 { "other" } else { "original" };
        let row = json!({"at":seq,"type":"AgentMessage","message_id":format!("row-{seq}"),
            "detail":format!("needle {seq}"),"run_id":"prior-run","permission":"private"});
        db.execute(
            "INSERT INTO events VALUES(?,?,?,?)",
            params![seq, name, id, row.to_string()],
        )
        .unwrap();
    }
    let record = json!({"name":"codex/example/renamed","journal_name":"original","agent":"codex",
        "run_id":"current-run","conversation_id":"current","cleared_conversations":["before","before"]});
    (dir, db, record)
}

fn indexed(state: &Path) -> Journal {
    Journal::indexed(state, Instant::now() + Duration::from_secs(2), &mut 0)
        .unwrap()
        .unwrap()
}

fn keys(grant: &mut Grant<'_>, limit: usize) -> (Vec<u64>, Receipt) {
    let mut seqs = Vec::new();
    let receipt = grant
        .dispatch(limit, PAGE_BYTES, |fact| {
            let Fact::Public(message, run) = fact else {
                panic!("expected a projected message")
            };
            assert_eq!(message.source, "journal");
            assert_eq!(message.role, Role::Assistant);
            assert_eq!(message.text, format!("needle {}", message.seq));
            assert_eq!(message.id, format!("row-{}", message.seq));
            assert!(!serde_json::to_string(&message).unwrap().contains("private"));
            if let Some(run) = run {
                assert_eq!(run, "prior-run");
            }
            seqs.push(message.seq);
            Ok(Ack::Advance)
        })
        .unwrap();
    (seqs, receipt)
}

#[test]
fn separate_grants_reject_cross_consumer_and_stale_scope_and_ack_only_a_prefix() {
    let (dir, writer, record) = fixture(true);
    let cancel = AtomicBool::new(false);
    let key = search_index::record_target(&record).key().unwrap();
    let regex = Regex::new("needle").unwrap();
    let mut reader = indexed(dir.path());
    assert!(reader.search_grant(&record, &regex).is_err());
    assert!(reader
        .index_grant(&record, "wrong", &cancel, 0, None)
        .is_err());
    let mut grant = reader.index_grant(&record, &key, &cancel, 0, None).unwrap();
    let mut count = 0;
    let receipt = grant
        .dispatch(5, PAGE_BYTES, |fact| {
            // Consumers run after the read transaction has ended.
            writer.execute_batch("BEGIN EXCLUSIVE; ROLLBACK;").unwrap();
            assert!(matches!(fact, Fact::Public(_, None)));
            count += 1;
            Ok(if count == 2 { Ack::Retry } else { Ack::Advance })
        })
        .unwrap();
    assert!(receipt.more);
    let (seq, scope, replay) = grant.checkpoint();
    assert_eq!(seq, 1);
    assert!(!replay);
    let scope = scope.to_owned();
    drop(grant);
    let mut grant = reader
        .index_grant(&record, &key, &cancel, seq, Some(&scope))
        .unwrap();
    assert_eq!(keys(&mut grant, 3).0, [3, 4, 5]);
    drop(grant);
    let mut changed = record.clone();
    changed["cleared_conversations"] = json!([]);
    let mut changed_grant = reader
        .index_grant(&changed, &key, &cancel, seq, Some(&scope))
        .unwrap();
    assert!(changed_grant.checkpoint().2);
    assert_eq!(keys(&mut changed_grant, 3).0, [1, 4, 7]);
    drop(changed_grant);
    let mut legacy = Journal::legacy(dir.path(), std::slice::from_ref(&record))
        .unwrap()
        .unwrap();
    assert!(legacy.index_grant(&record, &key, &cancel, 0, None).is_err());
    assert!(legacy.search_grant(&changed, &regex).is_err());
    changed = record.clone();
    changed["run_id"] = json!("unrelated");
    assert!(legacy.search_grant(&changed, &regex).is_err());
}

#[test]
fn revocation_in_sql_or_during_delivery_and_between_pages_is_final_and_local() {
    let (dir, _writer, record) = fixture(true);
    let regex = Regex::new("needle").unwrap();
    let mut reader = Journal::legacy(dir.path(), std::slice::from_ref(&record))
        .unwrap()
        .unwrap();
    let mut grant = reader.search_grant(&record, &regex).unwrap();
    let old = grant.revocation();
    let during_read = old.clone();
    grant
        .reader
        .db
        .progress_handler(
            1,
            Some(move || {
                during_read.revoke();
                true
            }),
        )
        .unwrap();
    let result = grant.dispatch(5, PAGE_BYTES, |_| {
        panic!("revoked SQL read published a row")
    });
    assert!(matches!(result, Err(ReadError::Revoked)));
    assert_eq!(grant.position, None);
    drop(grant);
    let mut grant = reader.search_grant(&record, &regex).unwrap();
    let during_delivery = grant.revocation();
    let mut seen = Vec::new();
    let result = grant.dispatch(5, PAGE_BYTES, |fact| {
        let Fact::Public(message, Some(run)) = fact else {
            panic!("missing projected run")
        };
        assert_eq!(run, "prior-run");
        seen.push(message.seq);
        if seen.len() == 2 {
            during_delivery.revoke();
        }
        Ok(Ack::Advance)
    });
    assert!(matches!(result, Err(ReadError::Revoked)));
    assert_eq!(seen, [7, 5]);
    assert_eq!(grant.position, Some(7));
    drop(grant);
    let mut grant = reader.search_grant(&record, &regex).unwrap();
    old.revoke();
    during_delivery.revoke();
    assert_eq!(keys(&mut grant, 2).0, [7, 5]);
    let used = grant.bytes_read();
    grant.revocation().revoke();
    let result = grant.dispatch(3, PAGE_BYTES, |_| panic!("revoked grant resumed"));
    assert!(matches!(result, Err(ReadError::Revoked)));
    assert_eq!(grant.bytes_read(), used);
    assert_eq!(grant.position, Some(5));
}

#[test]
fn newest_first_search_ignores_appends_and_reports_retention_under_both_schemas() {
    let regex = Regex::new("needle").unwrap();
    for indexed in [true, false] {
        let (dir, writer, record) = fixture(indexed);
        let mut reader = Journal::legacy(dir.path(), std::slice::from_ref(&record))
            .unwrap()
            .unwrap();
        let mut grant = reader.search_grant(&record, &regex).unwrap();
        let (first, receipt) = keys(&mut grant, 2);
        assert_eq!(first, [7, 5]);
        assert!(receipt.more && !receipt.gap);
        writer
            .execute(
                "INSERT INTO events SELECT 8,name,conversation,payload FROM events WHERE seq=7",
                [],
            )
            .unwrap();
        assert_eq!(keys(&mut grant, 1).0, [4]);
        writer
            .execute("DELETE FROM events WHERE seq<4", [])
            .unwrap();
        let (last, receipt) = keys(&mut grant, 2);
        assert!(last.is_empty());
        assert!(receipt.gap && !receipt.more);
    }
}

#[cfg(unix)]
#[test]
fn replacing_a_journal_between_pages_cannot_continue_the_old_grant() {
    let (dir, _writer, record) = fixture(true);
    let (other, _replacement, _) = fixture(true);
    let regex = Regex::new("needle").unwrap();
    let mut reader = Journal::legacy(dir.path(), std::slice::from_ref(&record))
        .unwrap()
        .unwrap();
    let mut grant = reader.search_grant(&record, &regex).unwrap();
    assert_eq!(keys(&mut grant, 1).0, [7]);
    std::fs::rename(
        other.path().join("events.sqlite3"),
        dir.path().join("events.sqlite3"),
    )
    .unwrap();
    let result = grant.dispatch(3, PAGE_BYTES, |_| panic!("replacement published old rows"));
    assert!(matches!(result, Err(ReadError::Unavailable)));
    assert_eq!(grant.position, Some(7));
}

#[test]
fn old_unindexed_file_keeps_only_authorized_keys_and_reports_the_census_floor() {
    let (dir, writer, record) = fixture(false);
    writer.execute_batch("WITH RECURSIVE n(i) AS (VALUES(8) UNION ALL SELECT i+1 FROM n WHERE i<50008)
        INSERT INTO events SELECT i,'unrelated','foreign','{}' FROM n;
        INSERT INTO events SELECT 50009,name,conversation,payload FROM events WHERE seq=7;
        UPDATE events SET payload=json_set(payload,'$.message_id','row-50009','$.detail','needle 50009') WHERE seq=50009;").unwrap();
    let regex = Regex::new("needle").unwrap();
    let mut reader = Journal::legacy(dir.path(), std::slice::from_ref(&record))
        .unwrap()
        .unwrap();
    assert!(reader
        .unindexed
        .as_ref()
        .unwrap()
        .before("unrelated", Some("foreign"), i64::MAX)
        .is_empty());
    let mut grant = reader.search_grant(&record, &regex).unwrap();
    let (last, receipt) = keys(&mut grant, PAGE_ROWS);
    assert_eq!(last, [50009]);
    assert!(receipt.gap && !receipt.more);
}
