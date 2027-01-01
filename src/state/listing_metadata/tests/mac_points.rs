//! Exercise the real FSEvents stream on a private canonical Darwin path.
use super::*;
use process_index::{pins, Birth, Process};

fn live_record() -> Value {
    let mut row = record();
    row.as_object_mut().unwrap().remove("shell_jobs");
    row["pid"] = json!(42);
    row["process_start"] = json!("child-start");
    row["supervisor"] = json!({"pid":41,"start":"parent-start"});
    row["pane"] = json!("%1");
    row["phase"] = json!("idle");
    let process = |pid, seconds| Process {
        pid,
        birth: Birth::Mac { seconds, micros: 1 },
    };
    let pin =
        pins::Pin::capture(&row, "fixture-boot", process(42, 100), process(41, 90), 41).unwrap();
    row[pins::FIELD] = json!(pin);
    row
}

fn publish(root: &Path, work: &mut Option<repair::Background>) -> coverage::Cut {
    let mut until = Instant::now() + Duration::from_secs(10);
    let mut cold = work.is_none();
    loop {
        let stats = repair::background_for(root, store::Index::Certified, work).unwrap();
        // Darwin can report the fixture's initial renames directory after
        // registration. The replacement stream needs its own real marker.
        // Allow this once during setup, never on a warm publication.
        if cold && stats.started == Some(accounting::Started::Census(accounting::CensusReason::FeedRestart)) {
            until += changes::Changes::TEST_DELIVERY;
            cold = false;
        }
        if let Some(cut) = stats.published_cut {
            assert!(Store::read_listing(root, store::Index::Certified)
                .unwrap()
                .covers(&cut));
            return cut;
        }
        assert!(Instant::now() < until, "missing certified publication");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_new_launch_rechecks_native_delivery_and_keeps_the_old_roster() {
    check_launch(false, true);
}

#[test]
fn a_launch_first_read_on_redrain_still_yields_to_the_writer_once() {
    check_launch(true, true);
    check_launch(true, false);
}

fn check_launch(delayed: bool, completes: bool) {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    let folder = launches::folder_in(&root);
    fs::create_dir_all(&folder).unwrap();
    // The empty fixture has had no canonical publisher yet.
    drop(Store::open(&root).unwrap());
    let mut work = None;
    let original = publish(&root, &mut work);
    let mut row = live_record();
    let id = uuid::Uuid::new_v4();
    row["launch_id"] = json!(id);
    row["startup_kind"] = json!("new");
    row["run_identity_version"] = json!(1);
    let receipt = json!({
        "initial_run_id":row["run_id"], "launch_id":id,
        "session_id":row["session_id"], "name":row["name"],
    });
    storage::atomic(&folder.join(format!("{id}.json")), &receipt.to_string()).unwrap();
    let file = path(&root);
    let write = |row: &Value| {
        write_at(&root, &file, row, |publication| {
            storage::atomic_observed(&file, &row.to_string(), publication)
        }).unwrap();
    };
    let mut starting = row.clone();
    starting["conversation_id"] = json!("");
    starting["phase"] = json!("unknown");
    starting["activity"] = json!("unknown");
    write(&starting);
    if delayed {
        // Fill a raw page before the delivery marker. The first drain
        // cannot inspect the launch even though it has seen the key.
        let key = Key::at(&root, &file).unwrap();
        for _ in 0..257 {
            work.as_ref().unwrap().deliver_key(&key);
        }
        let behind = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
        assert!(behind.continuing && behind.started.is_none());
        assert_eq!(behind.entries, 256);
    }
    work.as_mut().unwrap().await_points(1);
    let pending = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
    assert!(pending.continuing && pending.started.is_none() && pending.published_cut.is_none());
    if !completes {
        // A delayed provider leaves the same pinned child after the wait.
        // Publish the unconfirmed row once, then its first conversation.
        let worker = work.as_mut().unwrap();
        worker.deliver_key(&Key::at(&root, &file).unwrap());
        worker.await_points(1);
        let unconfirmed = publish(&root, &mut work);
        assert_eq!(unconfirmed.generation, original.generation);
        assert_eq!(unconfirmed.high_water, original.high_water + 1);
        write(&row);
        work.as_mut().unwrap().await_points(1);
        let ready = publish(&root, &mut work);
        assert_eq!(ready.generation, original.generation);
        assert_eq!(ready.high_water, unconfirmed.high_water + 1);
        let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
        let old = pages::Cursor::after_cut(&unconfirmed, "");
        assert_eq!(reader.page_limit(Some(&old), 1).unwrap().rows[0].1["record"]["phase"], "unknown");
        assert_eq!(reader.page_limit(None, 1).unwrap().rows[0].1["record"]["phase"], "idle");
        return;
    }
    write(&row);
    work.as_mut().unwrap().next_point_budget = Some(changes::Changes::TEST_DELIVERY);
    let next = publish(&root, &mut work);
    assert_eq!(next.generation, original.generation);
    assert_eq!(next.high_water, original.high_water + 1);
    let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
    let old = pages::Cursor::after_cut(&original, "");
    let before = reader.page_limit(Some(&old), 1).unwrap();
    assert!(before.rows.is_empty() && before.next.is_none());
    let current = reader.page_limit(None, 1).unwrap();
    assert_eq!(current.rows[0].1["record"]["launch_id"], row["launch_id"]);
}

#[test]
fn only_a_warm_certified_worker_yields_after_losing_the_gate() {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    let file = path(&root);
    let mut row = live_record();
    let write = |row: &Value| {
        write_at(&root, &file, row, |publication| {
            storage::atomic_observed(&file, &row.to_string(), publication)
        }).unwrap();
    };
    write(&row);
    let mut work = None;
    let gate = Store::open(&root).unwrap();
    let cold = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
    assert!(!cold.publisher_busy && !cold.complete);
    drop(gate);
    let cut = publish(&root, &mut work);
    row["phase"] = json!("working");
    row["activity"] = json!("busy");
    write(&row);
    work.as_mut().unwrap().await_points(1);
    let gate = Store::open(&root).unwrap();
    let pending = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
    assert!(pending.publisher_busy && !pending.complete && pending.published_cut.is_none());
    assert!(!repair::background_at(&root, &mut None).unwrap().publisher_busy);
    drop(gate);
    let next = publish(&root, &mut work);
    assert_eq!(next.generation, cut.generation);
    assert_eq!(next.high_water, cut.high_water + 1);
}

#[test]
fn live_versions_survive_a_staging_failure_and_reject_late_changes() {
    for case in ["rollback", "delete", "rename"] {
        let dir = fixture();
        let root = dir.path().canonicalize().unwrap();
        let file = path(&root);
        let mut row = live_record();
        let write = |row: &Value| {
            write_at(&root, &file, row, |publication| {
                storage::atomic_observed(&file, &row.to_string(), publication)
            })
            .unwrap();
        };
        write(&row);
        let mut work = None;
        let original = publish(&root, &mut work);
        let applied = WatchCut::observe(&root).unwrap();
        row["phase"] = json!("working");
        row["activity"] = json!("busy");
        write(&row);
        work.as_mut().unwrap().await_points(1);
        let current = publish(&root, &mut work);
        assert_eq!(current.generation, original.generation);
        assert_eq!(current.high_water, original.high_water + 1);
        assert!(matches!(
            applied.saved_change(&root).unwrap(),
            watch::SavedChange::Regular
        ));

        row["last_event_at"] = json!(12);
        row["phase"] = json!("tool");
        row["active_tools"] = json!({"read":{"name":"Read","detail":"fixture","started":12}});
        write(&row);
        work.as_mut().unwrap().await_points(1);
        let current = publish(&root, &mut work);
        assert_eq!(current.generation, original.generation);
        assert_eq!(current.high_water, original.high_water + 2);
        // A slower reader that missed both versions must restart cleanly.
        assert!(matches!(
            applied.saved_change(&root).unwrap(),
            watch::SavedChange::Rebuild
        ));

        row["active_tools"] = json!({});
        row["phase"] = json!("idle");
        row["activity"] = json!("idle");
        write(&row);
        let background = work.as_mut().unwrap();
        background.await_points(1);
        let source = file.clone();
        background.before_point_commit = Some(Box::new(move || {
            match case {
                "delete" => fs::remove_file(source)?,
                "rename" => fs::rename(&source, source.with_extension("other"))?,
                _ => anyhow::bail!("interrupted after staging"),
            }
            Ok(())
        }));
        let result = repair::background_for(&root, store::Index::Certified, &mut work);
        if case == "rollback" {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("interrupted after staging"));
            assert!(work.is_none());
            let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
            assert_eq!(reader.active_cut().unwrap().unwrap(), current);
            assert!(reader.matches_certificate(&current));
            drop(reader);
            assert!(publish(&root, &mut work).generation > current.generation);
        } else {
            let cut = result
                .unwrap()
                .published_cut
                .unwrap_or_else(|| publish(&root, &mut work));
            assert!(!file.exists());
            assert!(cut.generation > current.generation);
            let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
            let count: i64 = reader
                .db
                .query_row(
                    "SELECT count(*) FROM snapshots WHERE generation=?1",
                    [cut.generation],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 0);
        }
    }
}

fn burst_keys(root: &Path) -> Vec<Key> {
    drop(Store::open(root).unwrap());
    let mut keys = Vec::new();
    for i in 0..40 {
        let name = format!("codex/example/burst-{i}");
        let path = root.join(format!("{}.json", storage::label_key(&name)));
        let row = json!({"version":1,"name":name,"agent":"codex","phase":"interrupted",
            "activity":"idle","session_id":uuid::Uuid::new_v4(),"run_id":uuid::Uuid::new_v4(),
            "conversation_id":uuid::Uuid::new_v4()});
        storage::atomic(&path, &row.to_string()).unwrap();
        keys.push(Key::at(root, &path).unwrap());
    }
    keys.sort_by(|a, b| a.0.cmp(&b.0));
    keys
}

#[test]
fn roster_retry_rechecks_delayed_keys_and_applies_the_last_deletion() {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    let keys = burst_keys(&root);
    let mut work = None;
    let cut = publish(&root, &mut work);
    let step = |work: &mut _| repair::background_for(&root, store::Index::Certified, work).unwrap();
    fs::write(root.join("unrelated-cache"), b"cache").unwrap();
    assert!(step(&mut work).continuing);
    work.as_mut().unwrap().exhaust_marker_page();
    assert!(step(&mut work).continuing);

    // The marker is behind a full page of duplicates. The first page
    // has one distinct key and the second exceeds the point limit.
    for key in keys[..1].iter().cycle().take(256)
        .chain(keys.iter().cycle().take(257))
    {
        work.as_ref().unwrap().deliver_key(key);
    }
    let mut counts = accounting::Accounting::new();
    for _ in 0..2 {
        let checked = step(&mut work);
        assert_eq!(checked.started, None);
        assert!(checked.continuing && !checked.complete && checked.published_cut.is_none());
        assert_eq!(checked.entries, 256);
        assert!(checked.seed_bytes > 0);
        counts.record(&checked);
    }
    let counts = json!(counts);
    assert_eq!(counts["rechecks"]["roster"], 2);
    assert_eq!(counts["rechecks"]["redrain"], 1);
    assert_eq!(counts["rechecks"]["matched"], 2);
    let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
    assert_eq!(reader.active_cut().unwrap().unwrap(), cut);
    drop(reader);
    // The event still in the queue must be processed, even for the same key.
    let last = &keys[256 % keys.len()];
    fs::remove_file(root.join(&last.0)).unwrap();
    let next = publish(&root, &mut work);
    assert!(next.high_water > cut.high_water);
    let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
    let page = reader.page_limit(None, 128).unwrap();
    assert!(page.fresh && page.rows.len() == keys.len() - 1);
    if next.generation == cut.generation {
        assert_eq!(next.high_water, cut.high_water + 1);
        let cursor = pages::Cursor::after_cut(&cut, "");
        let old = reader.page_limit(Some(&cursor), 128).unwrap();
        assert_eq!(old.rows.len(), keys.len());
        assert!(old.rows.iter().any(|(source, _)| source == &last.0));
    }
    assert_eq!(reader.db.query_row(
        "SELECT count(*) FROM snapshots WHERE generation=?1 AND source=?2",
        params![next.generation, last.0], |row| row.get::<_, i64>(0),
    ).unwrap(), 0);
}

#[test]
fn burst_on_admission_uses_one_check_and_rejects_a_missing_tail() {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    let keys = burst_keys(&root);
    let mut work = None;
    let cut = publish(&root, &mut work);
    for missing in [false, true] {
        let worker = work.as_mut().unwrap();
        worker.await_points(0);
        if missing {
            fs::remove_file(root.join(&keys.last().unwrap().0)).unwrap();
        }
        for key in &keys {
            worker.deliver_key(key);
        }
        let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
        assert!(step.continuing && step.started.is_none() && step.published_cut.is_none());
        let check = step.recheck.unwrap();
        assert!(check.admission);
        assert_eq!(check.keys, keys.len() as u64);
        assert_eq!(check.matched, !missing);
    }
    // A failed check must retain the page for ordinary repair, without
    // spending another comparison slice on the same hints.
    let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
    assert!(step.recheck.is_none() && step.started.is_some());
    let next = step.published_cut.unwrap_or_else(|| publish(&root, &mut work));
    assert!(next.generation > cut.generation);
}

#[test]
fn large_delayed_burst_preserves_the_cut_but_never_skips_a_changed_tail() {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    let keys = burst_keys(&root);
    let mut work = None;
    let cut = publish(&root, &mut work);
    for key in &keys {
        work.as_ref().unwrap().deliver_key(key);
    }
    let checked = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
    assert!(checked.continuing && !checked.complete && checked.published_cut.is_none());
    assert!(checked.entries >= keys.len() && checked.seed_bytes > 0);
    let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
    assert_eq!(reader.active_cut().unwrap().unwrap(), cut);
    drop(reader);
    let last = keys.last().unwrap();
    fs::remove_file(root.join(&last.0)).unwrap();
    for key in &keys {
        work.as_ref().unwrap().deliver_key(key);
    }
    let next = publish(&root, &mut work);
    assert!(next.generation > cut.generation);
    let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
    let count: i64 = reader.db.query_row(
        "SELECT count(*) FROM snapshots WHERE generation=?1 AND source<>?2",
        params![next.generation, last.0], |row| row.get(0),
    ).unwrap();
    assert_eq!(count, 39);
    assert_eq!(reader.db.query_row(
        "SELECT count(*) FROM snapshots WHERE generation=?1", [next.generation], |row| row.get::<_, i64>(0),
    ).unwrap(), 39);
}

#[test]
fn duplicate_delivery_after_a_live_commit_preserves_the_published_cut() {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    let file = path(&root);
    let mut row = live_record();
    let write = |row: &Value| {
        write_at(&root, &file, row, |publication| {
            storage::atomic_observed(&file, &row.to_string(), publication)
        }).unwrap();
    };
    write(&row);
    let mut work = None;
    let original = publish(&root, &mut work);
    row["prompt"] = json!("Latest");
    write(&row);
    let key = work.as_mut().unwrap().await_points(1)[0].clone();
    let current = publish(&root, &mut work);
    assert_eq!(current.generation, original.generation);
    let background = work.as_mut().unwrap();
    background.deliver_key(&key);
    background.await_points(1);
    let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
    assert!(step.done && step.complete && step.bytes > 0, "{step:?}");
    assert!(step.started.is_none() && step.published_cut.is_none());
    assert_eq!((step.rows, step.cloned_rows), (0, 0));
    let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
    assert_eq!(reader.active_cut().unwrap().as_ref(), Some(&current));
    assert!(reader.covers(&current));
}

#[test]
fn isolated_saved_edits_publish_one_revision_each_with_native_delivery() {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    drop(Store::open(&root).unwrap());
    let mut work = None;
    let original = publish(&root, &mut work);
    let mut row = record();
    row.as_object_mut().unwrap().remove("shell_jobs");
    let file = path(&root);
    storage::atomic(&file, &row.to_string()).unwrap();
    work.as_mut().unwrap().await_points(1);
    let added = publish(&root, &mut work);
    assert_eq!((added.generation, added.high_water), (original.generation, original.high_water + 1));
    fs::remove_file(&file).unwrap();
    work.as_mut().unwrap().await_points(1);
    let removed = publish(&root, &mut work);
    assert_eq!((removed.generation, removed.high_water), (added.generation, added.high_water + 1));
    let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
    let old = pages::Cursor::after_cut(&added, "");
    let prior = reader.page_limit(Some(&old), 1).unwrap();
    assert!(!prior.fresh && prior.next.is_none());
    assert_eq!(prior.rows[0].1["record"]["name"], row["name"]);
    let latest = reader.page_limit(None, 1).unwrap();
    assert!(latest.fresh && latest.rows.is_empty() && latest.next.is_none());
}

#[test]
fn presence_check_cannot_hide_a_legacy_addition_before_native_delivery() {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    let file = path(&root);
    let mut row = record();
    row.as_object_mut().unwrap().remove("shell_jobs");
    write_at(&root, &file, &row, |publication| {
        storage::atomic_observed(&file, &row.to_string(), publication)
    }).unwrap();
    let mut work = None;
    let original = publish(&root, &mut work);
    fs::write(root.join("desktop-presence.json"), b"{}").unwrap();
    let check = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
    assert!(check.continuing && !check.complete && check.published_cut.is_none());

    // The pinned check has run. The worker has not drained another
    // event or updated its directory witness since this legacy write.
    let name = "codex/example/two";
    row["name"] = json!(name);
    for field in ["session_id", "run_id", "conversation_id"] {
        row[field] = json!(uuid::Uuid::new_v4().to_string());
    }
    row["journal_name"] = json!(format!("session:{}", string(&row, "session_id")));
    let added = root.join(format!("{}.json", storage::label_key(name)));
    storage::atomic(&added, &row.to_string()).unwrap();
    let reader = pages::Reader::open_index(&root, store::Index::Certified).unwrap();
    let revision = reader.revision().unwrap();
    assert!(!reader.revisions(revision, None).unwrap().fresh);
    drop(reader);
    let current = publish(&root, &mut work);
    assert!(current.high_water > original.high_water);
    let page = pages::Reader::open_index(&root, store::Index::Certified).unwrap().page(None).unwrap();
    assert!(page.fresh && page.rows.len() == 2);
}

#[test]
fn idle_membership_releases_the_writer_and_rechecks_late_bindings() {
    for (misses, replace) in [(0, false), (0, true), (1, false), (1, true), (2, false)] {
        let dir = fixture();
        let root = dir.path().canonicalize().unwrap();
        let file = path(&root);
        let mut row = live_record();
        let write = |row: &Value| {
            write_at(&root, &file, row, |publication| {
                storage::atomic_observed(&file, &row.to_string(), publication)
            }).unwrap();
        };
        write(&row);
        let mut work = None;
        let original = publish(&root, &mut work);
        fs::write(root.join("unrelated-cache"), b"cache").unwrap();
        let writer_root = root.clone();
        work.as_mut().unwrap().before_membership = Some(Box::new(move || {
            // A hook must be able to reserve the shared writer here.
            drop(Store::open(&writer_root)?);
            Ok(())
        }));
        let check = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
        assert!(check.continuing && !check.complete && check.published_cut.is_none());
        assert_eq!(check.cloned_rows, 0);
        let background = work.as_mut().unwrap();
        assert!(background.before_membership.is_none());
        assert!(!background.quiet());
        // Fill the native page so the membership marker cannot complete
        // this drain, independently of the real callback's timing.
        for attempt in 0..misses {
            work.as_mut().unwrap().exhaust_marker_page();
            let pending = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
            assert!(!pending.complete && pending.published_cut.is_none());
            assert_eq!(pending.continuing, attempt == 0);
        }
        if misses == 2 {
            assert!(publish(&root, &mut work).generation > original.generation);
            continue;
        }
        if replace {
            row["phase"] = json!("working");
            row["activity"] = json!("busy");
            write(&row);
        }
        // Wait for the real marker before counting the next slice.
        work.as_mut().unwrap().await_points(usize::from(replace));
        let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
        assert!(step.complete);
        assert_eq!(step.cloned_rows, 0);
        let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
        let after = reader.active_cut().unwrap().unwrap();
        assert_eq!(after.generation, original.generation);
        assert_eq!(after.high_water, original.high_water + i64::from(replace));
        assert!(reader.covers(&after));
        assert_eq!(step.published_cut.is_some(), replace);
    }
}

#[test]
fn cache_creation_during_a_root_check_allows_just_one_new_roster() {
    for keep_changing in [false, true] {
        let dir = fixture();
        let root = dir.path().canonicalize().unwrap();
        let file = path(&root);
        let row = live_record();
        write_at(&root, &file, &row, |publication| {
            storage::atomic_observed(&file, &row.to_string(), publication)
        }).unwrap();
        let mut work = None;
        let original = publish(&root, &mut work);
        fs::create_dir(root.join("first-cache")).unwrap();
        for i in 0..2 {
            if i == 0 || keep_changing {
                let folder = root.join(format!("more-cache-{i}"));
                work.as_mut().unwrap().before_membership = Some(Box::new(move || {
                    fs::create_dir(folder)?;
                    Ok(())
                }));
            }
            let check = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
            assert!(check.continuing && !check.complete && check.started.is_none());
            assert!(work.as_ref().unwrap().before_membership.is_none());
            work.as_mut().unwrap().await_points(0);
        }
        let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
        assert_eq!(step.complete, !keep_changing);
        assert!(!step.continuing && step.published_cut.is_none());
        if keep_changing {
            assert!(publish(&root, &mut work).generation > original.generation);
        } else {
            let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
            assert_eq!(reader.active_cut().unwrap().as_ref(), Some(&original));
            assert!(reader.covers(&original));
        }
    }
}

#[test]
fn marker_retry_reuses_only_the_exact_synced_file_and_still_needs_delivery() {
    for case in ["same", "writer", "replaced", "late"] {
        let dir = fixture();
        let root = dir.path().canonicalize().unwrap();
        let file = path(&root);
        let replace = |prompt: &str| {
            let mut row = live_record();
            row["prompt"] = json!(prompt);
            write_at(&root, &file, &row, |publication| {
                storage::atomic_observed(&file, &row.to_string(), publication)
            }).unwrap();
        };
        let reader = || Store::read_listing(&root, store::Index::Certified).unwrap();
        replace("Original");
        let mut work = None;
        let original = publish(&root, &mut work);
        replace("Next");
        let background = work.as_mut().unwrap();
        let key = background.await_points(1)[0].clone();
        background.exhaust_marker_page();
        let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
        assert!(step.continuing && !step.complete && step.published_cut.is_none());
        assert_eq!(reader().active_cut().unwrap().unwrap(), original);
        assert!(!reader().covers(&original));

        let coverage = reader().coverage_directory().unwrap();
        let active = point::certificate_slot(&reader(), &original).unwrap();
        let spare = point::CERTIFICATES.into_iter().enumerate()
            .find(|(i, name)| *i != active && coverage.path.join(name).exists()).unwrap().1;
        let version = || coverage.private_file_version(spare).unwrap().unwrap();
        let synced = version();
        let background = work.as_mut().unwrap();
        background.next_point_budget = Some(Duration::from_secs(2));
        match case {
            "writer" => replace("Latest"),
            "replaced" => {
                let bytes = fs::read(coverage.path.join(spare)).unwrap();
                coverage.replace_file(spare, &bytes).unwrap();
                assert!(version() != synced);
            }
            "late" => background.repeat_after_staging(&key),
            _ => {}
        }
        // Replacing a file with identical bytes still requires a durable
        // write. A prior pin must never turn a failed sync into a commit.
        if case != "writer" {
            repositories::directory::fail_publication_sync(Some(coverage.path.clone()));
        }
        let result = repair::background_for(&root, store::Index::Certified, &mut work);
        repositories::directory::fail_publication_sync(None);
        if case == "replaced" {
            assert!(result.unwrap_err().to_string().contains("fixture directory sync failure"));
            assert_eq!(reader().active_cut().unwrap().unwrap(), original);
            assert!(work.is_none());
            continue;
        }
        let step = result.unwrap();
        if case == "late" {
            assert!(step.continuing && step.published_cut.is_none());
            assert_eq!(reader().active_cut().unwrap().unwrap(), original);
            continue;
        }
        let cut = if let Some(cut) = step.published_cut {
            cut
        } else {
            // FSEvents can split the writer's replacement across the
            // first sentinel and the one after restaging. A late key
            // still requires a final pass, with no intermediate commit.
            assert_eq!(case, "writer", "{step:?}");
            assert!(step.continuing && step.started.is_none(), "{step:?}");
            assert_eq!(reader().active_cut().unwrap().unwrap(), original);
            work.as_mut().unwrap().next_point_budget = Some(Duration::from_secs(2));
            let last = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
            assert!(!last.continuing && last.started.is_none(), "{last:?}");
            last.published_cut.unwrap()
        };
        assert_eq!(cut.generation, original.generation);
        assert_eq!(cut.high_water, original.high_water + 1);
        assert_eq!(version() == synced, case == "same");
        assert!(reader().covers(&cut));
        let prompt: String = reader().db.query_row(
            "SELECT json_extract(seed,'$.record.prompt') FROM snapshots WHERE generation=?1",
            [cut.generation], |row| row.get(0),
        ).unwrap();
        assert_eq!(prompt, if case == "writer" { "Latest" } else { "Next" });
    }
}

#[test]
fn interrupted_redrain_rechecks_the_latest_file_and_cannot_loop() {
    for interrupt_final in [false, true] {
        let dir = fixture();
        let root = dir.path().canonicalize().unwrap();
        let file = path(&root);
        let replace = |prompt: &str| {
            let mut row = live_record();
            row["prompt"] = json!(prompt);
            write_at(&root, &file, &row, |publication| {
                storage::atomic_observed(&file, &row.to_string(), publication)
            }).unwrap();
        };
        replace("Before");
        let mut work = None;
        let original = publish(&root, &mut work);
        replace("Staged");
        let key = work.as_mut().unwrap().await_points(1)[0].clone();
        for _ in 0..2 {
            let background = work.as_mut().unwrap();
            background.next_point_budget = Some(Duration::from_secs(2));
            background.repeat_after_staging(&key);
            let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
            assert!(step.continuing && !step.complete && step.published_cut.is_none());
            assert!(step.started.is_none());
            assert_eq!(step.cloned_rows, 0);
            let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
            assert_eq!(reader.active_cut().unwrap().unwrap(), original);
            assert!(!reader.covers(&original));
        }

        // A writer can enter between slices. A staged row cannot survive
        // the yield, even for the same key with the same owner.
        replace("Latest");
        let background = work.as_mut().unwrap();
        background.next_point_budget = Some(Duration::from_secs(2));
        if interrupt_final {
            background.repeat_after_staging(&key);
        }
        let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
        assert!(!step.continuing);
        let cut = step.published_cut.unwrap_or_else(|| publish(&root, &mut work));
        if interrupt_final {
            assert!(cut.generation > original.generation);
            assert_eq!(step.started, Some(accounting::Started::Clone(accounting::CloneReason::StageEvent)));
        } else {
            assert!(step.started.is_none());
            assert_eq!(cut.generation, original.generation);
            assert_eq!(cut.high_water, original.high_water + 1);
            assert_eq!(step.cloned_rows, 0);
        }
        let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
        assert!(reader.covers(&cut));
        let prompt: String = reader.db.query_row(
            "SELECT json_extract(seed,'$.record.prompt') FROM snapshots WHERE generation=?1 AND source=?2",
            params![cut.generation, key.0], |row| row.get(0),
        ).unwrap();
        assert_eq!(prompt, "Latest");
    }
}

#[test]
fn late_native_keys_get_one_more_delivery_cut_without_publishing_a_subset() {
    for (count, deliver) in [(1, true), (2, true), (1, false), (2, false)] {
        let dir = fixture();
        let root = dir.path().canonicalize().unwrap();
        let replace = |prompt: &str| {
            for i in 0..count {
                let name = format!("codex/example/late-{i}");
                let file = root.join(format!("{}.json", storage::label_key(&name)));
                let mut row = live_record();
                row["name"] = json!(name);
                row["prompt"] = json!(prompt);
                write_at(&root, &file, &row, |publication| {
                    storage::atomic_observed(&file, &row.to_string(), publication)
                })
                .unwrap();
            }
        };
        replace("Before");
        let mut work = None;
        let original = publish(&root, &mut work);
        replace("After");

        // The writer transactions have settled. Withhold the final native
        // key from the initial drain to model both an empty and a partial
        // callback without depending on dispatch queue scheduling.
        let late = work.as_mut().unwrap().await_points(count).pop().unwrap();
        let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
        assert!(step.continuing && !step.complete && step.published_cut.is_none());
        assert_eq!(step.cloned_rows, 0);
        let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
        assert_eq!(reader.active_cut().unwrap().unwrap(), original);
        assert!(!reader.covers(&original));
        drop(reader);
        let background = work.as_mut().unwrap();
        background.next_point_budget = Some(Duration::from_secs(2));
        if deliver {
            background.deliver_key(&late);
        }
        let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
        assert!(!step.continuing);
        assert!(step.started.is_none());
        if deliver {
            let cut = step.published_cut.unwrap();
            assert_eq!(cut.generation, original.generation);
            assert_eq!(cut.high_water, original.high_water + count as i64);
            assert_eq!(step.cloned_rows, 0);
        } else {
            let step = repair::background_for(&root, store::Index::Certified, &mut work).unwrap();
            let reason = if count == 1 {
                accounting::CensusReason::MissingKeys
            } else {
                accounting::CensusReason::Settlement
            };
            assert_eq!(step.started, Some(accounting::Started::Census(reason)));
            let cut = step.published_cut.unwrap_or_else(|| publish(&root, &mut work));
            assert!(cut.generation > original.generation);
        }
        let reader = Store::read_listing(&root, store::Index::Certified).unwrap();
        let updated: i64 = reader.db.query_row(
            "SELECT count(*) FROM snapshots WHERE generation=(SELECT generation FROM meta WHERE id=1)
             AND json_extract(seed,'$.record.prompt')='After'",
            [],
            |r| r.get(0),
        ).unwrap();
        assert_eq!(updated, count as i64);
    }
}

#[test]
fn working_child_progress_uses_the_barrier_and_a_reply_rebuilds() {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    let file = path(&root);
    let mut row = live_record();
    let write = |row: &Value| {
        write_at(&root, &file, row, |publication| {
            storage::atomic_observed(&file, &row.to_string(), publication)
        })
        .unwrap();
    };
    row["phase"] = json!("working");
    row["activity"] = json!("busy");
    row["subagents"] = json!({
        "a":{"state":"working","announced":true,"started":1,"updated":2,"current_tool":"Read",
             "tracking_evidence":{"source":"hook","kind":"PreToolUse","at":2}},
        "b":{"state":"finished","reply_id":"prior"}
    });
    write(&row);
    let mut work = None;
    let original = publish(&root, &mut work);
    let seen = WatchCut::observe(&root).unwrap();
    let child = &mut row["subagents"]["a"];
    child["current_tool"] = json!("");
    child["updated"] = json!(3);
    child["tracking_evidence"] = json!({"source":"hook","kind":"PostToolUse","at":3});
    write(&row);
    work.as_mut().unwrap().await_points(1);
    let current = publish(&root, &mut work);
    assert_eq!(current.generation, original.generation);
    assert_eq!(current.high_water, original.high_water + 1);
    assert!(matches!(seen.saved_change(&root).unwrap(), watch::SavedChange::Regular));

    row["subagents"]["a"]["reply_id"] = json!("new");
    write(&row);
    work.as_mut().unwrap().await_points(1);
    assert!(publish(&root, &mut work).generation > current.generation);
}

#[test]
fn finished_children_allow_only_unchanged_roster_parent_progress() {
    let dir = fixture();
    let root = dir.path().canonicalize().unwrap();
    let file = path(&root);
    let mut row = live_record();
    let write = |row: &Value| {
        write_at(&root, &file, row, |publication| {
            storage::atomic_observed(&file, &row.to_string(), publication)
        })
        .unwrap();
    };
    row["subagents"] = json!({"a":{"state":"finished","conversation_id":"first"}});
    write(&row);
    let mut work = None;
    let original = publish(&root, &mut work);
    let seen = WatchCut::observe(&root).unwrap();
    row["phase"] = json!("tool");
    row["activity"] = json!("busy");
    row["active_tools"] = json!({"a":{"name":"Read"}});
    write(&row);
    work.as_mut().unwrap().await_points(1);
    let current = publish(&root, &mut work);
    assert_eq!(current.generation, original.generation);
    assert_eq!(current.high_water, original.high_water + 1);
    assert!(matches!(
        seen.saved_change(&root).unwrap(),
        watch::SavedChange::Regular
    ));
    row["subagents"]["a"]["conversation_id"] = json!("second");
    write(&row);
    work.as_mut().unwrap().await_points(1);
    assert!(publish(&root, &mut work).generation > current.generation);
}
