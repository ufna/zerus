//! A new launch has no old slot to refresh. Deliver its verified live row
//! while the normal replacement is queued. Never advance a listing cut here.
use super::*;
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Roster {
    known: HashSet<Uuid>,
    ambiguous: bool,
    added: usize,
    retry: Vec<Uuid>,
}

impl Roster {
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

    fn candidates(&self, journal: &Journal) -> Vec<Uuid> {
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
        assert_eq!(roster.next(&event(first)), [first]);
        assert_eq!(roster.next(&Journal::Unchanged), [first]);
        assert!(roster.next(&Journal::Unchanged).is_empty());
        assert_eq!(roster.next(&event(first)), [first]);
        assert_eq!(roster.next(&event(second)), [second, first]);
        roster.known.insert(second);
        assert!(roster.next(&Journal::Unchanged).is_empty());
        assert_eq!(roster.next(&event(first)), [first]);
        assert!(roster.next(&Journal::Unknown).is_empty());
        assert!(roster.next(&Journal::Unchanged).is_empty());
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
