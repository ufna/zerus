//! An indexed replacement can spend seconds admitting and paging saved rows.
//! Keep the last complete roster authoritative while sampling its live runs.
//! Only the controller can expose a sample. Seal it before accepting a walk.
use super::*;

#[cfg(test)]
mod tests;

#[derive(Default)]
enum Window {
    #[default]
    Closed,
    Open,
    Sampled(Option<i64>),
    Confirming,
    Retry,
}

#[derive(Default)]
pub(super) struct Progress {
    window: Window,
    // A read can outlive its walk. Keep the slot occupied until it returns.
    reading: Option<Instant>,
    exposed: BTreeSet<String>,
    launches: BTreeSet<String>,
    launch_version: Option<i64>,
    peek_version: Option<i64>,
    next_peek: Option<Instant>,
}

impl Progress {
    pub(super) fn begin(&mut self) {
        // An ambiguous confirmation cannot starve roster replacement.
        self.window = match self.window {
            Window::Retry => Window::Closed,
            _ => Window::Open,
        };
        self.exposed.clear();
        // Unlike a status sample, a confirmed addition can predate this
        // walk. Keep it across pending admissions until a complete result
        // consumes the guard. The launch roster bounds this set.
        self.launch_version = None;
        self.peek_version = None;
        self.next_peek = None;
    }

    pub(super) fn track_launch(&mut self, key: &str) {
        self.launches.insert(key.to_owned());
        self.exposed.insert(key.to_owned());
    }
}

pub(super) struct Sample {
    started: Instant,
    result: std::result::Result<Option<(Vec<Value>, Duration)>, String>,
    requests: source::deferred::Requests,
}

fn sample(names: BTreeSet<String>, shape: u64) -> Sample {
    let started = Instant::now();
    let (result, requests) = source::deferred::capture(|| {
        std::panic::catch_unwind(|| {
            Ok(
                source::display_rows(&names)?.and_then(|(rows, observed, wait)| {
                    (observed == shape && rows.len() == names.len()).then_some((rows, wait))
                }),
            )
        })
        .unwrap_or(Ok(None))
    });
    Sample {
        started,
        result,
        requests,
    }
}

// Neither the journal name nor a slot number proves the current identity.
fn same_run(key: &str, old: &Value, row: &Value) -> bool {
    key.starts_with("run:")
        && catalog::key(row) == key
        && catalog::refreshable(row)
        && row["name"] == old["name"]
        && row["run_id"] == old["run_id"]
        && row["session_id"] == old["session_id"]
        && row["conversation_id"] == old["conversation_id"]
}

// Unlike a sample during a walk, this is the original refresh job.
// Validate only the requested live runs and let the controller merge
// them normally, including parent decoration and pending metadata.
pub(super) fn checked_sample(
    wanted: &BTreeSet<String>,
    live: &[usize],
    roster: &[(String, Value)],
    structure: Option<u64>,
    read: impl FnOnce() -> Option<(Vec<Value>, u64, Duration)>,
) -> Option<(Vec<Value>, Duration)> {
    let shape = structure?;
    if wanted.is_empty() || wanted.len() > live.len() || live.len() > catalog::INDEXED_LIVE_LIMIT {
        return None;
    }
    let mut expected = BTreeMap::new();
    for &index in live {
        let (key, old) = roster.get(index)?;
        let name = old["name"].as_str()?;
        if wanted.contains(name) && expected.insert(name, (key, old)).is_some() {
            return None;
        }
    }
    if expected.len() != wanted.len() {
        return None;
    }
    let (rows, observed, wait) = read()?;
    if observed != shape || rows.len() != expected.len() {
        return None;
    }
    for row in &rows {
        let (key, old) = expected.remove(row["name"].as_str()?)?;
        if !same_run(key, old, row) {
            return None;
        }
    }
    Some((rows, wait))
}

