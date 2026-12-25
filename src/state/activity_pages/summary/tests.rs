use super::*;

const NAME: &str = "codex/example/private";
const ID: &str = "62824b55-1032-4840-9c4a-751fff520bac";

fn selected() -> Value {
    json!({"schema":1,"name":NAME})
}

fn page(request: &Value) -> Result<Value> {
    activity_summary(request.to_string().as_bytes()).map_err(|e| e.message)
}

fn fixture(run: impl FnOnce(Connection, Value)) {
    let dir = tempfile::tempdir().unwrap();
    with_test_state_root(dir.path(), || {
        let record = json!({"version":1,"agent":"codex","name":NAME,"session_id":ID,
            "run_id":"private-run","conversation_id":"active","journal_name":"original",
            "cleared_conversations":["before","before"]});
        std::fs::write(storage::label_record_path(NAME), record.to_string()).unwrap();
        let db = Connection::open(root().join("events.sqlite3")).unwrap();
        db.execute_batch(
            "CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
            CREATE INDEX events_session ON events(name,conversation,seq);",
        )
        .unwrap();
        run(db, record);
        assert!(!root().join("analytics").exists());
    });
}

fn seed(db: &Connection) {
    db.execute_batch(
        r#"WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<140)
        INSERT INTO events SELECT i,'original',CASE WHEN i%2=0 THEN 'active' ELSE 'before' END,
            '{"type":"PreToolUse","detail":"private text","tool":"private name"}' FROM n;
        INSERT INTO events VALUES(141,'foreign','active','{"type":"Stop"}'),
            (142,'original','unrelated','{"type":"Stop"}'),
            (143,'original','active','{"type":"private event kind"}');"#,
    )
    .unwrap();
}

