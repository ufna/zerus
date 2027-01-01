//! Bounded row versions for the certified display companion.
use super::*;
use coverage::Cut;

#[cfg(any(target_os = "linux", target_os = "macos"))]
const HISTORY_ROWS: i64 = 4096;
#[cfg(any(target_os = "linux", target_os = "macos"))]
const HISTORY_BYTES: i64 = 16 << 20;
#[cfg(any(target_os = "linux", target_os = "macos"))]
const RECLAIM_BYTES: i64 = 512 << 10;
pub(super) const PROOF_ROWS: i64 = 32;
pub(super) const PROOF_BYTES: i64 = 512 << 10;

pub(super) fn available(store: &Store) -> anyhow::Result<bool> {
    Ok(store.index == store::Index::Certified
        && store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='point_cuts')",
            [],
            |row| row.get::<_, bool>(0),
        )?)
}

pub(super) fn published(store: &Store, cut: &Cut) -> anyhow::Result<bool> {
    Ok(available(store)? && store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM point_cuts WHERE position=0 AND epoch=?1 AND generation=?2 AND revision=?3)",
        params![cut.epoch, cut.generation, cut.high_water],
        |row| row.get::<_, bool>(0),
    )?)
}

pub(super) fn retired_through(store: &Store) -> anyhow::Result<i64> {
    if !available(store)? {
        return Ok(0);
    }
    Ok(store.db.query_row("SELECT retired_through FROM point_history WHERE id=1", [], |row| row.get(0))?)
}

/// A contiguous interval covers the latest change to every source since
/// the last verified base, independently of predecessor retention.
fn active_proof(store: &Store, cut: &Cut) -> anyhow::Result<Option<(i64, i64)>> {
    if !published(store, cut)? {
        return Ok(None);
    }
    let base: i64 = store.db.query_row(
        "SELECT base_revision FROM point_frontier WHERE id=1 AND epoch=?1 AND generation=?2",
        params![cut.epoch, cut.generation],
        |row| row.get(0),
    ).optional()?.ok_or_else(|| anyhow::anyhow!("The active display replacement proof is missing"))?;
    let span = cut.high_water.checked_sub(base)
        .filter(|span| (0..=PROOF_ROWS).contains(span))
        .ok_or_else(|| anyhow::anyhow!("Invalid active display replacement interval"))?;
    if span == 0 {
        return Ok(Some((0, 0)));
    }
    let (rows, revisions, bytes, invalid): (i64, i64, i64, bool) = store.db.query_row(
        "SELECT count(*),count(DISTINCT revision),
            coalesce(sum(CASE WHEN bytes BETWEEN 1 AND ?4 THEN bytes ELSE ?4+1 END),0),
            coalesce(max(invalid),0)
         FROM (SELECT revision,bytes,
                   tombstone<>0 OR seed IS NULL OR stamp IS NULL
                   OR length(CAST(source AS BLOB)) NOT BETWEEN 1 AND 256 AS invalid
               FROM source_changes
            WHERE revision>?1 AND revision<=?2 ORDER BY revision,source LIMIT ?3)",
        params![base, cut.high_water, PROOF_ROWS + 1, PROOF_BYTES],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    anyhow::ensure!(rows == span && revisions == span && bytes <= PROOF_BYTES && !invalid,
        "The active display replacement proof is incomplete");
    let intact: bool = store.db.query_row(
        "SELECT NOT EXISTS(
            SELECT 1 FROM (SELECT source,max(revision) AS revision FROM source_changes
                WHERE revision>?1 AND revision<=?2 GROUP BY source) AS expected
            WHERE NOT EXISTS(SELECT 1 FROM source_changes c CROSS JOIN snapshots s
                WHERE c.revision=expected.revision AND c.source=expected.source
                  AND s.generation=?3 AND s.source=expected.source
                  AND CASE WHEN length(CAST(c.source AS BLOB)) + length(CAST(c.seed AS BLOB))
                                 + length(CAST(c.stamp AS BLOB)) + 64 = c.bytes
                       AND length(CAST(s.seed AS BLOB)) = length(CAST(c.seed AS BLOB))
                       AND length(CAST(s.stamp AS BLOB)) = length(CAST(c.stamp AS BLOB))
                      THEN s.seed=c.seed AND s.stamp=c.stamp ELSE 0 END))",
        params![base, cut.high_water, cut.generation],
        |row| row.get(0),
    )?;
    anyhow::ensure!(intact, "The active display replacement row is missing");
    Ok(Some((rows, bytes)))
}

