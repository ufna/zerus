use super::*;

fn collect(feed: &mut Changes, limit: usize, expected: usize) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for _ in 0..512 {
        let batch = feed.drain(limit).unwrap();
        assert!(batch.entries <= limit && !batch.restart);
        keys.extend(batch.keys.into_iter().map(|key| key.0));
        if batch.caught_up && keys.len() == expected {
            return keys;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let queued = feed.state.lock().unwrap().events.len();
    panic!("native feed did not deliver {expected} sources through its barrier; got {}; after={} pending={:?} queued={queued} started={:?}", keys.len(), feed.after, feed.pending, feed.barrier_started);
}

#[test]
fn actual_directory_events_are_bounded_candidates_through_the_delivery_barrier() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("bindings")).unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    for n in 0..32 {
        fs::write(
            root.path().join("bindings").join(format!("{:064x}.json", n)),
            b"the hint never reads this body",
        )
        .unwrap();
    }
    let keys = collect(&mut feed, 3, 32);
    assert_eq!(keys.len(), 32);
    assert!(feed.state.lock().unwrap().events.len() <= QUEUE_EVENTS);
    assert!(feed.drain(3).unwrap().caught_up);
}

#[test]
fn a_stale_sentinel_cannot_complete_a_later_barrier() {
    let root = tempfile::tempdir().unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    let marker = feed.sentinels[root.path()].clone();
    feed.after = 100;
    feed.pending.insert(marker.clone());
    feed.barrier_started = Some(Instant::now());
    for (id, complete) in [(100, false), (101, true)] {
        feed.state.lock().unwrap().events.push_back(RawEvent {
            id,
            path: marker.clone(),
            flags: 0x11800,
        });
        assert_eq!(feed.drain(256).unwrap().caught_up, complete);
    }
}

#[test]
fn every_native_loss_or_queue_overflow_requires_a_new_census() {
    for flags in [EVENT_MUST_SCAN, EVENT_USER_DROPPED, EVENT_KERNEL_DROPPED, EVENT_ROOT_CHANGED, EVENT_UNMOUNT] {
        let root = tempfile::tempdir().unwrap();
        let mut feed = Changes::new(root.path()).unwrap().unwrap();
        feed.inject(flags);
        let batch = feed.drain(256).unwrap();
        assert!(batch.restart && !batch.caught_up, "loss flag {flags} claimed coverage");
    }
    let root = tempfile::tempdir().unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    for _ in 0..300 {
        feed.inject(0);
    }
    let batch = feed.drain(256).unwrap();
    assert!(batch.restart && !batch.caught_up);
    assert!(feed.state.lock().unwrap().events.len() <= QUEUE_EVENTS);
}

#[test]
fn the_delivery_barrier_never_creates_absent_namespaces() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("bindings")).unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    let absent: Vec<_> = feed
        .namespaces
        .difference(&feed.existing_namespaces)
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
    let root = tempfile::tempdir().unwrap();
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
    let root = tempfile::tempdir().unwrap();
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    fs::create_dir(root.path().join("sessions")).unwrap();
    for _ in 0..512 {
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
fn a_legacy_addition_after_a_known_write_is_still_a_candidate() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("bindings")).unwrap();
    let first = root.path().join("bindings").join(format!("{:064x}.json", 1));
    let second = root.path().join("bindings").join(format!("{:064x}.json", 2));
    let mut feed = Changes::new(root.path()).unwrap().unwrap();
    fs::write(&first, b"known rewrite").unwrap();
    let initial = collect(&mut feed, 8, 1);
    assert!(initial.contains(&format!("bindings/{}", first.file_name().unwrap().to_str().unwrap())));
    fs::write(&second, b"unpublished legacy addition").unwrap();
    let both = collect(&mut feed, 8, 2);
    assert!(both.contains(&format!("bindings/{}", first.file_name().unwrap().to_str().unwrap())));
    assert!(both.contains(&format!("bindings/{}", second.file_name().unwrap().to_str().unwrap())));
}

#[test]
fn native_stream_and_callback_queue_release_survive_repeated_recreation() {
    let root = tempfile::tempdir().unwrap();
    for _ in 0..256 {
        let feed = Changes::new(root.path()).unwrap().unwrap();
        feed.inject(0);
        drop(feed);
    }
}
