//! A new launch has no old slot to refresh. Deliver its verified live row
//! while the normal replacement is queued. Never advance a listing cut here.
use super::*;
use std::collections::HashSet;
use uuid::Uuid;

// The first event can arrive several pulses after the receipt. Sample
// only while a replacement is queued, with an absolute per-receipt bound.
pub(super) const CHECK: Duration = Duration::from_millis(40);
const RECEIPT_WINDOW: Duration = PULSE.saturating_mul(3);
// Leave space for both 10 ms journal busy timeouts before a scheduled job.
pub(super) const CHECK_BUDGET: Duration = Duration::from_millis(20);

#[derive(Default)]
pub(super) struct Roster {
    known: HashSet<Uuid>,
    ambiguous: bool,
    added: usize,
    retry: Vec<Uuid>,
    check: Option<(Instant, Instant)>,
}

impl Roster {
    pub(super) fn expect_hint(&mut self, now: Instant) {
        self.check = Some((now + CHECK, now + RECEIPT_WINDOW));
    }

    pub(super) fn expire_checks(&mut self, now: Instant) {
        if self.check.is_some_and(|(_, until)| now >= until) {
            self.check = None;
        }
    }

    fn check_due(
        &self,
        now: Instant,
        listing: Option<Instant>,
        refresh: Option<Instant>,
    ) -> Option<Instant> {
        let (next, until) = self.check?;
        let at = next.max(now);
        let listing = listing?;
        let deadline = listing.min(refresh.unwrap_or(listing)).min(until);
        (at + CHECK_BUDGET <= deadline).then_some(at)
    }

    pub(super) fn from_rows(indexed: bool, rows: &[(String, Value)]) -> Self {
        let mut roster = Self::default();
        if indexed {
            roster.known.reserve(rows.len());
            for (_, row) in rows {
                for field in ["session_id", "launch_id"] {
                    if let Some(id) = row[field].as_str().and_then(|s| s.parse().ok()) {
                        roster.ambiguous |= !roster.known.insert(id);
                    }
                }
            }
        }
        roster
    }

    pub(super) fn can_edit_saved(&self, id: Uuid, adding: bool) -> bool {
        !self.ambiguous && self.added == 0 && self.known.contains(&id) != adding
    }

    pub(super) fn edit_saved(&mut self, id: Uuid, adding: bool) {
        if adding {
            self.known.insert(id);
        } else {
            self.known.remove(&id);
        }
    }