impl Watch<'_> {
    pub(super) fn checked_sample_allowed(&self, probe: Option<&Probe>) -> bool {
        self.indexed
            && self.snapshot_sent
            && self.snapshot_page.is_none()
            && !self.catalog_resync
            && self.out.writer.backlog() <= DEFER_BYTES
            && matches!((probe, &self.live_subset),
                (Some(Probe::Checked(rows, checks)), Some(catalog::LiveSubset::Checked(live, current)))
                    if rows == live && Arc::ptr_eq(checks, current))
    }

    pub(super) fn small_targets(&self) -> Option<&[usize]> {
        let live = self.live_subset.as_ref()?.indices();
        (1..=LIVE_SAMPLE_LIMIT).contains(&live.len()).then_some(live)
    }

    // Both paths retain the previous cut. A larger read requires full
    // coverage of the saved rows and never grants a publication retry.
    pub(super) fn live_read_targets(&self) -> Option<&[usize]> {
        self.small_targets().or_else(|| self.covered_live_subset())
    }

    fn walk_rows_ready(&self) -> bool {
        self.catalog_job == Some(CatalogJob::List)
            && matches!(self.walk_live.window, Window::Open | Window::Sampled(_))
            && self.indexed
            && self.listed
            && self.snapshot_sent
            && self.snapshot_page.is_none()
            && !self.pending
            && !self.catalog_resync
            && self.out.writer.backlog() <= DEFER_BYTES
    }

    // A replacement may already be paging when a receipt is created.
    // Only borrow the free live slot between pulses of a visible walk.
    pub(super) fn walk_launch_due(&self, now: Instant, pulse: Instant) -> Option<Instant> {
        if !self.walk_rows_ready()
            || self.walk_live.reading.is_some()
            || self.journal.is_none()
            || !self.launches.room_for_launch()
        {
            return None;
        }
        let due = self
            .walk_live
            .next_peek
            .unwrap_or(self.listed_at? + launches::CHECK)
            .max(now);
        (due + launches::CHECK_BUDGET <= pulse).then_some(due)
    }

    fn peek_walk_launches(&mut self, now: Instant) -> Option<Vec<uuid::Uuid>> {
        // Back off on contention or a candidate batch. Neither a failed
        // proof nor a busy read consumes the next ordinary sample or retry.
        self.walk_live.next_peek = Some(now + PULSE);
        let db = self.journal.as_ref()?;
        let version = Some(source::data_version(db).ok()?);
        if version != self.data_version
            && version != self.walk_live.launch_version
            && version != self.walk_live.peek_version
        {
            let names = source::launch_hints(db, self.journal_max).ok()?;
            self.walk_live.peek_version = version;
            let ids = self.launches.candidates(&Journal::Names(names));
            if !ids.is_empty() {
                return Some(ids);
            }
        }
        self.walk_live.next_peek = Some(now + launches::CHECK);
        None
    }

    pub(super) fn check_walk_launch(&mut self, now: Instant) {
        let Some(walk) = self.listed_at else { return };
        if let Some(ids) = self.peek_walk_launches(now) {
            if self.spawn_launches(ids, Some(walk)) {
                self.walk_live.reading = Some(walk);
            }
        }
    }

    pub(super) fn sample_walk_rows(&mut self, now: Instant) {
        if !self.walk_rows_ready()
            || self.walk_live.reading.is_some()
            || self
                .refreshed_at
                .is_some_and(|at| now < at + PULSE.max(self.refresh_cost * 4))
        {
            return;
        }
        let Some(walk) = self.listed_at else { return };
        self.walk_live.next_peek = Some(now + launches::CHECK);
        // One sample covers activity already consumed before dispatch. Later
        // samples need a new hint. Never move the ordinary journal cursor.
        let version = self
            .journal
            .as_ref()
            .and_then(|db| source::data_version(db).ok());
        // A launch may have started after the worker sampled terminals.
        // Look only at a bounded tail beyond the ordinary journal cursor.
        // Leave that cursor and the existing live sample request untouched.
        let mut hints = Journal::Unchanged;
        if version.is_some()
            && version != self.data_version
            && version != self.walk_live.launch_version
        {
            if let Some(names) = self
                .journal
                .as_ref()
                .and_then(|db| source::launch_hints(db, self.journal_max).ok())
            {
                self.walk_live.launch_version = version;
                hints = Journal::Names(names);
            }
        }
        let ids = self.launches.next(&hints);
        if !ids.is_empty() && self.spawn_launches(ids, Some(walk)) {
            self.walk_live.reading = Some(walk);
            return;
        }
        let (Some(live), Some(shape)) = (self.live_read_targets(), self.structure) else {
            return;
        };
        if matches!(self.walk_live.window, Window::Sampled(old) if version.is_none() || old == version)
        {
            return;
        }
        let Some(names) = self.live_names(live) else {
            return;
        };
        if live.iter().any(|&i| !self.rows[i].0.starts_with("run:")) {
            return;
        }
        let sender = self.git_results.clone();
        if std::thread::Builder::new()
            .name("hgs-watch-live".into())
            .spawn(move || {
                let _ = sender.send(Input::WalkRows(sample(names, shape)));
            })
            .is_ok()
        {
            self.walk_live.reading = Some(walk);
            self.walk_live.window = Window::Sampled(version);
            if let Some(counters) = &mut self.listing_counters {
                counters.walk_reads += 1;
            }
        }
    }

    pub(super) fn take_walk_launch(&mut self, walk: Instant) -> bool {
        self.walk_live.reading.take() == Some(walk)
            && self.listed_at == Some(walk)
            && self.walk_rows_ready()
    }

    pub(super) fn finish_walk_rows(&mut self, sample: Sample) {
        let Some(walk) = self.walk_live.reading.take() else {
            return;
        };
        if self.listed_at != Some(walk)
            || !self.walk_rows_ready()
            || !crate::state::listing_watch_enabled(&self.root)
        {
            return;
        }
        let wait = sample
            .result
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map_or(Duration::ZERO, |r| r.1);
        self.record_refresh_cost(sample.started, sample.started.elapsed(), wait);
        let Ok(Some((rows, _))) = sample.result else {
            return;
        };
        self.publish_walk_rows(rows, &sample.requests);
    }

    fn publish_walk_rows(&mut self, rows: Vec<Value>, requests: &source::deferred::Requests) {
        let Some(live) = self.live_read_targets() else {
            return;
        };
        if rows.len() != live.len() {
            return;
        }
        let mut seen = BTreeSet::new();
        let mut updates = BTreeMap::new();
        for mut row in rows {
            let key = catalog::key(&row);
            let Some(slot) = self.slots.get(&key) else {
                return;
            };
            let i = slot.index;
            if live.binary_search(&i).is_err()
                || !seen.insert(i)
                || !same_run(&key, &self.rows[i].1, &row)
            {
                return;
            }
            let old = &self.rows[i].1;
            // Parent state depends on membership, identity and process
            // liveness. Keep its full-roster decoration only when those
            // inputs and the parent link itself are unchanged.
            if self.parents && row["process_state"] != old["process_state"] {
                return;
            }
            if row["parent"].is_object() && old["parent"].is_object() {
                row["parent"]["state"] = old["parent"]["state"].clone();
            }
            if row["parent"] != old["parent"] {
                return;
            }
            let digest = catalog::row_digest(&row);
            if self.digests[i] != digest {
                updates.insert(i, (row, digest));
            }
        }
        if updates.is_empty() {
            return;
        }
        // No listing worker holds the old roster. Never clone the catalog
        // or advance its source cut to publish these verified live slots.
        let Some(roster) = Arc::get_mut(&mut self.rows) else {
            return;
        };
        let mut change = catalog::Change::default();
        for (i, (row, digest)) in updates {
            let (key, old) = &mut roster[i];
            self.workspaces.plan.replace(i, old, &row, requests);
            *old = row;
            self.digests[i] = digest;
            self.walk_live.exposed.insert(key.clone());
            change.upsert.push(i);
        }
        if let Some(counters) = &mut self.listing_counters {
            counters.walk_updates += 1;
        }
        let removed = self.delta(change);
        self.follow_catalog(&removed);
    }

    fn reject_stale_launches(&mut self, listing: &Listing) -> bool {
        let launches = std::mem::take(&mut self.walk_live.launches);
        let stale = launches.iter().any(|key| {
            let Some(slot) = listing.slots.get(key) else {
                return true;
            };
            let old = &self.rows[self.slots[key].index].1;
            let row = &listing.rows[slot.index].1;
            !same_run(key, old, row) || old["launch_id"] != row["launch_id"]
        });
        if stale {
            self.walk_live.window = Window::Retry;
        }
        stale
    }

    pub(super) fn settle_listing(&mut self, result: anyhow::Result<Listing>, pages: u32) {
        self.walk_live.window = match self.walk_live.window {
            Window::Confirming if result.is_err() => Window::Retry,
            _ => Window::Closed,
        };
        let exposed = std::mem::take(&mut self.walk_live.exposed);
        let Ok(mut listing) = result else {
            return self.finish_listing(result, pages);
        };
        // The index can still be catching up with a confirmed launch.
        // Retry with sampling closed so a real exit can still be published.
        if self.reject_stale_launches(&listing) {
            return self.finish_listing(Err(crate::state::WatchCut::retry_listing()), pages);
        }
        let conflicts = listing.conflicts(&exposed, &self.slots, &self.digests);
        if conflicts.is_empty() {
            return self.finish_listing(Ok(listing), pages);
        }
        // A terminal might have been sampled by the walk before the delta.
        // Derive only conflicting live rows again, strictly after both reads.
        // The second Listed result arrives with the window already sealed.
        debug_assert_eq!(pages, 0);
        self.walk_live.window = Window::Confirming;
        if let Some(counters) = &mut self.listing_counters {
            counters.walk_confirmations += 1;
        }
        let sender = self.git_results.clone();
        if std::thread::Builder::new()
            .name("hgs-watch-confirm".into())
            .spawn(move || {
                let confirmed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    listing.confirm_live(&conflicts)
                }))
                .unwrap_or(false);
                let result = if confirmed {
                    Ok(listing)
                } else {
                    Err(crate::state::WatchCut::retry_listing())
                };
                let _ = sender.send(Input::Listed(Box::new(result), 0));
            })
            .is_err()
        {
            self.walk_live.window = Window::Retry;
            self.finish_listing(Err(crate::state::WatchCut::retry_listing()), 0);
        }
    }
}

