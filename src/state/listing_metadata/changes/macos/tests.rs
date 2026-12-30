use super::*;

#[test]
fn only_distinct_keys_can_extend_an_initial_wait_once() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let key = |n| Key(format!("bindings/{n:064x}.json"));
    let mut wait = BindingWait::Idle;
    for ms in (0..=280).step_by(20) {
        assert_eq!(wait.observe(key(1), at(ms)), at(ms + 32));
    }
    assert_eq!(wait.observe(key(1), at(300)), at(320));
    assert_eq!(wait.observe(key(2), at(301)), at(371));
    for ms in (360..=540).step_by(60) {
        assert_eq!(wait.observe(key(ms), at(ms)), at(ms + 70));
    }
    assert_eq!(wait.observe(key(3), at(600)), at(640));
    assert_eq!(wait.observe(key(4), at(650)), at(640));

    let mut expired = BindingWait::Idle;
    expired.observe(key(1), start);
    assert_eq!(expired.observe(key(2), at(320)), at(320));
    let mut continuation = BindingWait::Fixed(at(200));
    for ms in [0, 60, 120, 180] {
        assert_eq!(
            continuation.observe(key(ms), at(ms)),
            at((ms + 70).min(200))
        );
    }
}

#[test]
fn ignored_cache_paths_preserve_loss_markers_and_nearby_sources() {
    let root = Path::new("/state");
    for name in [
        "process-index/coverage-lost.json",
        "presence-v1/desktop-presence.json",
        "presence-v1/.desktop-presence.json.staging",
        "scan-cache",
        "scan-cache/.hgs-pending",
        "scan-cache/result.json",
        "content-search-v1",
        "content-search-v1/index.sqlite3-journal",
        "content-search-v1/worker.json",
        "replica/changes",
        "telemetry/queue.sqlite3",
        "analytics/index.sqlite3",
        "listing-metadata/writer.lock",
        "events.sqlite3",
        "events.sqlite3-wal",
        "events.sqlite3-shm",
        "events.sqlite3-journal",
    ] {
        let path = root.join(name);
        assert!(auxiliary(root, &path, EVENT_CREATED));
        for flag in [
            EVENT_MUST_SCAN,
            EVENT_USER_DROPPED,
            EVENT_KERNEL_DROPPED,
            EVENT_IDS_WRAPPED,
            EVENT_ROOT_CHANGED,
            EVENT_MOUNT,
            EVENT_UNMOUNT,
        ] {
            assert!(!auxiliary(root, &path, flag | EVENT_CREATED));
        }
    }
    let marker = root
        .join("listing-metadata")
        .join(Directory::LISTING_BARRIER);
    assert!(!auxiliary(root, &marker, EVENT_RENAMED));
    for name in [
        "",
        "sessions",
        "bindings",
        "labels/changed",
        "renames/change",
        "name_routes",
        "process-index-other",
        "scan-cache-other/result.json",
        "content-search-v10/index.sqlite3",
        "replica-old/changes",
        "analytics.json",
        "labels/telemetry",
        "name_routes/content-search-v1",
        "bindings/scan-cache",
        "events.sqlite3-wal.json",
        "opencode/bindings/events.sqlite3.json",
        "/elsewhere/events.sqlite3",
    ] {
        assert!(!auxiliary(root, &root.join(name), EVENT_RENAMED));
    }
}