    // The journal can be visible before the live binding or the receipt.
    // Give each hint one more pulse without moving any journal cursor.
    pub(super) fn next(&mut self, journal: &Journal) -> Vec<Uuid> {
        let mut ids = self.candidates(journal);
        let retry = std::mem::replace(&mut self.retry, ids.clone());
        if !matches!(journal, Journal::Unknown) {
            for id in retry {
                if self.added + ids.len() >= LIVE_SAMPLE_LIMIT {
                    break;
                }
                if !self.known.contains(&id) && !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    }

    pub(super) fn prioritizing_launch(&self) -> bool {
        self.check.is_some() || !self.retry.is_empty() || self.added > 0
    }

    pub(super) fn room_for_launch(&self) -> bool {
        self.added < LIVE_SAMPLE_LIMIT
    }

    pub(super) fn candidates(&self, journal: &Journal) -> Vec<Uuid> {
        let Journal::Names(names) = journal else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for name in names {
            let Some(text) = name.strip_prefix("session:") else {
                continue;
            };
            let Ok(id) = Uuid::parse_str(text) else {
                continue;
            };
            if id.is_nil() || self.known.contains(&id) || id.to_string() != text {
                continue;
            }
            if self.added + ids.len() >= LIVE_SAMPLE_LIMIT {
                return Vec::new();
            }
            ids.push(id);
        }
        ids
    }
}

pub(super) struct Sample {
    walk: Option<Instant>,
    result: Option<(Vec<Value>, u64)>,
    requests: source::deferred::Requests,
}

impl Watch<'_> {
    pub(super) fn launch_check_due(&self, now: Instant) -> Option<Instant> {
        self.launches.check?;
        if self.journal.is_none() || !self.can_show_launches() {
            return None;
        }
        self.launches
            .check_due(now, self.listing_due, self.refresh_deadline())
    }

    // The normal pulse still owns all cursors, invalidations and retries.
    fn peek_launches(&self) -> Option<Vec<Uuid>> {
        let db = self.journal.as_ref()?;
        if Some(source::data_version(db).ok()?) == self.data_version {
            return Some(Vec::new());
        }
        let names = source::launch_hints(db, self.journal_max).ok()?;
        Some(self.launches.candidates(&Journal::Names(names)))
    }

    pub(super) fn check_launch_hint(&mut self, now: Instant) {
        let Some((_, until)) = self.launches.check.take() else { return };
        let Some(ids) = self.peek_launches() else {
            return;
        };
        if ids.is_empty() {
            self.launches.check = Some((now + CHECK, until));
        } else {
            self.start_launches(ids);
        }
    }

    fn can_show_launches(&self) -> bool {
        self.indexed
            && self.listed
            && self.snapshot_sent
            && self.catalog_idle()
            && !self.pending
            && !self.catalog_resync
            && self.applied_cut.is_some()
            && self.out.writer.backlog() <= DEFER_BYTES
    }

    pub(super) fn start_launches(&mut self, ids: Vec<Uuid>) {
        // A probe may have queued only a metadata update on this pulse.
        self.emit_catalog();
        if self.can_show_launches() && self.spawn_launches(ids, None) {
            self.launches.check = None;
            self.catalog_job = Some(CatalogJob::Launch);
        }
    }

    pub(super) fn spawn_launches(&self, ids: Vec<Uuid>, walk: Option<Instant>) -> bool {
        let sender = self.git_results.clone();
        std::thread::Builder::new()
            .name("hgs-watch-launch".into())
            .spawn(move || {
                let (result, requests) = source::deferred::capture(|| {
                    std::panic::catch_unwind(|| source::launched_rows(&ids))
                        .ok()
                        .flatten()
                });
                let _ = sender.send(Input::Launched(Sample {
                    walk,
                    result,
                    requests,
                }));
            })
            .is_ok()
    }

    pub(super) fn finish_launches(&mut self, sample: Sample) {
        if let Some(walk) = sample.walk {
            if !self.take_walk_launch(walk) {
                return;
            }
        } else {
            self.catalog_job = None;
            if !self.can_show_launches() {
                return;
            }
        }
        let Some((rows, shape)) = sample.result else {
            return;
        };
        if rows.is_empty() || !crate::state::listing_watch_enabled(&self.root) {
            return;
        }
        self.append_launches(rows, shape, &sample.requests);
    }

    pub(super) fn append_launches(
        &mut self,
        rows: Vec<Value>,
        shape: u64,
        requests: &source::deferred::Requests,
    ) {
        let mut change = catalog::Change::default();
        for row in rows {
            let (Some(name), Some(id), Some(launch)) = (
                row["name"].as_str(),
                row["session_id"]
                    .as_str()
                    .and_then(|s| s.parse::<Uuid>().ok()),
                row["launch_id"]
                    .as_str()
                    .and_then(|s| s.parse::<Uuid>().ok()),
            ) else {
                continue;
            };
            let key = catalog::key(&row);
            if self.launches.added >= LIVE_SAMPLE_LIMIT
                || !catalog::refreshable(&row)
                || row["parent"].is_object()
                || self.by_name.contains_key(name)
                || self.slots.contains_key(&key)
                || self.sent.contains_key(&key)
                || self.launches.known.contains(&id)
                || self.launches.known.contains(&launch)
                || !key.starts_with("run:")
            {
                continue;
            }
            let index = self.rows.len();
            self.launches.known.extend([id, launch]);
            self.launches.added += 1;
            self.by_name.insert(name.to_owned(), vec![index]);
            self.slots.insert(
                key.clone(),
                catalog::Slot {
                    index,
                    saved_source: None,
                },
            );
            self.workspaces
                .plan
                .replace(index, &Value::Null, &row, requests);
            self.digests.push(catalog::row_digest(&row));
            self.packed.push(None);
            Arc::get_mut(&mut self.rows)
                .expect("single catalog worker")
                .push((key, row));
            change.upsert.push(index);
        }
        if change.is_empty() {
            return;
        }
        // Never promote this observation into complete coverage. A small
        // live group can still show activity using its normal identity
        // checks while the mandatory full replacement is pending.
        self.structure = Some(shape);
        self.live_subset = self.live_subset.take().and_then(|subset| {
            let mut live = subset.indices().to_vec();
            live.extend_from_slice(&change.upsert);
            (live.len() <= LIVE_SAMPLE_LIMIT).then_some(catalog::LiveSubset::Mixed(live))
        });
        // Even a walk started next can still see the previous roster.
        // Guard the first complete result for every early addition.
        for &index in &change.upsert {
            self.walk_live.track_launch(&self.rows[index].0);
        }
        if self.catalog_job != Some(CatalogJob::List) {
            self.schedule(Instant::now() + DEBOUNCE, "verified_launch");
        }
        let removed = self.delta(change);
        self.follow_catalog(&removed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::tests::{test_config, Sink};

    fn live(tag: &str) -> Value {
        json!({
            "name":format!("codex/example/{tag}"), "session_id":Uuid::new_v4().to_string(),
            "run_id":Uuid::new_v4().to_string(), "launch_id":Uuid::new_v4().to_string(),
            "tracked":true, "cwd_source":"tmux", "activity":"idle"
        })
    }

    #[test]
    fn only_bounded_unknown_session_hints_can_request_a_launch_read() {
        let row = live("known");
        let roster = Roster::from_rows(true, &[(catalog::key(&row), row.clone())]);
        let id = Uuid::new_v4();
        let hints = Journal::Names(BTreeSet::from([
            "codex/example/unseen".into(),
            "session:invalid".into(),
            format!("session:{}", row["session_id"].as_str().unwrap()),
            format!("session:{}", id.simple()),
            format!("session:{id}"),
        ]));
        assert_eq!(roster.candidates(&hints), [id]);
        let burst = Journal::Names(
            (0..=LIVE_SAMPLE_LIMIT)
                .map(|_| format!("session:{}", Uuid::new_v4()))
                .collect(),
        );
        for journal in [Journal::Unknown, Journal::Unchanged, burst] {
            assert!(roster.candidates(&journal).is_empty());
        }
    }

    #[test]
    fn a_hint_has_only_one_retry_without_a_second_write() {
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let event = |id| Journal::Names(BTreeSet::from([format!("session:{id}")]));
        let mut roster = Roster::default();
        assert!(!roster.prioritizing_launch());
        assert_eq!(roster.next(&event(first)), [first]);
        assert!(roster.prioritizing_launch());
        assert_eq!(roster.next(&Journal::Unchanged), [first]);
        assert!(roster.next(&Journal::Unchanged).is_empty());
        assert!(!roster.prioritizing_launch());
        assert_eq!(roster.next(&event(first)), [first]);
        assert_eq!(roster.next(&event(second)), [second, first]);
        roster.known.insert(second);
        assert!(roster.next(&Journal::Unchanged).is_empty());
        assert_eq!(roster.next(&event(first)), [first]);
        assert!(roster.next(&Journal::Unknown).is_empty());
        assert!(roster.next(&Journal::Unchanged).is_empty());
    }

    #[test]
    fn receipt_checks_only_fill_the_gap_before_scheduled_work() {
        let start = Instant::now();
        let listing = Some(start + DEBOUNCE);
        let mut roster = Roster::default();
        assert_eq!(roster.check_due(start, listing, None), None);
        roster.expect_hint(start);
        assert_eq!(roster.check_due(start, None, None), None);
        assert_eq!(roster.check_due(start, listing, Some(start + CHECK)), None);
        assert_eq!(
            roster.check_due(start + DEBOUNCE - Duration::from_millis(1), listing, None),
            None
        );
        let mut now = start;
        for _ in 0..3 {
            let at = roster.check_due(now, listing, None).unwrap();
            assert_eq!(at, now + CHECK);
            assert_eq!(roster.check_due(at, listing, None), Some(at));
            now = at;
            roster.expect_hint(now);
        }
        assert_eq!(roster.check_due(now, listing, None), None);
        roster.expire_checks(now + RECEIPT_WINDOW);
        assert_eq!(roster.check_due(now, Some(start + PULSE), None), None);
    }

    #[test]
    fn receipt_checks_leave_the_normal_cursor_and_retry_intact_even_on_contention() {
        let dir = tempfile::tempdir().unwrap();
        let config = test_config(dir.path());
        let writer = Writer::spawn(
            Sink::default(),
            protocol::QUEUE_BYTES,
            Duration::from_secs(3600),
            || {},
        );
        let (sender, _) = mpsc::channel();
        let mut watch = Watch::with_root(&config, writer, sender, dir.path().to_owned());
        let path = dir.path().join("events.sqlite3");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=DELETE;
            CREATE TABLE events(seq INTEGER PRIMARY KEY, name TEXT);
            INSERT INTO events VALUES(5,'first');",
        )
        .unwrap();
        let reader = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let version = source::data_version(&reader).unwrap();
        watch.data_version = Some(version);
        watch.journal_max = 5;
        watch.journal = Some(reader);
        let prior = Uuid::new_v4();
        watch.launches.retry = vec![prior];
        let start = Instant::now();
        let now = start + PULSE;
        watch.launches.expect_hint(start);
        // A refresh occupying a pulse must not erase the only receipt
        // observation. Leave the journal for a check in the next gap.
        watch.catalog_job = Some(CatalogJob::Refresh);
        watch.pulse(now);
        watch.catalog_job = None;
        let listing = Some(start + RECEIPT_WINDOW + PULSE);
        assert_eq!(watch.launches.check_due(now, listing, None), Some(now));
        watch.check_launch_hint(now);
        assert_eq!(watch.launches.check, Some((now + CHECK, start + RECEIPT_WINDOW)));
        assert_eq!(watch.launches.check_due(start + RECEIPT_WINDOW, listing, None), None);
        db.execute_batch("BEGIN EXCLUSIVE; INSERT INTO events VALUES(6,'other');")
            .unwrap();
        watch.check_launch_hint(now + CHECK);
        assert_eq!(watch.launches.check, None);
        assert!(!watch.journal_busy);
        let id = Uuid::new_v4();
        let name = format!("session:{id}");
        db.execute("INSERT INTO events VALUES(7,?1)", [&name])
            .unwrap();
        db.execute_batch("COMMIT").unwrap();
        assert_eq!(watch.peek_launches(), Some(vec![id]));
        assert_eq!((watch.data_version, watch.journal_max), (Some(version), 5));
        let journal = watch.poll_journal();
        assert!(matches!(&journal, Journal::Names(names)
            if *names == BTreeSet::from(["other".into(), name])));
        assert_eq!(watch.launches.next(&journal), [id, prior]);
        assert_eq!(watch.journal_max, 7);
        assert_eq!(watch.peek_launches(), Some(vec![]));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pending_saved_progress_yields_both_launch_attempts_then_resumes() {
        let dir = tempfile::tempdir().unwrap();
        let config = test_config(dir.path());
        let writer = Writer::spawn(
            Sink::default(),
            protocol::QUEUE_BYTES,
            Duration::from_secs(3600),
            || {},
        );
        let (sender, received) = mpsc::channel();
        let mut watch = Watch::with_root(&config, writer, sender, dir.path().to_owned());
        let now = Instant::now();
        let due = now + FULL;
        watch.indexed = true;
        watch.listed = true;
        watch.snapshot_sent = true;
        watch.listed_at = Some(now);
        watch.probed_at = Some(now);
        watch.scan = stamps::global(&watch.root, &config.dir);
        watch.listing_due = Some(due);
        watch.refresh_due = None;
        watch.point_pending_since = Some(now);
        watch.applied_cut = Some(crate::state::WatchCut::unpublished_for_test());
        let name = format!("session:{}", Uuid::new_v4());
        let journal = Journal::Names(BTreeSet::from([name]));
        for (i, hints) in [&journal, &Journal::Unchanged].into_iter().enumerate() {
            let candidates = watch.launches.next(hints);
            assert_eq!(candidates.len(), 1);
            watch.check_publication(now + PULSE * i as u32, Journal::Unchanged, candidates);
            assert!(watch.catalog_job == Some(CatalogJob::Launch));
            let Input::Launched(sample) = received.recv_timeout(FULL).unwrap() else { panic!() };
            watch.finish_launches(sample);
            assert!(watch.catalog_idle());
        }
        let candidates = watch.launches.next(&Journal::Unchanged);
        assert!(candidates.is_empty());
        watch.check_publication(now + 2 * PULSE, Journal::Unchanged, candidates);
        assert!(watch.catalog_job == Some(CatalogJob::Progress));
        assert!(matches!(received.recv_timeout(FULL), Ok(Input::Progress(None))));
        assert_eq!(watch.listing_due, Some(due));
        assert_eq!(watch.point_pending_since, Some(now));
    }

    #[test]
    fn new_row_is_sent_once_without_certifying_or_cancelling_a_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let config = test_config(dir.path());
        let writer = Writer::spawn(
            Sink::default(),
            protocol::QUEUE_BYTES,
            Duration::from_secs(3600),
            || {},
        );
        let (sender, _) = mpsc::channel();
        let mut watch = Watch::with_root(&config, writer, sender, dir.path().to_owned());
        watch.indexed = true;
        watch.listed = true;
        watch.snapshot_sent = true;
        watch.revision = 8;
        watch.source_revision = 79;
        watch.point_clean = true;
        let due = Instant::now();
        watch.schedule(due, "global_inputs");
        let first = live("first");
        let key = catalog::key(&first);
        let requests = Default::default();
        watch.append_launches(vec![first.clone()], 42, &requests);
        assert!(watch.sent.contains_key(&key));
        assert_eq!(watch.slots[&key].index, 0);
        assert_eq!(watch.by_name["codex/example/first"], [0]);
        assert_eq!(watch.source_revision, 79);
        assert_eq!(watch.listing_due, Some(due));
        assert!(!watch.point_clean);
        for field in ["name", "launch_id", "run_id", "session_id"] {
            let mut other = live("other");
            other[field] = first[field].clone();
            watch.append_launches(vec![other], 42, &requests);
        }
        let mut child = live("child");
        child["parent"] = json!({"state":"missing"});
        let mut stopped = live("exited");
        stopped["state"] = json!("exited");
        watch.append_launches(vec![child, stopped, first], 42, &requests);
        assert_eq!(watch.revision, 9);
        assert_eq!(watch.rows.len(), 1);
        assert_eq!(watch.packed.len(), 1);
        assert_eq!(watch.digests.len(), 1);
        assert_eq!(watch.launches.added, 1);
        let replacement = catalog::diff(&watch.sent, &watch.rows, &watch.digests);
        assert!(replacement.is_empty());
    }
}
