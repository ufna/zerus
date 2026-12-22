use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn fixture(run: impl FnOnce(&Path, Value)) {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    with_test_state_root(&base, || {
        let name = "codex/example/long";
        let record = json!({"name":name,"agent":"codex","version":1,"run_id":"run",
            "session_id":uuid::Uuid::new_v4().to_string(),"conversation_id":uuid::Uuid::new_v4().to_string(),
            "activity":"busy","phase":"tool","active_tools":{},"shell_jobs":{},"subagents":{}});
        run(&storage::legacy_record_path(name), record)
    });
}

#[test]
fn old_pages_keep_their_order_across_writes_resume_and_archive() {
    fixture(|path, mut r| {
        for i in 0..340 {
            r["subagents"][format!("child-{i:03}")] = json!({"state":"finished","updated":i});
        }
        r["subagents"]["running"] = json!({"state":"working","detail":"live"});
        r["subagents"]["attention"] = json!({"state":"finished","attention_id":"request-1"});
        storage::atomic_record(path, &mut r).unwrap();
        assert_eq!(r["subagents"]["running"]["state"], "working");
        assert_eq!(r["subagents"]["attention"]["attention_id"], "request-1");
        assert_eq!(r["subagents_completed_pruned"], 278);
        let mut page = pages::page(&r, None).unwrap();
        let first = page.clone();
        let mut ids = std::collections::BTreeSet::new();
        let mut next = r.clone();
        next["subagents"]["new"] = json!({"state":"finished","updated":999});
        storage::atomic_record(path, &mut next).unwrap();
        assert_ne!(next["detail_head"], r["detail_head"]);
        assert_eq!(pages::page(&r, None).unwrap(), first);
        loop {
            let rows = page["rows"].as_array().unwrap();
            assert!(rows.len() <= 64);
            for row in rows {
                assert!(ids.insert(row["id"].clone().to_string()));
            }
            let Some(cursor) = page["next"].as_str() else {
                break;
            };
            page = pages::page(&next, Some(cursor)).unwrap();
        }
        assert_eq!(ids.len(), 278);
        let mut resumed = json!({"conversation_id":r["conversation_id"],"run_id":"next"});
        lifecycle::carry_resumed(&r, &mut resumed);
        assert_eq!(pages::page(&resumed, None).unwrap()["rows"], first["rows"]);
        resumed["conversation_id"] = json!("another");
        assert!(pages::page(&resumed, None).is_err());
        assert!(pages::page(&r, Some("../cursor")).is_err());
        storage::atomic_record(path, &mut next).unwrap();
        let head = next["detail_head"].clone();
        storage::atomic_record(path, &mut next).unwrap();
        assert_eq!(head, next["detail_head"]);
    });
}

#[test]
fn large_output_round_trips_byte_for_byte_and_corruption_never_grants_control() {
    fixture(|path, mut r| {
        let output = "🌍\t\n\\\"".repeat(30000);
        r["shell_jobs"]["job"] = json!({"status":"running","call_id":"c","output":output,"process_birth":"birth","os_pid":33});
        storage::atomic_record(path, &mut r).unwrap();
        assert!(fs::metadata(path).unwrap().len() < 8192);
        assert_eq!(r["shell_jobs"]["job"]["process_birth"], "birth");
        let mut encoded = String::new();
        let mut page = pages::page(&r, None).unwrap();
        loop {
            for row in page["rows"].as_array().unwrap() {
                assert_eq!(row["offset"], encoded.len());
                encoded.push_str(row["fragment"].as_str().unwrap());
            }
            let Some(cursor) = page["next"].as_str() else {
                break;
            };
            page = pages::page(&r, Some(cursor)).unwrap();
        }
        let decoded: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded["value"]["output"], output);
        let db_path = fs::read_dir(root().join("session-detail"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::metadata(&db_path).unwrap().permissions().mode() & 0o077,
            0
        );
        let db = rusqlite::Connection::open(db_path).unwrap();
        db.execute(
            "UPDATE pages SET body=x'7b7d' WHERE id=?1",
            [string(&r, "detail_head")],
        )
        .unwrap();
        assert!(pages::page(&r, None).is_err());
        // An unrelated live update does not need history. Appending a
        // new page to a damaged chain must fail before publication.
        r["phase"] = json!("working");
        storage::atomic_record(path, &mut r).unwrap();
        let original = fs::read(path).unwrap();
        r["shell_jobs"]["job"]["output"] = json!("new".repeat(2000));
        assert!(storage::atomic_record(path, &mut r).is_err());
        assert_eq!(fs::read(path).unwrap(), original);
        assert_eq!(
            storage::read_metadata_at(path, string(&r, "name")).unwrap()["shell_jobs"]["job"]
                ["os_pid"],
            33
        );
    });
}

#[test]
fn oversized_binding_keeps_its_original_if_a_writer_wins_and_reuses_the_backup_on_retry() {
    fixture(|path, mut r| {
        for i in 0..280 {
            r["shell_jobs"][format!("job-{i}")] = json!({"status":"completed","call_id":format!("call-{i}"),"updated_at":i,"output":"x".repeat(61000)});
        }
        r["active_tools"]["call-1"] = json!({"name":"Bash","started":1});
        let original = serde_json::to_vec(&r).unwrap();
        assert!(original.len() as u64 > storage::ID_RECORD_BYTES);
        let leaf = path.file_name().unwrap().to_str().unwrap();
        let parent = Directory::open(&root()).unwrap();
        parent.write_new(leaf, &original).unwrap();
        let changed = std::cell::Cell::new(false);
        let attempt = migration::migrate(leaf, || {
            if !changed.get()
                && root()
                    .join("session-detail")
                    .read_dir()
                    .is_ok_and(|mut items| {
                        items.any(|entry| {
                            entry
                                .unwrap()
                                .file_name()
                                .to_string_lossy()
                                .starts_with("original-")
                        })
                    })
            {
                parent.replace_file(leaf, b"newer writer").unwrap();
                changed.set(true);
            }
            true
        });
        assert!(attempt.is_err());
        assert!(changed.get(), "{attempt:?}");
        assert_eq!(fs::read(path).unwrap(), b"newer writer");
        parent.replace_file(leaf, &original).unwrap();
        migration::migrate(leaf, || true).unwrap();
        let compact: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(compact["session_id"], r["session_id"]);
        assert_eq!(compact["active_tools"], r["active_tools"]);
        assert_eq!(compact["shell_jobs"]["job-1"]["call_id"], "call-1");
        assert!(compact["shell_jobs"].as_object().unwrap().len() <= 17);
        let backups: Vec<_> = fs::read_dir(root().join("session-detail"))
            .unwrap()
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().starts_with("original-"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(backups[0].path()).unwrap(), original);
        assert!(migration::migrate(leaf, || true).is_err());
    });
}