#[test]
fn only_string_tags_on_objects_are_counted() {
    for row in [
        r#"["AgentMessage"]"#,
        r#"{"type":""}"#,
        r#"{"type":{"AgentMessage":null}}"#,
        r#"{"type":"Stop","type":"AgentMessage"}"#,
    ] {
        assert!(matches!(classify(row.as_bytes()), Delivery::Malformed));
    }
    assert!(matches!(
        classify(br#"{"type":"ToolSeenOnFutureHost","detail":"private"}"#),
        Delivery::Summary(Category::Other)
    ));
}

#[test]
fn report_freezes_retained_timeline_and_only_resumes_its_acknowledged_prefix() {
    fixture(|db, record| {
        seed(&db);
        let first = page(&selected()).unwrap();
        assert_eq!(first["rows"], 128);
        assert_eq!(first["counts"], json!({"PreToolUse":128}));
        assert_eq!(first["partial"], false);
        assert!(!first.to_string().contains("private"));
        assert!(!first.to_string().contains(ID));
        let mut next = selected();
        next["checkpoint"] = first["checkpoint"].clone();
        assert_eq!(next["checkpoint"]["next"], 129);
        db.execute_batch(r#"INSERT INTO events VALUES(144,'original','active','{"type":"Stop"}')"#)
            .unwrap();
        let rest = page(&next).unwrap();
        assert_eq!(rest["counts"], json!({"PreToolUse":12,"other":1}));
        assert_eq!(rest["rows"], 13);
        assert!(rest["checkpoint"].is_null());
        assert_eq!(page(&next).unwrap(), rest);
        let mut forged = next.clone();
        forged["checkpoint"]["after"] = json!(122);
        assert_eq!(page(&forged).unwrap_err(), CHANGED);
        let mut other = record.clone();
        for field in [
            "run_id",
            "conversation_id",
            "journal_name",
            "cleared_conversations",
        ] {
            other[field] = if field == "cleared_conversations" {
                json!([])
            } else {
                json!("replacement")
            };
            std::fs::write(storage::label_record_path(NAME), other.to_string()).unwrap();
            assert_eq!(page(&next).unwrap_err(), CHANGED);
            other[field] = record[field].clone();
        }
        std::fs::write(storage::label_record_path(NAME), record.to_string()).unwrap();
        db.execute_batch("DELETE FROM events WHERE seq=129")
            .unwrap();
        assert_eq!(page(&next).unwrap_err(), GAP);
        db.execute_batch("DELETE FROM events WHERE seq<=132")
            .unwrap();
        assert_eq!(page(&next).unwrap_err(), GAP);
    });
}

#[test]
fn unavailable_or_ambiguous_names_never_read_an_unverified_holder() {
    fixture(|db, mut record| {
        seed(&db);
        let mut request = selected();
        request["session_id"] = json!("9edbc8b1-b6df-44bf-83eb-7107c27aad61");
        assert_eq!(page(&request).unwrap_err(), UNAVAILABLE);
        std::fs::create_dir(root().join("sessions")).unwrap();
        record["layout"] = json!("id");
        record["session_id"] = request["session_id"].clone();
        record["conversation_id"] = json!("unrelated");
        record["cleared_conversations"] = json!([]);
        let id = string(&record, "session_id");
        std::fs::write(storage::id_record_path(id).unwrap(), record.to_string()).unwrap();
        assert_eq!(page(&selected()).unwrap_err(), AMBIGUOUS);
        assert_eq!(page(&request).unwrap()["counts"], json!({"Stop":1}));
        request["session_id"] = json!(ID);
        assert_eq!(page(&request).unwrap()["rows"], 128);
        request["path"] = json!("ignored");
        assert_eq!(page(&request).unwrap_err(), INVALID);
        db.execute_batch("DROP INDEX events_session").unwrap();
        assert_eq!(
            page(&json!({"schema":1,"name":NAME,"session_id":ID})).unwrap_err(),
            UNAVAILABLE
        );
    });
}

#[test]
fn body_limit_skips_bad_rows_and_keeps_the_first_unread_body_for_next_request() {
    fixture(|db, _| {
        let big = json!({"type":"AgentMessage","private":"x".repeat(800_000)}).to_string();
        for row in [
            Some(big.as_str()),
            Some(big.as_str()),
            Some(big.as_str()),
            None,
            Some("not json"),
            Some(r#"{"type":"PermissionRequest"}"#),
            Some(r#"{"detail":"untyped"}"#),
        ] {
            db.execute(
                "INSERT INTO events(name,conversation,payload) VALUES('original','active',?)",
                [row],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO events(name,conversation,payload) VALUES('original','active',zeroblob(?))",
            [INDEX_ROW_BYTES + 1],
        )
        .unwrap();
        let first = page(&selected()).unwrap();
        assert_eq!(first["rows"], 2);
        let mut next = selected();
        next["checkpoint"] = first["checkpoint"].clone();
        let last = page(&next).unwrap();
        assert_eq!(
            last["counts"],
            json!({"AgentMessage":1,"PermissionRequest":1})
        );
        assert_eq!(last["malformed"], 3);
        assert_eq!(last["oversized"], 1);
        assert_eq!(last["partial"], true);
        assert_eq!(last["rows"], 6);
        assert!(last["checkpoint"].is_null());
    });
}

#[test]
fn busy_and_expired_reads_publish_nothing_and_allow_a_fresh_retry() {
    fixture(|db, _| {
        seed(&db);
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert_eq!(page(&selected()).unwrap_err(), PAUSED);
        db.execute_batch("ROLLBACK").unwrap();
        assert_eq!(
            report(serde_json::from_value(selected()).unwrap(), Instant::now()).unwrap_err(),
            PAUSED
        );
        assert_eq!(page(&selected()).unwrap()["rows"], 128);
    });
}

fn job(verb: &str, request: &Value) -> Result<Value> {
    activity_summary_job(verb, request.to_string().as_bytes()).map_err(|e| e.message)
}

#[test]
fn owner_job_does_not_mix_latest_rows_or_repeat_an_acknowledged_prefix_after_busy() {
    fixture(|db, _| {
        seed(&db);
        let mut input = selected();
        input["max_pages"] = json!(1);
        let first = job("start", &input).unwrap();
        assert_eq!(first["reason"], "budget");
        assert_eq!(first["rows"], 128);
        input["job_id"] = first["job_id"].clone();
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let paused = job("resume", &input).unwrap();
        assert_eq!(paused["reason"], "busy");
        assert_eq!(paused["rows"], 128);
        db.execute_batch(
            r#"ROLLBACK;
            INSERT INTO events VALUES(144,'original','active','{"type":"Stop"}')"#,
        )
        .unwrap();
        let last = job("resume", &input).unwrap();
        assert_eq!(last["status"], "complete");
        assert_eq!(last["counts"], json!({"PreToolUse":140,"other":1}));
        assert_eq!(last["rows"], 141);
        assert_eq!(last["pages"], 2);
        assert_eq!(job("inspect", &json!({"schema":1})).unwrap(), last);
        assert!(job("resume", &input).is_err());
    });
}

#[test]
fn invalidated_jobs_drop_their_saved_counts_and_require_an_explicit_restart() {
    fixture(|db, mut record| {
        seed(&db);
        let mut input = selected();
        input["max_pages"] = json!(1);
        for reason in ["source_changed", "retention_gap"] {
            let first = job("start", &input).unwrap();
            input["job_id"] = first["job_id"].clone();
            if reason == "source_changed" {
                record["run_id"] = json!("replacement");
                std::fs::write(storage::label_record_path(NAME), record.to_string()).unwrap();
            } else {
                db.execute_batch("DELETE FROM events WHERE seq=129")
                    .unwrap();
            }
            let invalid = job("resume", &input).unwrap();
            assert_eq!(invalid["status"], "invalid");
            assert_eq!(invalid["reason"], reason);
            assert_eq!(invalid["rows"], 0);
            assert_eq!(invalid["counts"], json!({}));
            assert!(job("resume", &input).is_err());
        }
    });
}

// One independent owner with 500 interleaved timelines. Keep a WAL writer
// open through the first read, then publish its append between the pages.
fn owner() -> [Duration; 2] {
    let mut elapsed = [Duration::ZERO; 2];
    fixture(|db, _| {
        db.execute_batch(r#"PRAGMA journal_mode=WAL;
            WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<10000)
            INSERT INTO events SELECT i, CASE WHEN i%50=0 THEN 'original' ELSE 'session-'||(i%499) END,
                'active', '{"type":"PostToolUse","detail":"synthetic"}' FROM n;
            BEGIN IMMEDIATE;
            INSERT INTO events VALUES(10001,'original','active','{"type":"Stop"}');"#).unwrap();
        let start = Instant::now();
        let first = page(&selected()).unwrap();
        elapsed[0] = start.elapsed();
        assert_eq!(first["counts"], json!({"PostToolUse":128}));
        let mut next = selected();
        next["checkpoint"] = first["checkpoint"].clone();
        db.execute_batch("COMMIT").unwrap();
        let start = Instant::now();
        let last = page(&next).unwrap();
        elapsed[1] = start.elapsed();
        assert_eq!(last["counts"], json!({"PostToolUse":72}));
        assert!(last["checkpoint"].is_null());
    });
    elapsed
}

#[test]
fn independent_owner_pages_coexist_with_a_wal_writer() {
    owner();
}

#[test]
#[ignore = "synthetic 100-owner pressure qualification, including fixture setup"]
fn fleet_pressure() {
    let wall = Instant::now();
    let mut slices = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| (0..25).flat_map(|_| owner()).collect::<Vec<_>>()))
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    slices.sort_unstable();
    assert_eq!(slices.len(), 200);
    eprintln!("100 isolated roots, 4 workers, 50,000 synthetic timelines, 1,000,000 interleaved rows, 20,000 selected events, 200 pages. Wall including setup {:?}. Page p50 {:?}, p95 {:?}, max {:?}",
        wall.elapsed(), slices[99], slices[189], slices[199]);
}

#[test]
fn retained_package_uses_the_desktop_reply_rules_without_changing_schema_one() {
    for fields in [
        r#""detail":" ""#,
        r#""detail":"a\"b","agent_id":"main","origin":"keep_warm""#,
        r#""detail":"","attachments":[{}],"agent_id":"""#,
        r#""detail":"reply","source":"hgs_voice","voice":null"#,
    ] {
        let bytes = format!(r#"{{"type":"St\u006fp",{fields}}}"#);
        assert!(matches!(
            classify_package(bytes.as_bytes()),
            Delivery::Summary(Category::AgentMessage)
        ));
        assert!(matches!(
            classify(bytes.as_bytes()),
            Delivery::Summary(Category::Stop)
        ));
    }
    for fields in [
        r#""detail":"","attachments":[ ]"#,
        r#""detail":"child","agent_id":"worker""#,
        r#""detail":"notice","origin":"task_notification""#,
        r#""detail":"notice","origin":"subagent_report""#,
        r#""detail":"notice","origin":"peer_message""#,
        r#""detail":"voice","source":"hgs_voice","voice":{}"#,
    ] {
        let bytes = format!(r#"{{"type":"Stop",{fields}}}"#);
        assert!(matches!(
            classify_package(bytes.as_bytes()),
            Delivery::Summary(Category::Stop)
        ));
    }
    for bytes in [
        r#"{"type":"Inherited"}"#,
        r#"{"type":"Stop","inherited_from":null}"#,
    ] {
        assert!(matches!(
            classify_package(bytes.as_bytes()),
            Delivery::Excluded
        ));
    }
    assert!(matches!(
        classify_package(br#"{"type":"unknown"}"#),
        Delivery::Summary(Category::Other)
    ));
    assert!(matches!(
        classify(br#"{"type":"PermissionResult"}"#),
        Delivery::Summary(Category::Other)
    ));
}