#[test]
fn nested_store_callbacks_leave_capacity_for_bindings_markers_and_loss() {
    let root = PathBuf::from("/state");
    let queue = Mutex::new(State { root: root.clone(), ..State::default() });
    let send = |paths: &[&CString], flags: &[u32]| {
        let paths: Vec<_> = paths.iter().map(|p| p.as_ptr()).collect();
        let ids = vec![1; paths.len()];
        assert_eq!(flags.len(), paths.len());
        deliver(std::ptr::null_mut(), std::ptr::from_ref(&queue).cast_mut().cast(),
            paths.len(), paths.as_ptr(), flags.as_ptr(), ids.as_ptr());
    };
    let search = CString::new("/state/content-search-v1/index.sqlite3-journal").unwrap();
    let replica = CString::new("/state/replica/update").unwrap();
    let batch = [&search, &replica].repeat(128);
    for _ in 0..=QUEUE_EVENTS / batch.len() {
        send(&batch, &[EVENT_CREATED; 256]);
    }
    let binding = CString::new(format!("/state/{:064x}.json", 1)).unwrap();
    let marker = CString::new(format!("/state/listing-metadata/{}", Directory::LISTING_BARRIER)).unwrap();
    send(&[&binding, &replica, &marker, &search],
        &[EVENT_RENAMED, EVENT_CREATED, EVENT_RENAMED, EVENT_MUST_SCAN]);
    let mut state = queue.lock().unwrap();
    assert_eq!(state.restart, None);
    assert_eq!(state.events.len(), 3);
    assert!(Key::at(&root, &state.pop().unwrap().path).is_some());
    assert_eq!(state.pop().unwrap().path.as_os_str().as_bytes(), marker.as_bytes());
    assert_eq!(state.pop().unwrap().flags, EVENT_MUST_SCAN);
    assert_eq!(state.queued_bytes, 0);
}

fn scratch() -> tempfile::TempDir {
    // Darwin may spell TMPDIR through /var, a link to /private/var. The
    // descriptor walk and FSEvents must use the same canonical spelling.
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

#[test]
fn a_delivered_marker_does_not_cover_a_later_directory_stamp() {
    let root = scratch();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    feed.start_barrier().unwrap();
    let before = feed.barrier_dirs.clone().unwrap();
    // Model the empty drain of the first marker without consuming any
    // notification for the later addition.
    feed.pending.clear();
    feed.barrier_started = None;
    feed.dirty = false;
    assert!(feed.covers_directories(&before));
    fs::create_dir(root.path().join("bindings")).unwrap();
    let after = repair::directory_stamps(&feed.existing_namespaces[&feed.root], true).unwrap();
    assert_ne!(before, after);
    assert!(!feed.covers_directories(&after));
    assert!(feed.dirty);
    assert!(!feed.covers_directories(&before));
}

#[test]
fn a_late_membership_marker_remains_queued_until_the_real_drain() {
    let root = scratch();
    let shared = root.path().join("listing-metadata");
    let certified = shared.join(store::Index::CERTIFIED);
    fs::create_dir_all(&certified).unwrap();
    for folder in [&shared, &certified] {
        fs::write(folder.join("index.sqlite3"), b"fixture").unwrap();
    }
    fs::create_dir(root.path().join(coverage::DIRECTORY)).unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    let idle = IdlePublication::observe(root.path(), Instant::now() - Duration::from_secs(4)).unwrap();

    // Both the first wait and the idle Watch interval have expired.
    // The marker still has time if all inputs match. No real marker is written.
    feed.barrier_started = Some(Instant::now() - Duration::from_secs(3));
    feed.pending.insert(feed.marker.clone());
    feed.inject_at(&feed.marker, EVENT_RENAMED); // stale id
    feed.inject_at(&root.path().join("desktop-presence.json"), EVENT_RENAMED);
    let state = feed.state.clone();
    let path = feed.marker.clone();
    let late = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(40));
        let mut state = state.lock().unwrap();
        state.push(RawEvent { id: 1, path, flags: EVENT_RENAMED });
        state.delivered.notify_one();
    });
    feed.wait_for_membership_marker(Some(&idle));
    assert!(feed.pending.contains(&feed.marker));
    let batch = feed.drain(256).unwrap();
    late.join().unwrap();
    assert!(batch.caught_up && !batch.restart && batch.keys.is_empty());
    assert!(batch.entries >= 3);
}

