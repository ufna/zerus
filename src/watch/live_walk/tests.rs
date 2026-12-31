use super::*;
use crate::watch::tests::{test_config, Sink};

fn row(number: usize, activity: &str) -> Value {
    json!({
        "name":format!("codex/example/live-{number}"),"tracked":true,"cwd_source":"tmux",
        "session_id":format!("session-{number}"),"conversation_id":format!("conversation-{number}"),
        "run_id":format!("run-{number}"),"activity":activity
    })
}

fn listing(values: Vec<Value>) -> Listing {
    let (mut rows, meta) = catalog::split(json!({"sessions":values}));
    let slots = catalog::slots(&mut rows);
    let by_name = rows
        .iter()
        .enumerate()
        .map(|(i, (_, r))| (r["name"].as_str().unwrap().to_owned(), vec![i]))
        .collect();
    let digests = rows.iter().map(|(_, r)| catalog::row_digest(r)).collect();
    Listing {
        snapshot_order: Vec::new(),
        slots,
        by_name,
        launches: Default::default(),
        digests,
        meta,
        cut: None,
        staged: Default::default(),
        structure: Some(1),
        parents: false,
        workspaces: Default::default(),
        packed: (0..rows.len()).map(|_| None).collect(),
        live_subset: Some(catalog::LiveSubset::Complete((0..rows.len()).collect())),
        rows,
    }
}

