//! Direct saved-file edits on a complete, already delivered catalog.
use super::*;
use crate::state::SavedMembership;
use uuid::Uuid;

impl Watch<'_> {
    /// Physical slots need not move when a row is inserted in the middle.
    /// Keep a compact permutation for subsequent snapshots. Only indices
    /// move in source order. The terminal prefix is never displaced.
    fn saved_position(&self, source: &str, live: usize) -> std::result::Result<usize, usize> {
        self.snapshot_order[live..]
            .binary_search_by(|index| {
                let slot = &self.slots[&self.rows[*index].0];
                slot.saved_source
                    .as_deref()
                    .expect("verified saved suffix")
                    .cmp(source)
            })
            .map(|i| live + i)
            .map_err(|i| live + i)
    }

    fn remove_saved(&mut self, position: usize, live: usize) {
        let index = self.snapshot_order[position];
        let last = self.rows.len() - 1;
        if index != last {
            // Locate the moved slot while both the physical roster and
            // the ordering still refer to the old version.
            let (key, row) = &self.rows[last];
            let slot = &self.slots[key];
            let tail = self
                .saved_position(slot.saved_source.as_deref().unwrap(), live)
                .unwrap();
            self.snapshot_order[tail] = index;
            self.slots.get_mut(key).unwrap().index = index;
            self.by_name.get_mut(row["name"].as_str().unwrap()).unwrap()[0] = index;
        }
        self.snapshot_order.remove(position);
        let rows = Arc::get_mut(&mut self.rows).expect("idle catalog");
        let (key, row) = rows.swap_remove(index);
        self.slots.remove(&key);
        self.by_name.remove(row["name"].as_str().unwrap());
        self.digests.swap_remove(index);
        self.packed.swap_remove(index);
        self.workspaces
            .plan
            .swap_remove(index, &row, last, rows.get(index).map(|(_, row)| row));
    }

    pub(super) fn apply_membership(
        &mut self,
        scan: &stamps::Scan,
        edit: SavedMembership,
    ) -> anyhow::Result<Option<&'static str>> {
        let fallback = Some("point_interval");
        let Some(catalog::LiveSubset::Complete(live)) = &self.live_subset else {
            return Ok(fallback);
        };
        let live = live.len();
        if self.parents
            || !self.snapshot_sent
            || !self.catalog_idle()
            || self.pending
            || self.catalog_resync
            || self.out.writer.backlog() > DEFER_BYTES
            || self.meta["session_issues"].is_array()
            || self.meta["session_issues_truncated"] == true
            || self.sent.len() != self.rows.len()
        {
            return Ok(fallback);
        }
        if self.snapshot_order.len() != self.rows.len() || Arc::get_mut(&mut self.rows).is_none() {
            return Ok(fallback);
        }
        let key = catalog::key(&edit.record);
        let Some(name) = edit.record["name"].as_str() else {
            return Ok(fallback);
        };
        let Some(id) = edit.record["session_id"]
            .as_str()
            .and_then(|s| s.parse::<Uuid>().ok())
        else {
            return Ok(fallback);
        };
        let adding = edit.inserting();
        if !key.starts_with("run:") || !self.launches.can_edit_saved(id, adding) {
            return Ok(fallback);
        }
        let position = self.saved_position(&edit.source, live);
        let mut insertion = None;
        let position = if adding {
            let Err(position) = position else {
                return Ok(fallback);
            };
            if self.slots.contains_key(&key)
                || self.by_name.contains_key(name)
                || self.sent.contains_key(&key)
            {
                return Ok(fallback);
            }
            let (row, requests) = source::deferred::capture(|| edit.project());
            let mut row = row?;
            if !matches_record(&row, &edit.record) || catalog::key(&row) != key {
                return Ok(fallback);
            }
            let Some(body) = Packed::new(&mut row) else {
                return Ok(fallback);
            };
            insertion = Some((row, body, requests));
            position
        } else {
            let Ok(position) = position else {
                return Ok(fallback);
            };
            let index = self.snapshot_order[position];
            let (old_key, old) = &self.rows[index];
            if old_key != &key
                || !matches_record(old, &edit.record)
                || self
                    .sent
                    .get(old_key)
                    .is_none_or(|sent| sent.digest != self.digests[index])
            {
                return Ok(fallback);
            }
            position
        };
        #[cfg(test)]
        crate::state::pause_watch_paging("membership-final", Some(edit.cut.revision()))?;
        if !self.point_inputs_match(scan, Some(name)) {
            return Ok(Some("point_inputs"));
        }
        edit.verify(&self.root)?;
        let mut change = catalog::Change::default();
        if let Some((row, body, requests)) = insertion {
            let index = self.rows.len();
            self.workspaces
                .plan
                .replace(index, &Value::Null, &row, &requests);
            self.by_name.insert(name.to_owned(), vec![index]);
            self.slots.insert(
                key.clone(),
                catalog::Slot {
                    index,
                    saved_source: Some(edit.source),
                },
            );
            self.snapshot_order.insert(position, index);
            self.digests.push(body.digest);
            self.packed.push(Some(body));
            Arc::get_mut(&mut self.rows)
                .expect("idle catalog")
                .push((key, row));
            change.upsert.push(index);
        } else {
            self.remove_saved(position, live);
            change.remove.push(key);
        }
        self.launches.edit_saved(id, adding);
        self.source_revision = edit.cut.revision();
        self.applied_cut = Some(edit.cut);
        #[cfg(target_os = "linux")]
        {
            self.progress_revision = self.source_revision;
        }
        if let Some(counters) = &mut self.listing_counters {
            counters.membership_edits = counters.membership_edits.saturating_add(1);
        }
        let removed = self.delta(change);
        self.send_meta(false);
        self.follow_catalog(&removed);
        Ok(None)
    }
}