fn collect(feed: &mut Changes, limit: usize, expected: usize) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    // On a previously quiet stream the first callback supplies the key
    // and only then does drain send the marker. Bound both deliveries.
    let until = Instant::now() + 2 * DELIVERY_TIMEOUT;
    while Instant::now() < until {
        let batch = feed.drain(limit).unwrap();
        assert!(batch.entries <= limit && !batch.restart);
        keys.extend(batch.keys.into_iter().map(|key| key.0));
        if batch.caught_up && keys.len() == expected {
            return keys;
        }
        if feed.barrier_started.is_some() {
            feed.wait_for_scan_delivery();
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let queued = feed.state.lock().unwrap().events.len();
    panic!(
        "native feed did not deliver {expected} sources through its barrier; got {}; after={} pending={:?} queued={queued} started={:?}",
        keys.len(),
        feed.after,
        feed.pending,
        feed.barrier_started
    );
}

#[test]
fn actual_directory_events_are_bounded_candidates_through_the_delivery_barrier() {
    let root = scratch();
    fs::create_dir(root.path().join("bindings")).unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    for n in 0..32 {
        fs::write(
            root.path()
                .join("bindings")
                .join(format!("{:064x}.json", n)),
            b"the hint never reads this body",
        )
        .unwrap();
    }
    feed.wait_for_activity();
    let keys = collect(&mut feed, 3, 32);
    assert_eq!(keys.len(), 32);
    assert!(feed.state.lock().unwrap().events.len() <= QUEUE_EVENTS);
    assert!(feed.drain(3).unwrap().caught_up);
}

#[test]
fn quiet_checks_never_consume_controls_or_bypass_a_barrier() {
    let root = scratch();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    assert!(!feed.quiet());
    collect(&mut feed, 256, 0);
    assert!(feed.quiet());
    feed.barrier_started = Some(Instant::now());
    assert!(!feed.quiet());
    feed.barrier_started = None;
    feed.inject_at(&root.path().join("renames/change"), 0);
    assert!(!feed.quiet());
    let batch = feed.drain(256).unwrap();
    assert!(batch.rename && batch.restart);
    assert_eq!(batch.restart_reason, Some(FeedRestart::Control));
    feed.state.lock().unwrap().restart = Some(FeedRestart::InvalidCallback);
    assert!(!feed.quiet());
    assert!(feed.drain(256).unwrap().restart);
}

#[test]
fn a_stale_sentinel_cannot_complete_a_later_barrier() {
    let root = scratch();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    let marker = feed.marker.clone();
    feed.after = 100;
    feed.pending.insert(marker.clone());
    feed.barrier_started = Some(Instant::now());
    for (id, complete) in [(100, false), (101, true)] {
        feed.state.lock().unwrap().push(RawEvent {
            id,
            path: marker.clone(),
            flags: 0x11800,
        });
        feed.finish_burst(true);
        assert!(feed.pending.contains(&marker));
        assert_eq!(feed.state.lock().unwrap().events.front().unwrap().id, id);
        assert_eq!(feed.drain(256).unwrap().caught_up, complete);
    }
}

#[test]
fn slow_scan_waits_for_a_real_marker_and_never_renews_its_deadline() {
    let root = scratch();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    // Simulate a daemon that is already three seconds behind. Do not send
    // a real marker, so the stream cannot complete the barrier on its own.
    let start = Instant::now() - Duration::from_secs(3);
    feed.barrier_started = Some(start);
    feed.pending.insert(feed.marker.clone());
    feed.after = 10;
    assert!(!feed.drain(256).unwrap().caught_up);
    // Darwin may still report creation of the temporary root. A queued
    // notification must wake the worker and remain available to drain.
    let mut slept = false;
    for _ in 0..4 {
        let before = Instant::now();
        feed.wait_for_scan_delivery();
        let elapsed = before.elapsed();
        let batch = feed.drain(256).unwrap();
        assert!(!batch.caught_up && !batch.restart && batch.keys.is_empty());
        if batch.entries == 0 {
            assert!(elapsed >= SCAN_POLL);
            slept = true;
            break;
        }
    }
    assert!(slept);
    assert_eq!(feed.barrier_started, Some(start));
    feed.inject_at(&feed.marker, EVENT_RENAMED);
    feed.wait_for_scan_delivery();
    let stale = feed.drain(256).unwrap();
    assert!(!stale.caught_up && !stale.restart && stale.entries > 0);
    assert_eq!(feed.barrier_started, Some(start));

    let binding = root.path().join(format!("bindings/{:064x}.json", 1));
    feed.inject_at(&binding, EVENT_REMOVED);
    feed.state.lock().unwrap().push(RawEvent {
        id: 11, path: feed.marker.clone(), flags: EVENT_RENAMED,
    });
    feed.wait_for_scan_delivery();
    let next = feed.drain(1).unwrap();
    assert!(!next.caught_up && !next.restart && next.keys.len() == 1);
    assert!(feed.drain(256).unwrap().caught_up);

    feed.pending.insert(feed.marker.clone());
    feed.barrier_started = Some(Instant::now() - DELIVERY_TIMEOUT);
    feed.wait_for_scan_delivery();
    assert!(feed.drain(256).is_err());
    feed.inject(EVENT_MUST_SCAN);
    assert!(feed.drain(256).unwrap().restart);
}

#[test]
fn native_queue_buffers_several_pages_within_the_original_path_budget() {
    let root = scratch();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    for i in 0..690 {
        feed.inject_at(&root.path().join(format!("bindings/{i:064x}.json")), EVENT_CREATED);
    }
    let first = feed.drain(256).unwrap();
    assert_eq!(first.entries, 256);
    assert!(!first.restart && !first.caught_up);
    let mut keys: BTreeSet<_> = first.keys.into_iter().map(|k| k.0).collect();
    keys.extend(collect(&mut feed, 256, 690 - keys.len()));
    assert_eq!(keys.len(), 690);

    let mut state = State::default();
    let long = || RawEvent {
        id: 1,
        path: PathBuf::from("a".repeat(PATH_BYTES)),
        flags: 0,
    };
    for _ in 0..256 {
        assert!(state.push(long()));
    }
    assert_eq!(state.queued_bytes, QUEUE_PATH_BYTES);
    state.pop().unwrap();
    assert_eq!(state.queued_bytes, QUEUE_PATH_BYTES - PATH_BYTES);
    assert!(state.push(long()));
    assert!(!state.push(long()));
    assert_eq!(state.restart, Some(FeedRestart::QueueFull));
}

#[test]
fn every_native_loss_or_queue_overflow_requires_a_new_census() {
    for (flags, reason) in [
        (EVENT_MUST_SCAN, FeedRestart::MustScan),
        (EVENT_USER_DROPPED | EVENT_MUST_SCAN, FeedRestart::UserDropped),
        (EVENT_KERNEL_DROPPED | EVENT_MUST_SCAN, FeedRestart::KernelDropped),
        (EVENT_ROOT_CHANGED, FeedRestart::RootChanged),
        (EVENT_IDS_WRAPPED, FeedRestart::IdsWrapped),
        (EVENT_MOUNT, FeedRestart::VolumeChanged),
        (EVENT_UNMOUNT, FeedRestart::VolumeChanged),
    ] {
        let root = scratch();
        let mut feed = Changes::new(root.path()).unwrap().unwrap();
        feed.inject(flags);
        feed.wait_for_activity();
        assert!(!feed.quiet());
        let batch = feed.drain(256).unwrap();
        assert!(
            batch.restart && !batch.caught_up,
            "loss flag {flags} claimed coverage"
        );
        assert_eq!(batch.restart_reason, Some(reason));
    }
    let root = scratch();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    for _ in 0..=QUEUE_EVENTS {
        feed.inject(0);
    }
    feed.wait_for_activity();
    let batch = feed.drain(256).unwrap();
    assert!(batch.restart && !batch.caught_up);
    assert_eq!(batch.restart_reason, Some(FeedRestart::QueueFull));
    assert!(feed.state.lock().unwrap().events.len() <= QUEUE_EVENTS);
}

#[test]
fn the_delivery_barrier_never_creates_absent_namespaces() {
    let root = scratch();
    fs::create_dir(root.path().join("bindings")).unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    let absent: Vec<_> = feed
        .namespaces
        .iter()
        .filter(|path| !feed.existing_namespaces.contains_key(*path))
        .cloned()
        .collect();
    assert!(!absent.is_empty());
    feed.drain(256).unwrap();
    for path in absent {
        assert!(!path.exists(), "barrier created {}", path.display());
    }
}

#[test]
fn existing_namespace_creation_notifications_do_not_force_a_census() {
    let root = scratch();
    let bindings = root.path().join("bindings");
    fs::create_dir(&bindings).unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    for path in [root.path(), bindings.as_path()] {
        feed.inject_at(path, 0x28100);
    }
    assert!(!feed.drain(256).unwrap().restart);
    feed.inject_at(&bindings, EVENT_REMOVED | EVENT_IS_DIR);
    assert!(feed.drain(256).unwrap().restart);
}

#[test]
fn a_new_namespace_never_continues_the_old_feed_coverage() {
    let root = scratch();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    fs::create_dir(root.path().join("sessions")).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        let batch = feed.drain(256).unwrap();
        if batch.restart {
            assert!(!batch.caught_up);
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("new native namespace did not invalidate the old feed");
}

#[test]
fn a_replaced_namespace_cannot_receive_an_outstanding_barrier() {
    let root = scratch();
    let bindings = root.path().join("bindings");
    fs::create_dir(&bindings).unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    fs::rename(&bindings, root.path().join("saved")).unwrap();
    fs::create_dir(&bindings).unwrap();
    assert!(feed.start_barrier().is_err());
    assert!(!bindings.join(Directory::LISTING_BARRIER).exists());
}

#[test]
fn namespace_moves_and_rename_controls_restart_the_feed() {
    let root = scratch();
    for (name, flags, rename) in [
        ("bindings", EVENT_RENAMED | EVENT_IS_DIR, false),
        ("renames/request.json", EVENT_CREATED, true),
    ] {
        let mut feed = Changes::new(root.path()).unwrap().unwrap();
        feed.inject_at(&root.path().join(name), flags);
        let batch = feed.drain(256).unwrap();
        assert!(batch.restart && !batch.caught_up);
        assert_eq!(batch.rename, rename);
        assert_eq!(batch.restart_reason, Some(if rename {
            FeedRestart::Control
        } else {
            FeedRestart::Namespace
        }));
    }
}

#[test]
fn macos_qualification_uses_the_native_consumer() {
    let root = scratch();
    assert!(super::super::qualified());
    assert!(super::super::Changes::new(root.path()).unwrap().is_some());
}

#[test]
fn a_legacy_addition_after_a_known_write_is_still_a_candidate() {
    let root = scratch();
    fs::create_dir(root.path().join("bindings")).unwrap();
    let first = root
        .path()
        .join("bindings")
        .join(format!("{:064x}.json", 1));
    let second = root
        .path()
        .join("bindings")
        .join(format!("{:064x}.json", 2));
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    fs::write(&first, b"known rewrite").unwrap();
    let initial = collect(&mut feed, 8, 1);
    assert!(initial.contains(&format!(
        "bindings/{}",
        first.file_name().unwrap().to_str().unwrap()
    )));
    fs::write(&second, b"unpublished legacy addition").unwrap();
    let added = collect(&mut feed, 8, 1);
    assert!(added.contains(&format!(
        "bindings/{}",
        second.file_name().unwrap().to_str().unwrap()
    )));
}

#[test]
fn native_stream_and_callback_queue_release_survive_repeated_recreation() {
    let root = scratch();
    for _ in 0..256 {
        let feed = Changes::new(root.path()).unwrap().unwrap();
        feed.inject(0);
        drop(feed);
    }
}