fn held_walk(run: impl FnOnce(&mut Watch<'_>, &Sink)) {
    held_walk_with(2, run)
}

fn held_walk_with(count: usize, run: impl FnOnce(&mut Watch<'_>, &Sink)) {
    let dir = tempfile::tempdir().unwrap();
    let config = test_config(dir.path());
    let sink = Sink::default();
    let writer = Writer::spawn(
        sink.clone(),
        protocol::QUEUE_BYTES,
        Duration::from_secs(3600),
        || {},
    );
    let (results, _input) = mpsc::channel();
    let mut watch = Watch::with_root(&config, writer, results, dir.path().to_owned());
    let base = listing((1..=count).map(|i| row(i, "idle")).collect());
    watch.live_subset = base.live_subset;
    watch.by_name = base.by_name;
    watch.structure = base.structure;
    watch.rows = Arc::new(base.rows);
    watch.digests = base.digests;
    watch.slots = base.slots;
    watch.packed = base.packed;
    watch.listed = true;
    watch.indexed = true;
    watch.snapshot_sent = true;
    watch.source_revision = 51;
    watch.journal_max = 72;
    watch.revision = 8;
    for (i, (key, value)) in watch.rows.iter().enumerate() {
        watch
            .sent
            .insert(key.clone(), Sent::of(value, watch.digests[i]));
    }
    watch.listed_at = Some(Instant::now());
    watch.catalog_job = Some(CatalogJob::List);
    watch.walk_live.begin();
    run(&mut watch, &sink)
}

#[test]
fn only_an_open_replacement_with_a_free_slot_can_schedule_launch_checks() {
    held_walk(|watch, _| {
        let start = watch.listed_at.unwrap();
        let pulse = start + PULSE;
        let due = start + launches::CHECK;
        assert_eq!(watch.walk_launch_due(start, pulse), None);
        watch.journal = Some(rusqlite::Connection::open_in_memory().unwrap());
        assert_eq!(watch.walk_launch_due(start, pulse), Some(due));
        assert_eq!(
            watch.walk_launch_due(due, due + launches::CHECK_BUDGET),
            Some(due)
        );
        assert_eq!(
            watch.walk_launch_due(pulse - launches::CHECK, pulse - launches::CHECK),
            None
        );
        watch.snapshot_sent = false;
        assert_eq!(watch.walk_launch_due(start, pulse), None);
        watch.snapshot_sent = true;
        watch.walk_live.reading = Some(start);
        assert_eq!(watch.walk_launch_due(start, pulse), None);
        watch.walk_live.reading = None;
        watch.walk_live.window = Window::Confirming;
        assert_eq!(watch.walk_launch_due(start, pulse), None);
        watch.walk_live.begin();
        watch.catalog_job = None;
        assert_eq!(watch.walk_launch_due(start, pulse), None);
    });
}

#[test]
fn walk_peeks_keep_the_journal_and_regular_launch_retry_independent() {
    held_walk(|watch, _| {
        let path = watch.root.join("walk.sqlite3");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=DELETE;
             CREATE TABLE events(seq INTEGER PRIMARY KEY, name TEXT);
             INSERT INTO events VALUES(72,'first');",
        )
        .unwrap();
        let reader = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let version = source::data_version(&reader).unwrap();
        watch.data_version = Some(version);
        watch.journal = Some(reader);
        let prior = uuid::Uuid::new_v4();
        let hint = Journal::Names(BTreeSet::from([format!("session:{prior}")]));
        assert_eq!(watch.launches.next(&hint), [prior]);

        let start = watch.listed_at.unwrap();
        let first = start + launches::CHECK;
        assert_eq!(watch.peek_walk_launches(first), None);
        let next = first + launches::CHECK;
        assert_eq!(watch.walk_launch_due(first, start + PULSE), Some(next));
        let id = uuid::Uuid::new_v4();
        db.execute(
            "INSERT INTO events VALUES(73,?1)",
            [format!("session:{id}")],
        )
        .unwrap();
        assert_eq!(watch.peek_walk_launches(next), Some(vec![id]));
        assert_eq!(watch.walk_launch_due(next, start + PULSE), None);
        assert_eq!(watch.peek_walk_launches(next + PULSE), None);
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert_eq!(watch.peek_walk_launches(next + PULSE * 2), None);
        assert_eq!(watch.walk_live.next_peek, Some(next + PULSE * 3));
        db.execute_batch("ROLLBACK").unwrap();
        assert_eq!(watch.walk_live.launch_version, None);
        assert_eq!((watch.data_version, watch.journal_max), (Some(version), 72));
        watch.walk_live.begin();
        assert_eq!(watch.walk_live.next_peek, None);
        assert_eq!(watch.walk_live.peek_version, None);
        let journal = watch.poll_journal();
        assert_eq!(watch.launches.next(&journal), [id, prior]);
        assert_eq!(watch.journal_max, 73);
    });
}

fn observed(rows: Vec<Value>) -> Sample {
    Sample {
        started: Instant::now(),
        result: Ok(Some((rows, Duration::ZERO))),
        requests: Default::default(),
    }
}

#[test]
fn failed_saved_check_accepts_only_exact_requested_live_identities() {
    let base = listing((1..=4).map(|i| row(i, "idle")).collect());
    let names = |indices: &[usize]| {
        indices
            .iter()
            .map(|&i| base.rows[i].1["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let wanted = names(&[0, 2]);
    let live = &[0, 1, 2];
    let read = |rows, shape| {
        checked_sample(&wanted, live, &base.rows, Some(1), || {
            Some((rows, shape, PULSE))
        })
    };
    let rows = vec![row(3, "busy"), row(1, "busy")];
    assert_eq!(read(rows.clone(), 1), Some((rows.clone(), PULSE)));
    assert!(read(rows.clone(), 2).is_none());
    assert!(read(vec![row(1, "busy")], 1).is_none());
    assert!(read(vec![row(1, "busy"), row(1, "busy")], 1).is_none());
    for field in ["name", "session_id", "conversation_id", "run_id", "state"] {
        let mut changed = rows.clone();
        changed[1][field] = json!("foreign");
        assert!(read(changed, 1).is_none(), "{field}");
    }
    for indices in [&[][..], &[3], &[0, 3]] {
        assert!(
            checked_sample(&names(indices), live, &base.rows, Some(1), || panic!(
                "unexpected read"
            ))
            .is_none()
        );
    }
    assert!(checked_sample(&wanted, &[0, 0, 2], &base.rows, Some(1), || panic!()).is_none());
    assert!(checked_sample(&wanted, live, &base.rows, None, || panic!()).is_none());
    assert!(checked_sample(&wanted, live, &base.rows, Some(1), || None).is_none());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_quiet_saved_check_can_precede_the_first_journal_event() {
    held_walk_with(32, |watch, _| {
        let start = watch.listed_at.unwrap();
        let now = start + Duration::from_secs(2);
        watch.listing_pace.cost = Duration::from_secs(2);
        watch.listing_pace.spent = true;
        watch.live_subset = Some(catalog::LiveSubset::Checked(
            (0..32).collect(),
            Default::default(),
        ));
        for retry in [false, true] {
            watch.catalog_job = Some(CatalogJob::Refresh);
            watch.refreshed_at = Some(now);
            watch.listing_due = retry.then_some(start + Duration::from_secs(7));
            watch.publication_retry_until = retry.then_some(now + FULL);
            watch.publication_walk_only = false;
            watch.finish_refresh(Ok(RefreshRows::SavedChanged(None)), Default::default());
            let due = watch.listing_due.unwrap();
            assert_eq!(due, start + Duration::from_secs(if retry { 7 } else { 8 }));
            assert_eq!(watch.publication_retry_until, None);
            assert!(watch.stale.is_empty());
            assert!(watch.refresh_due.is_none());
            for pulse in 1..=5 {
                let at = now + PULSE * pulse;
                let (extended, budget) = watch.live_retry_policy(Some("revision_unready"));
                assert!(extended);
                assert_eq!(budget, Duration::ZERO);
                watch.probe_live_subset(at, extended);
                assert_eq!(watch.stale.len(), 32);
                watch.schedule(at, "revision_unready");
                watch.defer_live_retry(at);
                assert_eq!(watch.listing_due, Some(due));
                watch.stale.clear();
                watch.refresh_due = None;
            }
        }
    });
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn failed_saved_probe_delivers_live_rows_and_keeps_sampling_without_deferring_the_walk() {
    held_walk_with(32, |watch, sink| {
        let start = watch.listed_at.unwrap();
        let now = start + Duration::from_secs(2);
        let live: Vec<_> = (0..32).collect();
        let checks = Arc::default();
        watch.live_subset = Some(catalog::LiveSubset::Checked(
            live.clone(),
            Arc::clone(&checks),
        ));
        watch.listing_pace.cost = Duration::from_secs(2);
        watch.listing_pace.spent = true;
        watch.catalog_job = Some(CatalogJob::Refresh);
        watch.refreshed_at = Some(now);
        let probe = Probe::Checked(live.clone(), Arc::clone(&checks));
        assert!(watch.checked_sample_allowed(Some(&probe)));
        assert!(!watch.checked_sample_allowed(Some(&Probe::All)));
        assert!(!watch.checked_sample_allowed(Some(&Probe::Checked(live.clone(), Arc::default()))));
        watch.catalog_resync = true;
        assert!(!watch.checked_sample_allowed(Some(&probe)));
        watch.catalog_resync = false;
        // The empty private check set cannot certify even a quiet probe.
        let missed = read_refresh(
            Default::default(),
            false,
            Some(1),
            Some(probe),
            &watch.rows,
            true,
        );
        assert!(matches!(missed, Ok(RefreshRows::SavedChanged(None))));
        let wanted = watch.live_names(&live).unwrap();
        let sample = checked_sample(&wanted, &live, &watch.rows, Some(1), || {
            Some((
                (1..=32).map(|i| row(i, "busy")).collect(),
                1,
                Duration::ZERO,
            ))
        });
        watch.pending = true; // Metadata from the same probe.
        watch.finish_refresh(Ok(RefreshRows::SavedChanged(sample)), Default::default());
        watch.emit_catalog();
        assert!(sink.shows("\"activity\":\"busy\""));
        let due = start + Duration::from_secs(8);
        assert_eq!(watch.listing_due, Some(due));
        assert_eq!(watch.publication_retry_until, None);
        assert!(!watch.point_clean);
        assert_eq!((watch.source_revision, watch.journal_max), (51, 72));
        let (extended, budget) = watch.live_retry_policy(Some("revision_unready"));
        assert!(extended);
        assert_eq!(budget, Duration::ZERO);
        watch.probe_live_subset(now + PULSE, extended);
        assert_eq!(watch.stale, wanted);
        watch.schedule(now + PULSE, "revision_unready");
        watch.defer_live_retry(due - PULSE);
        assert_eq!(watch.listing_due, Some(due));
        watch.schedule(now + PULSE, "global_inputs");
        watch.schedule(now + PULSE, "saved_check");
        assert!(!watch.publication_walk_only);
    });
}

#[test]
fn checked_saved_rows_keep_their_probe_and_only_defer_a_bounded_live_retry() {
    held_walk(|watch, _| {
        let now = Instant::now();
        let ceiling = now + FULL;
        let checked = |indices| catalog::LiveSubset::Checked(indices, Default::default());
        for indices in [Vec::new(), (0..=LIVE_SAMPLE_LIMIT).collect()] {
            watch.live_subset = Some(checked(indices));
            assert!(!watch.can_defer_publication());
        }
        watch.live_subset = Some(checked(vec![0, 1]));
        assert!(watch.complete_live_subset().is_none());
        assert_eq!(watch.can_defer_publication(), cfg!(target_os = "macos"));

        watch.listing_due = Some(now);
        watch.publication_retry_until = Some(ceiling);
        watch.defer_live_retry(now);
        if cfg!(target_os = "macos") {
            assert_eq!(watch.listing_due, Some(now + 3 * PULSE));
            watch.schedule(now, "revision_unready");
            watch.defer_live_retry(ceiling - PULSE);
            assert_eq!(watch.listing_due, Some(ceiling));
        } else {
            assert_eq!(watch.listing_due, Some(now));
        }
        watch.probe(now);
        assert!(matches!(watch.probe_due, Some(Probe::Checked(..))));
        watch.schedule(now, "row_refresh_unavailable");
        assert!(watch.publication_retry_until.is_none());
        assert!(watch.listing_due.is_some_and(|due| due < ceiling));
        assert_eq!((watch.source_revision, watch.journal_max), (51, 72));
    });
}

#[test]
fn live_admission_requires_a_lone_retry_and_recent_activity_on_a_delivered_roster() {
    held_walk_with(32, |watch, _| {
        let now = watch.listed_at.unwrap();
        watch.catalog_job = None;
        watch.listing_due = Some(now);
        #[cfg(target_os = "macos")]
        { watch.publication_activity = now; }
        assert!(watch.admission(now) == WatchAdmission::Replacement);
        watch.publication_retry_until = Some(now + FULL);
        assert_eq!(watch.admission(now) == WatchAdmission::LiveRetry, cfg!(target_os = "macos"));
        assert!(watch.admission(now + 3 * PULSE) == WatchAdmission::Replacement);
        watch.catalog_resync = true;
        assert!(watch.admission(now) == WatchAdmission::Replacement);
        watch.catalog_resync = false;
        watch.listed = false;
        assert!(watch.admission(now) == WatchAdmission::Initial);
        watch.listed = true;
        watch.schedule(now, "revision_tombstone");
        assert!(watch.admission(now) == WatchAdmission::Replacement);
    });
}

#[test]
fn mixed_updates_sample_only_live_rows_and_keep_the_required_replacement() {
    held_walk_with(33, |watch, _| {
        let start = watch.listed_at.unwrap();
        let now = start + Duration::from_secs(2);
        let name = |i: usize| watch.rows[i].1["name"].as_str().unwrap().to_owned();
        let names = BTreeSet::from([name(1), name(32)]);
        let expected = (0..32).map(name).collect::<BTreeSet<_>>();
        watch.catalog_job = None;
        watch.live_subset = Some(catalog::LiveSubset::Checked((0..32).collect(), Default::default()));
        watch.listing_pace.cost = Duration::from_secs(1);
        watch.listing_pace.spent = true;
        watch.schedule(now, "publication_pending");
        watch.publication_retry_until = Some(now + FULL);
        let due = watch.listing_due.unwrap();
        assert!(due > now);
        assert!(watch.schedule_mixed_batch(now, &names));
        assert_eq!(watch.stale, expected);
        assert_eq!(watch.refresh_deadline(), Some(now));
        assert_eq!(watch.publication_retry_until, None);
        assert_eq!(watch.live_retry_policy(Some("revision_unready")), (true, Duration::ZERO));
        watch.defer_live_retry(due - PULSE);
        assert_eq!(watch.listing_due, Some(due));
        assert_eq!((watch.source_revision, watch.journal_max), (51, 72));
        watch.schedule(now, "global_inputs");
        assert_eq!(watch.live_retry_policy(Some("revision_unready")), (false, Duration::ZERO));
    });
}

#[test]
fn mixed_updates_require_unambiguous_coverage_and_no_conflicting_work() {
    held_walk_with(4, |watch, _| {
        let now = Instant::now();
        let names: Vec<_> = watch.rows.iter().map(|(_, r)| r["name"].as_str().unwrap().to_owned()).collect();
        let pair = |i: usize, j: usize| BTreeSet::from([names[i].clone(), names[j].clone()]);
        let mixed = pair(0, 3);
        watch.catalog_job = None;
        watch.live_subset = Some(catalog::LiveSubset::Mixed(vec![0, 1]));
        assert!(!watch.schedule_mixed_batch(now, &mixed));
        watch.live_subset = Some(catalog::LiveSubset::Complete(vec![0, 1]));
        assert!(!watch.schedule_mixed_batch(now, &pair(0, 1)));
        assert!(!watch.schedule_mixed_batch(now, &pair(2, 3)));
        watch.by_name.get_mut(&names[3]).unwrap().push(2);
        assert!(!watch.schedule_mixed_batch(now, &mixed));
        watch.by_name.get_mut(&names[3]).unwrap().pop();
        watch.probe_due = Some(Probe::All);
        assert!(!watch.schedule_mixed_batch(now, &mixed));
        watch.probe_due = None;
        assert_eq!(watch.listing_due, None);
        watch.schedule(now, "revision_tombstone");
        assert!(!watch.schedule_mixed_batch(now, &mixed));
        assert!(watch.stale.is_empty());
        assert!(!watch.publication_walk_only);
    });
}

#[test]
fn pending_saved_publication_allows_live_reads_without_delaying_the_walk() {
    held_walk_with(32, |watch, _| {
        let start = watch.listed_at.unwrap();
        watch.catalog_job = None;
        watch.listing_due = None;
        watch.listing_pace.cost = Duration::from_secs(3);
        watch.listing_pace.spent = true;
        watch.live_subset = Some(catalog::LiveSubset::Checked((0..32).collect(), Default::default()));
        watch.schedule(start + Duration::from_secs(4), "point_pending");
        let due = start + Duration::from_secs(12);
        assert_eq!(watch.listing_due, Some(due));

        let event = start + Duration::from_secs(7);
        let (extended, budget) = watch.live_retry_policy(Some("revision_unready"));
        assert!(extended);
        assert_eq!(budget, Duration::ZERO);
        watch.probe_live_subset(event, extended);
        watch.schedule(event + DEBOUNCE, "revision_unready");
        watch.defer_live_retry(event);
        assert_eq!(watch.refresh_deadline(), Some(event));
        assert_eq!(watch.stale.len(), 32);
        assert_eq!(watch.listing_due, Some(due));
        assert_eq!(watch.publication_retry_until, None);
        assert_eq!((watch.source_revision, watch.journal_max), (51, 72));

        watch.schedule(event, "row_refresh_unavailable");
        assert_eq!(watch.live_retry_policy(Some("revision_unready")), (false, Duration::ZERO));
    });
}

#[test]
fn large_roster_serves_new_activity_between_failed_publication_attempts() {
    let n = 32;
    held_walk_with(n, |watch, _| {
        let now = watch.listed_at.unwrap();
        let ceiling = now + FULL;
        watch.catalog_job = None;
        watch.live_subset = Some(catalog::LiveSubset::Checked((0..n).collect(), Default::default()));
        watch.listing_due = Some(now + LISTING_GAP);
        // An ordinary queued walk must still start on time.
        watch.defer_live_retry(now);
        assert_eq!(watch.listing_due, Some(now + LISTING_GAP));
        assert_eq!(watch.live_retry_policy(Some("revision_stamp")), (false, Duration::ZERO));

        watch.publication_retry_until = Some(ceiling);
        for cause in ["revision_stamp", "journal_pending", "revision_unready", "index_pending"] {
            let (extended, budget) = watch.live_retry_policy(Some(cause));
            assert!(extended);
            assert_eq!(budget, Duration::ZERO);
            watch.probe_live_subset(now, extended);
            assert_eq!(watch.stale.len(), n);
            assert!(watch.pulse_batch());
            assert_eq!(watch.refresh_deadline(), Some(now));
            watch.schedule(now, cause);
            watch.defer_live_retry(now);
            assert_eq!(watch.listing_due, Some(now + 3 * PULSE));
            assert_eq!(watch.publication_retry_until, Some(ceiling));
            watch.stale.clear();
            watch.refresh_due = None;
        }
        watch.schedule(ceiling - PULSE, "revision_gap");
        watch.defer_live_retry(ceiling - PULSE);
        watch.defer_live_retry(ceiling + PULSE);
        assert_eq!(watch.listing_due, Some(ceiling));
        assert_eq!((watch.source_revision, watch.journal_max), (51, 72));
        for cause in ["revision_tombstone", "journal_unknown", "global_inputs", "row_refresh_unavailable"] {
            watch.listing_due = Some(ceiling);
            watch.publication_retry_until = Some(ceiling);
            watch.schedule(now, cause);
            watch.defer_live_retry(now);
            assert_eq!(watch.publication_retry_until, None);
            assert_eq!(watch.listing_due, Some(now + LISTING_GAP));
        }
    });
}

#[test]
fn large_retry_needs_a_delivered_roster_and_no_output_pressure() {
    let n = LIVE_SAMPLE_LIMIT + 1;
    held_walk_with(n, |watch, _| {
        let now = Instant::now();
        watch.publication_retry_until = Some(now + FULL);
        watch.listing_due = Some(now);
        assert!(!watch.can_defer_publication());
        watch.catalog_job = None;
        assert!(watch.can_defer_publication());
        watch.pending = true;
        assert!(!watch.can_defer_publication());
        watch.pending = false;
        watch.catalog_resync = true;
        assert!(!watch.can_defer_publication());
        watch.catalog_resync = false;
        watch.snapshot_sent = false;
        assert!(!watch.can_defer_publication());
        watch.snapshot_sent = true;
        watch.live_subset = Some(catalog::LiveSubset::Mixed((0..n).collect()));
        assert!(!watch.can_defer_publication());
        watch.live_subset = Some(catalog::LiveSubset::Complete((0..=catalog::INDEXED_LIVE_LIMIT).collect()));
        assert!(!watch.can_defer_publication());
    });
}

#[test]
fn mixed_sample_only_updates_its_tracked_slots_and_keeps_full_probes() {
    held_walk(|watch, sink| {
        watch.live_subset = Some(catalog::LiveSubset::Mixed(vec![1]));
        assert!(!watch.can_defer_publication());
        let before = watch.rows[0].clone();
        let requests = Default::default();
        watch.publish_walk_rows(vec![row(1, "busy")], &requests);
        assert_eq!(watch.revision, 8);
        watch.publish_walk_rows(vec![row(2, "busy")], &requests);
        assert!(sink.shows("\"activity\":\"busy\""));
        assert_eq!(watch.rows[0], before);
        assert_eq!((watch.revision, watch.source_revision, watch.journal_max), (9, 51, 72));
        let now = Instant::now();
        watch.full_observed_at = Some(now - FULL);
        watch.finish_catalog_pulse(now, None, BTreeSet::new());
        assert!(matches!(watch.probe_due, Some(Probe::All)));
        assert!(watch.listing_due.is_some());
        let mut stopped = row(2, "idle");
        stopped["state"] = json!("stopped");
        assert!(watch.apply_refresh(vec![stopped], &requests));
        assert!(watch.small_targets().is_none());
    });
}

#[test]
fn large_walk_samples_require_the_entire_verified_roster_and_confirm_conflicts() {
    let n = LIVE_SAMPLE_LIMIT + 1;
    held_walk_with(n, |watch, _| {
        let live: Vec<_> = (0..n).collect();
        watch.live_subset = Some(catalog::LiveSubset::Mixed(live.clone()));
        assert!(watch.live_read_targets().is_none());
        watch.live_subset = Some(catalog::LiveSubset::Checked(live, Default::default()));
        assert_eq!(watch.live_read_targets().unwrap().len(), n);
        assert!(watch.small_targets().is_none());
        let mut rows: Vec<_> = (1..=n).rev().map(|i| row(i, "busy")).collect();
        rows[0]["conversation_id"] = json!("foreign");
        watch.publish_walk_rows(rows.clone(), &Default::default());
        assert!(watch.walk_live.exposed.is_empty());
        rows[0] = row(n, "busy");
        watch.publish_walk_rows(rows, &Default::default());
        assert_eq!(watch.walk_live.exposed.len(), n);
        assert_eq!((watch.source_revision, watch.journal_max), (51, 72));
        let mut next = listing((1..=n).map(|i| row(i, "idle")).collect());
        let conflicts = next.conflicts(&watch.walk_live.exposed, &watch.slots, &watch.digests);
        assert_eq!(conflicts.len(), n);
        let fresh = (1..=n).map(|i| row(i, "busy")).collect();
        assert!(next.merge_live(&conflicts, observed(fresh)));
        assert!(next.rows.iter().all(|(_, row)| row["activity"] == "busy"));
    });
}

#[test]
fn publish_during_walk_then_resample_conflicts_by_run_not_position() {
    held_walk(|watch, sink| {
        assert!(watch.walk_rows_ready());
        let requests = Default::default();
        watch.publish_walk_rows(vec![row(2, "idle"), row(1, "busy")], &requests);
        assert!(sink.shows("\"activity\":\"busy\""));
        assert_eq!(
            (watch.revision, watch.source_revision, watch.journal_max),
            (9, 51, 72)
        );
        assert!(watch.catalog_job == Some(CatalogJob::List));
        watch.publish_walk_rows(vec![row(1, "busy"), row(2, "idle")], &requests);
        assert_eq!(watch.revision, 9);
        let mut replacement = listing(vec![row(2, "idle"), row(1, "idle")]);
        let conflicts =
            |l: &Listing| l.conflicts(&watch.walk_live.exposed, &watch.slots, &watch.digests);
        let keys = conflicts(&replacement);
        assert_eq!(keys, BTreeSet::from([catalog::key(&row(1, "busy"))]));
        assert!(!replacement.merge_live(&keys, observed(vec![row(2, "busy")])));
        assert!(replacement.merge_live(&keys, observed(vec![row(1, "busy")])));
        assert!(conflicts(&replacement).is_empty());
        assert!(catalog::diff(&watch.sent, &replacement.rows, &replacement.digests).is_empty());
        // Removal, another run under the same name and a saved transition
        // belong to the full listing. An interim sample cannot resurrect them.
        assert!(conflicts(&listing(vec![row(2, "idle")])).is_empty());
        let mut next = row(1, "idle");
        next["run_id"] = json!("next-run");
        assert!(conflicts(&listing(vec![next])).is_empty());
        let mut stopped = row(1, "idle");
        stopped["state"] = json!("stopped");
        assert!(conflicts(&listing(vec![stopped])).is_empty());
    })
}

#[test]
fn reject_the_whole_sample_on_identity_change_and_drop_late_results() {
    held_walk(|watch, _| {
        for field in [
            "name",
            "run_id",
            "session_id",
            "conversation_id",
            "state",
            "parent",
        ] {
            let mut changed = row(2, "busy");
            changed[field] = json!("replacement");
            watch.publish_walk_rows(vec![row(1, "busy"), changed], &Default::default());
        }
        watch.publish_walk_rows(vec![row(1, "busy")], &Default::default());
        watch.publish_walk_rows(vec![row(1, "busy"), row(1, "busy")], &Default::default());
        watch.walk_live.reading = watch.listed_at;
        watch.listed_at = Some(watch.listed_at.unwrap() + PULSE);
        watch.walk_live.begin();
        watch.finish_walk_rows(observed(vec![row(1, "busy"), row(2, "busy")]));
        assert!(watch.walk_live.reading.is_none());
        assert!(watch.walk_live.exposed.is_empty());
        assert_eq!(watch.revision, 8);
        assert_eq!(watch.rows[0].1["activity"], "idle");
        watch.catalog_resync = true;
        assert!(!watch.walk_rows_ready());
        watch.catalog_resync = false;
        watch.snapshot_page = Some((1, 1));
        assert!(!watch.walk_rows_ready());
        watch.snapshot_page = None;
        watch.walk_live.window = Window::Confirming;
        assert!(!watch.walk_rows_ready());
        watch.walk_live.window = Window::Retry;
        watch.walk_live.begin();
        assert!(!watch.walk_rows_ready());
        watch.walk_live.begin();
        assert!(watch.walk_rows_ready());
    })
}

#[test]
fn preserve_full_parent_decoration_only_for_unchanged_links_and_liveness() {
    held_walk(|watch, _| {
        watch.parents = true;
        Arc::get_mut(&mut watch.rows).unwrap()[0].1["parent"] =
            json!({"session_id":"other","state":"live"});
        let mut child = row(1, "busy");
        child["parent"] = json!({"session_id":"other","state":"missing"});
        let mut exited = row(2, "idle");
        exited["process_state"] = json!("exited");
        watch.publish_walk_rows(vec![child.clone(), exited], &Default::default());
        assert_eq!(watch.revision, 8);
        watch.publish_walk_rows(vec![child, row(2, "idle")], &Default::default());
        assert_eq!(watch.rows[0].1["parent"]["state"], "live");
        assert_eq!(watch.revision, 9);
    })
}

#[test]
fn launch_between_walks_survives_pending_admission_and_one_stale_roster() {
    held_walk(|watch, _| {
        watch.catalog_job = None;
        let mut added = row(3, "idle");
        added["session_id"] = json!(uuid::Uuid::new_v4());
        added["launch_id"] = json!(uuid::Uuid::new_v4());
        let key = catalog::key(&added);
        watch.append_launches(vec![added], 42, &Default::default());
        assert!(watch.sent.contains_key(&key));
        watch.walk_live.begin();
        watch.settle_listing(Err(crate::state::WatchCut::retry_listing()), 0);
        watch.walk_live.begin();
        let previous = listing(vec![row(1, "idle"), row(2, "idle")]);
        assert!(watch.reject_stale_launches(&previous));
        assert!(watch.slots.contains_key(&key));
        watch.walk_live.begin();
        assert!(!watch.reject_stale_launches(&previous));
    })
}

#[test]
fn an_older_walk_cannot_remove_a_just_delivered_launch_and_the_retry_can_observe_exit() {
    held_walk(|watch, _| {
        let key = watch.rows[1].0.clone();
        let old = listing(vec![row(1, "idle")]);
        watch.walk_live.track_launch(&key);
        assert!(watch.reject_stale_launches(&old));
        assert!(watch.sent.contains_key(&key));
        assert!(watch.slots.contains_key(&key));
        assert_eq!(watch.source_revision, 51);
        assert!(matches!(watch.walk_live.window, Window::Retry));
        watch.walk_live.begin();
        assert!(matches!(watch.walk_live.window, Window::Closed));
        assert!(!watch.reject_stale_launches(&old));
    });
}