fn matches_record(row: &Value, record: &Value) -> bool {
    row["cwd_source"] == "saved"
        && !row["parent"].is_object()
        && matches!(row["state"].as_str(), Some("paused" | "stopped"))
        && [
            "name",
            "session_id",
            "run_id",
            "conversation_id",
            "launch_id",
        ]
        .iter()
        .all(|field| row[*field] == record[*field])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::tests::{Sink, test_config};

    #[test]
    fn snapshot_after_swaps_preserves_live_prefix_saved_order_and_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let config = test_config(dir.path());
        let sink = Sink::default();
        let writer = Writer::spawn(
            sink.clone(),
            protocol::QUEUE_BYTES,
            Duration::from_secs(3600),
            || {},
        );
        let mut watch = Watch::with_root(&config, writer, mpsc::channel().0, dir.path().to_owned());
        // b was appended in physical storage after the initial snapshot.
        let mut rows = Vec::new();
        for (index, name) in ["live", "a", "c", "d", "e", "b"].iter().enumerate() {
            let mut row = json!({"name":name, "run_id":name, "prompt":name});
            if index != 0 {
                row["cwd_source"] = json!("saved");
                row["state"] = json!("stopped");
                row[crate::state::WATCH_SAVED_SOURCE] = json!(name);
            }
            watch.by_name.insert(name.to_string(), vec![index]);
            rows.push((catalog::key(&row), row));
        }
        watch.slots = catalog::slots(&mut rows);
        for (index, (_, row)) in rows.iter_mut().enumerate() {
            watch.digests.push(catalog::row_digest(row));
            watch.packed.push(if index == 0 {
                None
            } else {
                Some(Packed::new(row).unwrap())
            });
        }
        watch.rows = Arc::new(rows);
        watch.snapshot_order = vec![0, 1, 5, 2, 3, 4];
        for source in ["c", "a"] {
            let position = watch.saved_position(source, 1).unwrap();
            watch.remove_saved(position, 1);
            assert!(!watch.by_name.contains_key(source));
            assert!(watch.saved_position(source, 1).is_err());
        }
        for (index, (key, row)) in watch.rows.iter().enumerate() {
            assert_eq!(watch.slots[key].index, index);
            assert_eq!(watch.by_name[row["name"].as_str().unwrap()], [index]);
        }
        assert!(watch.snapshot());
        assert!(sink.shows("run:e"));
        let bytes = sink.0.lock().unwrap();
        let frame: Value =
            serde_json::from_slice(bytes.split(|b| *b == b'\n').next().unwrap()).unwrap();
        let items = frame["items"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        for (item, name) in items.iter().zip(["live", "b", "d", "e"]) {
            assert_eq!(item["key"], format!("run:{name}"));
            assert_eq!(item["row"]["prompt"], name);
        }
    }

    #[test]
    fn ambiguous_launch_identity_never_authorizes_a_saved_edit() {
        let id = Uuid::new_v4();
        let rows = vec![
            ("a".into(), json!({"session_id": id})),
            ("b".into(), json!({"launch_id": id})),
        ];
        let roster = launches::Roster::from_rows(true, &rows);
        assert!(!roster.can_edit_saved(id, false));
        assert!(!roster.can_edit_saved(Uuid::new_v4(), true));
    }
}
