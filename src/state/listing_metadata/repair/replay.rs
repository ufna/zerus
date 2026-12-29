//! A late FSEvents page can describe files already present at the cut.
//! Only discharge a whole page of freshly verified, unchanged sources.
use super::*;

#[cfg(target_os = "macos")]
impl Prepared {
    pub(super) fn needs_recheck(&self, membership: &Option<MembershipCheck>) -> bool {
        let batch = &self.batch;
        if self.checked_burst
            || self.synced.is_some()
            || self.pass == PointPass::Restage
            || self.inputs.bytes != 0
            || batch.restart
            || batch.keys.is_empty()
            || batch.keys.len() > STEP_ENTRIES
        {
            return false;
        }
        // A small page normally gets a point update. On the final roster
        // drain an outstanding marker would force a generation copy even
        // for one repeated key. Never spend this wait on an ordinary launch.
        batch.keys.len() > point::PROOF_ROWS as usize
            || (self.pass == PointPass::Redrain
                && !batch.caught_up
                && matches!(membership, Some(MembershipCheck::Verified { .. })))
    }
}

#[cfg(target_os = "macos")]
impl Background {
    pub(super) fn check_burst(&mut self, admission: bool) -> anyhow::Result<Stats> {
        let pending = self.prepared.as_mut().expect("prepared native page");
        let batch = &pending.batch;
        let cut = self.covered_cut.as_ref().expect("active publication");
        let changes = self.changes.as_mut().expect("active native feed");
        // One separate read slice outside the writer gate. On any failure
        // the complete original input goes through normal repair next time.
        pending.checked_burst = true;
        let mut stats = Stats {
            continuing: true,
            ..Stats::default()
        };
        let now = Instant::now();
        let idle = IdlePublication::observe(&self.root, now);
        // Up to 256 fresh reads can span more than one 50 ms point
        // preparation window. Stop within one native polling interval.
        let until = now + Duration::from_millis(160);
        let matched = unchanged(&self.root, cut, &batch.keys, &mut stats, until).unwrap_or(false);
        stats.recheck = Some(accounting::Recheck {
            keys: batch.keys.len() as u64,
            roster: self.membership.is_some(),
            redrain: pending.pass == PointPass::Redrain,
            admission,
            matched,
            expired: !matched && Instant::now() >= until,
        });
        if matched {
            stats.entries = batch.entries;
            self.prepared = None;
            // No publication here. Leave the marker and all new callbacks
            // for the next drain, including later events for the same keys.
            changes.wait_for_rechecked_page(idle.as_ref())?;
        }
        Ok(stats)
    }
}

pub(in crate::state::listing_metadata) fn unchanged(
    root: &Path,
    cut: &coverage::Cut,
    keys: &[Key],
    stats: &mut Stats,
    until: Instant,
) -> anyhow::Result<bool> {
    if keys.is_empty() || keys.len() > STEP_ENTRIES {
        return Ok(false);
    }
    let reader = Store::read_watch_index(root, Some(cut.database))?;
    if reader.active_cut()?.as_ref() != Some(cut) || !reader.covers(cut) {
        return Ok(false);
    }
    let (recorded, gap): (String, String) = reader.db.query_row(
        "SELECT g.dirs,g.gap FROM generations g JOIN meta m ON m.generation=g.generation
         WHERE m.id=1 AND m.ready=1 AND g.complete=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let dirs = directories(&reader)?;
    if !same_point_namespace(&recorded, &dirs, &keys[0])? || gap_stamp(&reader)? != gap {
        return Ok(false);
    }
    let mut matched = reader.db.prepare(
        "SELECT EXISTS(SELECT 1 FROM snapshots p JOIN sources s ON s.source=p.source
         WHERE p.generation=?1 AND p.source=?2 AND s.tombstone=0 AND s.issue IS NULL
         AND s.revision BETWEEN 1 AND ?3 AND s.stamp=?4 AND p.stamp=?4
         AND length(CAST(p.seed AS BLOB))<=262144 AND length(CAST(s.seed AS BLOB))<=262144
         AND s.seed=?5 AND p.seed=?5)",
    )?;
    let (folder, _) = Key::parts(&keys[0].0)?;
    let parent = store::binding_parent(root, folder)?;
    let mut bytes = Vec::new();
    for key in keys {
        let (dir, name) = Key::parts(&key.0)?;
        if dir != folder || Instant::now() >= until {
            return Ok(false);
        }
        let Some(mut file) = checked(parent.open_existing_optional(name))? else {
            return Ok(false);
        };
        let (stamp, len) = store::version_and_length(&file)?;
        if len > storage::ID_RECORD_BYTES || len > (STEP_BYTES - stats.bytes) as u64 {
            return Ok(false);
        }
        stats.bytes += len as usize;
        bytes.clear();
        Read::by_ref(&mut file).take(len).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != len || store::version(&file)? != stamp {
            return Ok(false);
        }
        let row = decode::prepare(key, &bytes)?;
        let seed = row.seed?;
        if row.shadow
            || seed.len() > point::PROOF_BYTES as usize - stats.seed_bytes
            || !current_route(&reader, key, &row.name, false, stats)?
        {
            return Ok(false);
        }
        stats.seed_bytes += seed.len();
        if !matched.query_row(
            params![cut.generation, key.0, cut.high_water, stamp, seed],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
        let Some(current) = checked(parent.open_existing_optional(name))? else {
            return Ok(false);
        };
        if store::version(&current)? != stamp {
            return Ok(false);
        }
    }
    checked(parent.verify_listing())?;
    Ok(directories(&reader)? == dirs
        && gap_stamp(&reader)? == gap
        && reader.covers(cut)
        && Instant::now() < until)
}