pub(super) fn verify_active_rows(store: &Store, cut: &Cut) -> anyhow::Result<()> {
    active_proof(store, cut)?;
    Ok(())
}

/// At the row limit a resident publisher can establish a new base in place.
/// active_proof already checked each latest revision against the snapshot
/// in this transaction. Independently match it to the indexed source and
/// its current file. The caller still has to fence the native feed at commit.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn verify_base(
    store: &Store, base: i64, cut: &Cut, rewritten: &std::collections::BTreeMap<&str, Option<&str>>, until: Instant,
) -> anyhow::Result<bool> {
    let mut statement = store.db.prepare(
        "WITH latest AS (
            SELECT source,max(revision) AS revision FROM source_changes
            WHERE revision>?1 AND revision<=?2 GROUP BY source
         )
         SELECT c.source,c.stamp,c.seed,EXISTS(
            SELECT 1 FROM sources s WHERE s.source=c.source AND s.revision=c.revision
              AND s.tombstone=0 AND s.issue IS NULL AND s.seed=c.seed AND s.stamp=c.stamp)
         FROM latest l JOIN source_changes c ON c.revision=l.revision AND c.source=l.source",
    )?;
    let mut query = statement.query(params![base, cut.high_water])?;
    while let Some(row) = query.next()? {
        if Instant::now() >= until || !row.get::<_, bool>(3)? {
            return Ok(false);
        }
        let key = Key(row.get(0)?);
        let stamp: String = row.get(1)?;
        let seed: String = row.get(2)?;
        let record = &Seed::decode(&key, &seed)?["record"];
        // For a repeated saved or live key the prior commit independently witnessed
        // the exact old source and stamp. Require its observed successor.
        let expected = rewritten.get(key.0.as_str()).copied().unwrap_or(Some(&stamp));
        if store.source_stamp(&key)?.as_deref() != expected
            || !(repair::saved_prompt_eligible(&key, record) || repair::live_activity_eligible(&key, record))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

// A tombstone is not a replacement row. Close the prior interval only
// after proving every latest revision against its current source. Only
// the resident publisher can attest to the old version of a removed row.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn removal_base(
    store: &Store, cut: &Cut, rewritten: &std::collections::BTreeMap<&str, Option<&str>>, until: Instant,
) -> anyhow::Result<bool> {
    let Some((rows, _)) = active_proof(store, cut)? else { return Ok(false) };
    verify_base(store, cut.high_water - rows, cut, rewritten, until)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn reserve_proof(
    store: &Store, cut: &Cut, bytes: i64, count: i64, rewritten: &std::collections::BTreeMap<&str, Option<&str>>, until: Instant,
) -> anyhow::Result<bool> {
    let Some((rows, used)) = active_proof(store, cut)? else { return Ok(false) };
    let fits = |rows, used| rows + count <= PROOF_ROWS && used + bytes <= PROOF_BYTES;
    if fits(rows, used) {
        return Ok(true);
    }

    // The verified interval contains at most 32 entries. Drop only its
    // superseded prefix, keeping the latest *already committed* revision
    // of every source. Never depend on an incoming row to cover a gap.
    // The frontier moves in the same transaction as the replacement.
    anyhow::ensure!(!store.db.is_autocommit(), "Display proof requires a transaction");
    let base = cut.high_water - rows;
    let (first, retained_bytes): (Option<i64>, i64) = store.db.query_row(
        "WITH changes AS MATERIALIZED (
             SELECT revision,source,bytes FROM source_changes WHERE revision>?1 AND revision<=?2
         ), keep AS (SELECT min(latest) AS first FROM (
             SELECT max(revision) AS latest FROM changes GROUP BY source
         ))
         SELECT first,coalesce((SELECT sum(bytes) FROM changes WHERE revision>=first),0) FROM keep",
        params![base, cut.high_water],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some(first) = first else { return Ok(false) };
    let next = if fits(cut.high_water - (first - 1), retained_bytes) {
        first - 1
    } else if used + bytes <= PROOF_BYTES && count <= PROOF_ROWS && verify_base(store, base, cut, rewritten, until)? {
        cut.high_water
    } else {
        return Ok(false);
    };
    let moved = store.db.execute(
        "UPDATE point_frontier SET base_revision=?1 WHERE id=1 AND epoch=?2 AND generation=?3 AND base_revision=?4",
        params![next, cut.epoch, cut.generation, base],
    )?;
    anyhow::ensure!(moved == 1, "Display proof changed during replacement");
    Ok(true)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn initialize(store: &Store) -> anyhow::Result<()> {
    if store.index != store::Index::Certified {
        return Ok(());
    }
    let frontier: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='point_frontier')",
        [],
        |row| row.get(0),
    )?;
    let installed = available(store)?;
    if frontier && installed {
        return Ok(());
    }
    let tx = store.db.unchecked_transaction()?;
    if !installed {
        tx.execute_batch(
        "CREATE TABLE point_cuts(position INTEGER PRIMARY KEY CHECK(position IN(0,1)),
           epoch TEXT NOT NULL,generation INTEGER NOT NULL,revision INTEGER NOT NULL,
           slot INTEGER NOT NULL UNIQUE CHECK(slot BETWEEN 0 AND 2),overlay TEXT,
           UNIQUE(epoch,generation,revision));
         CREATE TABLE point_history(id INTEGER PRIMARY KEY CHECK(id=1),retired_through INTEGER NOT NULL,
           items INTEGER NOT NULL,bytes INTEGER NOT NULL,bound INTEGER NOT NULL CHECK(bound IN(0,1)));
         INSERT INTO point_history VALUES(1,0,0,0,0);
         CREATE TABLE point_versions(until_revision INTEGER PRIMARY KEY,generation INTEGER NOT NULL,
           source TEXT NOT NULL,from_revision INTEGER NOT NULL,
           seed TEXT NOT NULL,stamp TEXT NOT NULL,bytes INTEGER NOT NULL,
           CHECK(from_revision<until_revision),CHECK(bytes>0 AND bytes<=524288));
         CREATE TRIGGER point_insert AFTER INSERT ON point_versions BEGIN
           UPDATE point_history SET items=items+1,bytes=bytes+new.bytes WHERE id=1;
         END;
         CREATE TRIGGER point_delete AFTER DELETE ON point_versions BEGIN
           UPDATE point_history SET items=items-1,bytes=bytes-old.bytes WHERE id=1;
         END;",
        )?;
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS point_frontier(id INTEGER PRIMARY KEY CHECK(id=1),
           epoch TEXT NOT NULL,generation INTEGER NOT NULL,
           base_revision INTEGER NOT NULL CHECK(base_revision>=0));",
    )?;
    tx.commit()?;
    Ok(())
}

