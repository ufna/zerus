use super::*;

fn journal_at(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
        CREATE INDEX events_session ON events(name,conversation,seq);",
    )
    .unwrap();
    db
}

fn append(db: &Connection, fixture: &Fixture, seq: i64, conversation: &str, detail: &str) {
    let event = json!({"type":"AgentMessage","message_id":format!("journal-{seq}"),
        "at":seq,"detail":detail,"private":"never copy this field"});
    db.execute(
        "INSERT INTO events VALUES(?,?,?,?)",
        params![
            seq,
            journal::journal_name(&fixture.record),
            conversation,
            event.to_string()
        ],
    )
    .unwrap();
}

#[test]
fn cleared_interleaved_timeline_survives_restart_and_a_legacy_checkpoint() {
    let mut fixture = Fixture::new();
    fixture.record["journal_name"] = json!("codex/example/original");
    fixture.record["cleared_conversations"] = json!(["earlier", "older", "earlier"]);
    fs::write(&fixture.binding, fixture.record.to_string()).unwrap();
    let db = journal_at(&fixture.state.join("events.sqlite3"));
    let current = &fixture.identity.conversation_id;
    for (i, from) in [current.as_str(), "earlier", "foreign", "older", current]
        .into_iter()
        .enumerate()
    {
        append(&db, &fixture, i as i64 + 1, from, &format!("needle {i}"));
    }
    let mut store = fixture.store();
    fixture.consume_records(&mut store, 2, 2);
    assert_eq!(fixture.cursor(&store).seq, 2);
    drop(store);
    append(&db, &fixture, 6, current, "new needle");
    let mut store = fixture.store();
    fixture.consume_records(&mut store, 2, 2);
    assert_eq!(fixture.cursor(&store).seq, 5);
    fixture.consume_records(&mut store, 2, 1);
    let result = fixture.publish_pages(&mut store, "needle", || fixture.budget(128));
    assert_eq!(result["results"].as_array().unwrap().len(), 5, "{result}");
    assert_eq!(result["proof"]["records"], 5);
    assert_eq!(
        result["proof"]["files"], 3,
        "one binding, one transcript and one batched journal proof"
    );
    assert!(!result.to_string().contains("never copy this field"));
    assert!(!result.to_string().contains("needle 2"));
    // A v1 worker does not know the separate page checkpoint. Its cursor
    // remains readable and must not bless rows it did not authenticate.
    store
        .index
        .connection()
        .execute("DELETE FROM activity_heads", [])
        .unwrap();
    let result = fixture.publish_pages(&mut store, "needle", || fixture.budget(128));
    assert_eq!(result["results"], json!([]));
    assert_eq!(result["unavailable_sessions"], 1);
    let first = fixture.step(&mut store, 1);
    assert!(first.errors.iter().any(|e| e.contains("replaying")));
    assert_eq!(fixture.cursor(&store).seq, 1);
    fixture.consume_records(&mut store, 8, 4);
    assert_eq!(fixture.cursor(&store).seq, 6);
    assert_eq!(
        store.index.query("needle", 100, None).unwrap().hits.len(),
        5
    );
}

#[test]
fn journal_replacement_removal_and_in_place_rewrite_do_not_publish_stale_hits() {
    let fixture = Fixture::new();
    let path = fixture.state.join("events.sqlite3");
    let db = journal_at(&path);
    let current = &fixture.identity.conversation_id;
    append(&db, &fixture, 91, current, "first needle");
    let mut store = fixture.store();
    fixture.consume_records(&mut store, 128, 1);
    let before = fixture.publish_pages(&mut store, "first needle", || fixture.budget(128));
    assert_eq!(before["results"].as_array().unwrap().len(), 1);
    db.execute("UPDATE events SET payload='{}' WHERE seq=91", [])
        .unwrap();
    let edited = fixture.publish_pages(&mut store, "first needle", || fixture.budget(128));
    assert_eq!(edited["results"], json!([]));
    assert_eq!(edited["truncated"], true);
    drop(db);
    fs::rename(&path, fixture.state.join("original.sqlite3")).unwrap();
    let missing = fixture.publish_pages(&mut store, "first needle", || fixture.budget(128));
    assert_eq!(missing["results"], json!([]));
    assert_eq!(missing["unavailable_sessions"], 1);
    let replacement = journal_at(&path);
    append(&replacement, &fixture, 1, current, "replacement needle");
    append(&replacement, &fixture, 91, current, "first needle");
    let replaced = fixture.publish_pages(&mut store, "first needle", || fixture.budget(128));
    assert_eq!(replaced["results"], json!([]));
    let replay = fixture.step(&mut store, 1);
    assert!(replay.errors.iter().any(|e| e.contains("replaying")));
    assert_eq!(fixture.cursor(&store).seq, 1);
    let replaced = fixture.publish_pages(&mut store, "first needle", || fixture.budget(128));
    assert_eq!(replaced["results"], json!([]));
    fixture.consume_records(&mut store, 128, 1);
    let resumed = fixture.publish_pages(&mut store, "needle", || fixture.budget(128));
    assert_eq!(resumed["results"].as_array().unwrap().len(), 2);
}