impl Listing {
    fn conflicts(
        &self,
        exposed: &BTreeSet<String>,
        old: &BTreeMap<String, catalog::Slot>,
        digests: &[Digest32],
    ) -> BTreeSet<String> {
        exposed
            .iter()
            .filter(|key| {
                let Some(slot) = self.slots.get(*key) else {
                    return false;
                };
                slot.saved_source.is_none()
                    && catalog::refreshable(&self.rows[slot.index].1)
                    && self.digests[slot.index] != digests[old[*key].index]
            })
            .cloned()
            .collect()
    }

    fn confirm_live(&mut self, keys: &BTreeSet<String>) -> bool {
        let Some(shape) = self.structure else {
            return false;
        };
        let names: BTreeSet<_> = keys
            .iter()
            .filter_map(|key| {
                let name = self.rows[self.slots[key].index].1["name"].as_str()?;
                (self.by_name.get(name)?.len() == 1).then(|| name.to_owned())
            })
            .collect();
        if names.len() != keys.len() {
            return false;
        }
        self.merge_live(keys, sample(names, shape))
    }

    fn merge_live(&mut self, keys: &BTreeSet<String>, sample: Sample) -> bool {
        let Ok(Some((rows, _))) = sample.result else {
            return false;
        };
        let mut updated = BTreeSet::new();
        for row in rows {
            let key = catalog::key(&row);
            if !keys.contains(&key) {
                return false;
            }
            let i = self.slots[&key].index;
            if !updated.insert(i) || !same_run(&key, &self.rows[i].1, &row) {
                return false;
            }
            self.workspaces
                .replace(i, &self.rows[i].1, &row, &sample.requests);
            self.parents |= row["parent"].is_object();
            self.digests[i] = catalog::row_digest(&row);
            self.rows[i].1 = row;
        }
        if self.parents {
            catalog::redecorate(&mut self.rows, &mut self.digests, &updated);
        }
        updated.len() == keys.len()
    }
}