pub(super) const CERTIFICATES: [&str; 3] = [
    "certified-cut.json", "certified-cut-1.json", "certified-cut-2.json",
];

pub(super) fn certificate_slot(store: &Store, cut: &Cut) -> anyhow::Result<usize> {
    if !available(store)? {
        return Ok(0);
    }
    let slot: Option<usize> = store.db.query_row(
        "SELECT slot FROM point_cuts WHERE epoch=?1 AND generation=?2 AND revision=?3",
        params![cut.epoch, cut.generation, cut.high_water],
        |row| row.get(0),
    ).optional()?;
    if let Some(slot) = slot {
        anyhow::ensure!(slot < CERTIFICATES.len(), "Invalid listing certificate slot");
        return Ok(slot);
    }
    let bound: bool = store.db.query_row("SELECT bound FROM point_history WHERE id=1", [], |row| row.get(0))?;
    anyhow::ensure!(!bound, "The advertised Watch listing certificate slot is missing");
    // The existing certified index can still have a pre-migration cut.
    Ok(0)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn unbind(store: &Store) -> anyhow::Result<()> {
    if available(store)? {
        store.db.execute("DELETE FROM point_cuts", [])?;
        store.db.execute("DELETE FROM point_frontier", [])?;
        store.db.execute(
            "UPDATE point_history SET bound=0,
             retired_through=max(retired_through,(SELECT revision FROM meta WHERE id=1)) WHERE id=1",
            [],
        )?;
    }
    Ok(())
}

// A full census can fill the journal before the next generation is
// published. Its own writes can then evict the revisions proving the
// previous point cut. Retire that cut in the same transaction as the
// eviction. The independent census needs no rows from it. A missing
// proof on entry still goes through the normal coverage reset.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn retire_expired_base(store: &Store) -> anyhow::Result<()> {
    let retired = store.db.execute(
        "UPDATE meta SET generation=0 WHERE id=1 AND ready=0 AND generation>0
         AND EXISTS (
            SELECT 1 FROM point_frontier f JOIN point_cuts p ON p.position=0
            JOIN source_change_state j ON j.id=1
            WHERE f.id=1 AND f.epoch=meta.epoch AND f.generation=meta.generation
              AND p.epoch=f.epoch AND p.generation=f.generation
              AND f.base_revision<p.revision AND f.base_revision<j.floor
         )",
        [],
    )?;
    if retired != 0 {
        store.db.execute(
            "UPDATE generations SET complete=0 WHERE generation IN (SELECT generation FROM point_cuts)",
            [],
        )?;
        unbind(store)?;
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn committed_slots(store: &Store, active: &Cut) -> anyhow::Result<[bool; 3]> {
    let mut retained = [false; 3];
    retained[certificate_slot(store, active)?] = true;
    let mut query = store.db.prepare("SELECT slot FROM point_cuts WHERE epoch=?1")?;
    for slot in query.query_map([&active.epoch], |row| row.get::<_, usize>(0))? {
        let slot = slot?;
        anyhow::ensure!(slot < retained.len(), "Invalid listing certificate slot");
        retained[slot] = true;
    }
    Ok(retained)
}

/// Select the spare certificate slot and stage the corresponding SQLite
/// manifest. A failed transaction leaves both committed slots untouched.
pub(super) fn retain(
    store: &Store,
    cut: &Cut,
    previous: Option<&Cut>,
    overlay: Option<&str>,
) -> anyhow::Result<usize> {
    let previous_slot = previous.map(|cut| certificate_slot(store, cut)).transpose()?;
    let older: Option<usize> = if let Some(previous) = previous {
        store.db.query_row(
            "SELECT older.slot FROM point_cuts AS active CROSS JOIN point_cuts AS older
             WHERE active.position=0 AND active.epoch=?1 AND active.generation=?2 AND active.revision=?3
               AND older.position=1 AND older.epoch=active.epoch",
            params![previous.epoch, previous.generation, previous.high_water],
            |row| row.get(0),
        ).optional()?
    } else {
        None
    };
    let slot = (0..CERTIFICATES.len())
        .find(|slot| Some(*slot) != previous_slot && Some(*slot) != older)
        .ok_or_else(|| anyhow::anyhow!("No spare display certificate slot"))?;
    store.db.execute("DELETE FROM point_cuts", [])?;
    store.db.execute(
        "INSERT INTO point_cuts VALUES(0,?1,?2,?3,?4,NULL)",
        params![cut.epoch, cut.generation, cut.high_water, slot],
    )?;
    if let Some(previous) = previous {
        store.db.execute(
            "INSERT INTO point_cuts VALUES(1,?1,?2,?3,?4,?5)",
            params![previous.epoch, previous.generation, previous.high_water, previous_slot, overlay],
        )?;
    }
    if overlay.is_none_or(|marker| marker.starts_with('-')) {
        store.db.execute(
            "INSERT OR REPLACE INTO point_frontier VALUES(1,?1,?2,?3)",
            params![cut.epoch, cut.generation, cut.high_water],
        )?;
    }
    // At most the two previously readable generations and the new one can
    // be complete. Reclamation sees retirement only after this commit.
    let previous_generation = previous.map_or(cut.generation, |cut| cut.generation);
    store.db.execute(
        "UPDATE generations SET complete=0 WHERE complete=1 AND generation NOT IN(?1,?2)",
        params![cut.generation, previous_generation],
    )?;
    let floor = previous.map_or(cut.high_water, |cut| cut.high_water);
    store.db.execute(
        "UPDATE point_history SET retired_through=max(retired_through,?1),bound=1 WHERE id=1",
        [floor],
    )?;
    Ok(slot)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn reclaim(store: &Store) -> anyhow::Result<()> {
    if !available(store)? {
        return Ok(());
    }
    let candidates = store.db.prepare_cached(
        "SELECT until_revision,bytes FROM point_versions
         WHERE until_revision<=(SELECT retired_through FROM point_history WHERE id=1)
         ORDER BY until_revision LIMIT 128",
    )?.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if candidates.is_empty() {
        return Ok(());
    }
    let tx = store.db.unchecked_transaction()?;
    let until = Instant::now() + Duration::from_millis(50);
    let mut budget = RECLAIM_BYTES;
    for (revision, bytes) in candidates {
        anyhow::ensure!(bytes > 0 && bytes <= RECLAIM_BYTES, "Invalid display history charge");
        if bytes > budget || Instant::now() >= until {
            break;
        }
        tx.execute("DELETE FROM point_versions WHERE until_revision=?1", [revision])?;
        budget -= bytes;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn reserve(store: &Store, bytes: i64, count: i64) -> anyhow::Result<bool> {
    let (items, charged): (i64, i64) = store.db.query_row(
        "SELECT items,bytes FROM point_history WHERE id=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    anyhow::ensure!((0..=HISTORY_ROWS).contains(&items) && (0..=HISTORY_BYTES).contains(&charged),
        "Invalid display history accounting");
    Ok(items + count <= HISTORY_ROWS && charged + bytes <= HISTORY_BYTES && store.wal_headroom()?)
}

pub(super) struct Version {
    pub source: String,
    pub seed: String,
    pub stamp: String,
}

// Revision zero is never a visible source revision. Encode the absence of
// a single added binding explicitly in the existing bounded history. A
// missing version or a damaged seed must never be treated as an insertion.
pub(super) const ABSENT: &str = "absent";

pub(super) enum Predecessor {
    Replaced(Vec<Version>),
    Added(String),
    Removed(Version),
}

/// Reconstruct every closed interval of the preceding publication. Missing
/// evidence is a hard failure, even if the damaged row is outside this page.
pub(super) fn predecessor(
    store: &Store, epoch: &str, generation: i64, old: i64, current: i64,
) -> anyhow::Result<Predecessor> {
    let count = current.checked_sub(old).filter(|n| (1..=PROOF_ROWS).contains(n))
        .ok_or_else(|| anyhow::anyhow!("Display snapshot cut changed"))?;
    anyhow::ensure!(available(store)?, "Display snapshot cut changed");
    let overlay: String = store.db.query_row(
        "SELECT overlay FROM point_cuts WHERE position=1 AND epoch=?1 AND generation=?2 AND revision=?3
            AND length(CAST(overlay AS BLOB)) BETWEEN 1 AND 257",
        params![epoch, generation, old],
        |row| row.get(0),
    ).optional()?.ok_or_else(|| anyhow::anyhow!("Display snapshot cut was retired"))?;
    // A legacy reader requires an exact match between the first source
    // and the overlay. It will reject a new marker before returning any
    // page, including a page that would not encounter the inserted key.
    let addition = overlay.strip_prefix('+');
    let source = addition.unwrap_or(&overlay);
    let cut = Cut { epoch: epoch.to_owned(), generation, high_water: old, database: store.object()? };
    anyhow::ensure!(store.matches_certificate(&cut), "Retained display certificate is unavailable");
    if let Some(source) = overlay.strip_prefix('-') {
        anyhow::ensure!(count == 1, "Invalid display removal interval");
        let key = Key(source.to_owned());
        key.validate()?;
        // Older readers reject this marker and the absent snapshot. Never
        // infer a removal from missing data or a damaged retained version.
        // Match the journal tombstone. The mutable sources table may
        // already be collecting tombstones for a subsequent rebuild.
        let (seed, stamp): (String, String) = store.db.query_row(
            "SELECT v.seed,v.stamp FROM point_versions v
             JOIN source_changes c ON c.revision=v.until_revision AND c.source=v.source
             WHERE v.until_revision=?1 AND v.generation=?2 AND v.source=?3 AND v.from_revision BETWEEN 1 AND ?4
               AND length(CAST(v.seed AS BLOB)) BETWEEN 1 AND 262144
               AND length(CAST(v.stamp AS BLOB)) BETWEEN 1 AND 1024
               AND v.bytes=length(CAST(v.seed AS BLOB))+length(CAST(v.stamp AS BLOB))+length(CAST(v.source AS BLOB))+64
               AND c.tombstone=1 AND c.stamp IS NULL AND c.seed IS NULL
               AND c.bytes=length(CAST(c.source AS BLOB))+64
               AND NOT EXISTS(SELECT 1 FROM snapshots WHERE generation=?2 AND source=?3)",
            params![current, generation, source, old], |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        anyhow::ensure!(store::valid_version(&stamp)
            && repair::plain_saved(&key, &Seed::decode(&key, &seed)?["record"]),
            "Invalid retained saved binding");
        return Ok(Predecessor::Removed(Version { source: key.0, seed, stamp }));
    }
    let mut statement = store.db.prepare_cached(
        "SELECT v.source,v.seed,v.stamp,v.until_revision,v.from_revision,v.bytes FROM point_versions v
          JOIN snapshots s ON s.generation=v.generation AND s.source=v.source
          JOIN source_changes c ON c.revision=v.until_revision AND c.source=v.source
          WHERE v.until_revision>?1 AND v.until_revision<=?2 AND v.generation=?3 AND v.from_revision<=?1
            AND length(CAST(v.source AS BLOB)) BETWEEN 1 AND 256
            AND length(CAST(v.seed AS BLOB))<=262144 AND length(CAST(v.stamp AS BLOB))<=1024
          ORDER BY v.until_revision LIMIT ?4")?;
    let mut query = statement.query(params![old, current, generation, count + 1])?;
    let mut versions = Vec::new();
    let mut bytes = 0;
    while let Some(row) = query.next()? {
        let version = Version { source: row.get(0)?, seed: row.get(1)?, stamp: row.get(2)? };
        let charge = (version.source.len() + version.seed.len() + version.stamp.len() + 64) as i64;
        bytes += charge;
        anyhow::ensure!(bytes <= PROOF_BYTES && row.get::<_, i64>(5)? == charge && versions.len() < count as usize
            && row.get::<_, i64>(3)? == old + versions.len() as i64 + 1
            && (versions.is_empty() == (source == version.source))
            && !versions.iter().any(|v: &Version| v.source == version.source), "Invalid retained display interval");
        let from: i64 = row.get(4)?;
        if addition.is_some() {
            anyhow::ensure!(count == 1 && from == 0 && version.seed == ABSENT && version.stamp.is_empty(),
                "Invalid retained display insertion");
        } else {
            anyhow::ensure!(from > 0 && version.seed != ABSENT && !version.stamp.is_empty(),
                "Invalid retained display version");
        }
        versions.push(version);
    }
    anyhow::ensure!(versions.len() == count as usize, "Retained display row is missing");
    if let Some(source) = addition {
        Key::parts(source)?;
        Ok(Predecessor::Added(source.to_owned()))
    } else {
        Ok(Predecessor::Replaced(versions))
    }
}