#[test]
fn malformed_oversized_and_retention_gaps_do_not_advance_past_a_paused_message() {
    let fixture = Fixture::new();
    let db = journal_at(&fixture.state.join("events.sqlite3"));
    let current = &fixture.identity.conversation_id;
    append(&db, &fixture, 1, current, "before");
    let mut store = fixture.store();
    fixture.consume_records(&mut store, 128, 1);
    db.execute("DELETE FROM events", []).unwrap();
    for (seq, payload) in [
        (49, r#"{"detail":"missing type"}"#.to_owned()),
        (50, "[".to_owned()),
        (51, "x".repeat(RECORD_BYTES + 1)),
    ] {
        db.execute(
            "INSERT INTO events VALUES(?,?,?,?)",
            params![seq, fixture.identity.name, current, payload],
        )
        .unwrap();
    }
    append(
        &db,
        &fixture,
        52,
        current,
        &("x".repeat(200_000) + "long needle"),
    );
    let interrupted = fixture.step(&mut store, 4);
    assert_eq!(interrupted.records, 4);
    assert!(interrupted.bytes < 300_000);
    assert!(interrupted
        .errors
        .iter()
        .any(|e| e.contains("saved position")));
    assert!(interrupted
        .errors
        .iter()
        .any(|e| e.contains("2 malformed, 1 oversized")));
    assert_eq!(fixture.cursor(&store).seq, 51);
    assert!(fixture.cursor(&store).incomplete);
    assert!(store
        .index
        .query("needle", 1, None)
        .unwrap()
        .hits
        .is_empty());
    let cancelled = store
        .step(
            &fixture.state,
            std::slice::from_ref(&fixture.identity),
            &fixture.budget(128),
            &AtomicBool::new(true),
        )
        .unwrap();
    assert!(cancelled.stopped);
    assert_eq!(fixture.cursor(&store).seq, 51);
    fixture.step(&mut store, 128);
    assert_eq!(fixture.cursor(&store).seq, 52);
    let page = fixture.publish_pages(&mut store, "needle", || fixture.budget(128));
    assert_eq!(page["results"].as_array().unwrap().len(), 1, "{page}");
    assert_eq!(page["truncated"], true);
    assert_eq!(page["results"][0]["content_truncated"], true);
}

#[test]
fn interleaved_fleet_publication_reserves_proof_and_retries_later_slots() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let journal = journal_at(&fixture.state.join("events.sqlite3"));
    let mut targets = Vec::new();
    for n in 0..40 {
        let identity = Identity {
            name: format!("codex/example/work-{n}"),
            run_id: format!("run-{n}"),
            conversation_id: uuid::Uuid::new_v4().to_string(),
            archive_id: String::new(),
        };
        let path = fixture
            .temp
            .path()
            .join(format!("{}.jsonl", identity.conversation_id));
        fs::write(
            &path,
            Fixture::event(2 * n + 1, "trace public reply", "final"),
        )
        .unwrap();
        fs::write(
            fixture
                .state
                .join(format!("{:x}.json", Sha256::digest(&identity.name))),
            json!({"agent":"codex","version":1,"name":identity.name,"run_id":identity.run_id,
                "conversation_id":identity.conversation_id,"transcript":path,"cwd":fixture.state})
            .to_string(),
        )
        .unwrap();
        let event = json!({"at":2*n+2,"type":"PostToolUse","tool":"Read","detail":"trace public result","message_id":format!("tool-{n}")});
        journal
            .execute(
                "INSERT INTO events(name,conversation,payload) VALUES(?,?,?)",
                params![identity.name, identity.conversation_id, event.to_string()],
            )
            .unwrap();
        targets.push(identity);
    }
    // Each source has one transcript row and one journal row. A deadline
    // can interrupt even a visited target between those two records. Resume
    // its original cursor instead of skipping ahead by progress.targets.
    fixture.expired_slices.set(1);
    for batch in targets.chunks(8) {
        let mut consumed = 0;
        for _ in 0..32 {
            let remaining = &batch[consumed / 2..];
            let budget = Budget {
                files: 128,
                ..fixture.budget(128)
            };
            let progress = store
                .step(&fixture.state, remaining, &budget, &AtomicBool::new(false))
                .unwrap();
            assert!(progress.errors.is_empty(), "{:?}", progress.errors);
            assert!(progress.files <= budget.files && progress.bytes <= budget.bytes);
            consumed += progress.records;
            if consumed >= batch.len() * 2 {
                assert_eq!(progress.targets, remaining.len());
                break;
            }
            assert!(progress.stopped && Instant::now() >= budget.deadline);
        }
        assert_eq!(consumed, batch.len() * 2);
    }
    for (files, records, bytes) in [(6, 128, 4 << 20), (32, 1, 4 << 20), (32, 128, 2048)] {
        let mut cursor = None;
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..160 {
            let budget = Budget {
                files,
                bytes,
                ..fixture.budget(records)
            };
            let page = store
                .publish(
                    &fixture.state,
                    "trace",
                    100,
                    cursor.as_deref(),
                    &budget,
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(page["unavailable_sessions"], 0, "{page}");
            for field in [("bytes", bytes), ("files", files), ("records", records)] {
                assert!(page["proof"][field.0].as_u64().unwrap() <= field.1 as u64);
            }
            for result in page["results"].as_array().unwrap() {
                assert!(
                    seen.insert(result["message_id"].as_str().unwrap().to_owned()),
                    "{page}"
                );
            }
            let Some(next) = page["next_cursor"].as_str() else {
                break;
            };
            if Instant::now() < budget.deadline {
                assert_ne!(cursor.as_deref(), Some(next), "{page}");
            }
            cursor = Some(next.to_owned());
        }
        assert_eq!(
            seen.len(),
            80,
            "files={files} records={records} bytes={bytes}"
        );
    }
}
