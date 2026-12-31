//! Teams keeps its own assignment and handover rules. The controller checks
//! both legacy keys and the durable member handle, even when preview is off.
//! The IMMEDIATE transaction excludes binding or reclaim through admission.
//! It never writes team data. The opposite path only reads the provider ledger.
use super::Store;
use crate::state::provider_origin::Origin;
use crate::teams::ops::handover::queue_hold;
use rusqlite::{params, Connection, OpenFlags};
use std::path::Path;

#[derive(Default)]
pub(crate) struct Gate(Option<Connection>, bool);

impl Gate {
    pub(crate) fn pinned(&self) -> bool {
        self.1
    }

    pub(crate) fn check(
        &mut self,
        state: &Path,
        origin: &Origin,
        project: &str,
        digest: &str,
    ) -> Result<(), &'static str> {
        if self.0.is_none() {
            let Some(db) = Store::existing_unmigrated(state)
                .map_err(|_| "occupied")?
                .db
            else {
                return check_launch(state, origin, None);
            };
            db.busy_timeout(std::time::Duration::from_secs(1))
                .map_err(|_| "busy")?;
            db.execute_batch("BEGIN IMMEDIATE").map_err(|e| {
                if super::is_busy(&e) {
                    "busy"
                } else {
                    "occupied"
                }
            })?;
            self.0 = Some(db);
        }
        let db = self.0.as_ref().ok_or("occupied")?;
        self.1 |= permitted(db, origin, project, digest).ok_or("occupied")?;
        check_launch(state, origin, Some(db))
    }
}

// The native child can start before the actor records its binding. The
// launch plan is durable before spawn. Its launch_id survives a restart and
// differs from the per-effect "original" UUID. Hold the roster writer from
// the binding read through the other controller's commit.
fn check_launch(
    state: &Path,
    origin: &Origin,
    roster: Option<&Connection>,
) -> Result<(), &'static str> {
    let path = crate::platform::canonical(state)
        .map_err(|_| "occupied")?
        .join("teams/member-launch-v1.sqlite3");
    if std::fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(());
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let sibling = path.with_file_name(format!("member-launch-v1.sqlite3{suffix}"));
        if let Err(e) = crate::sqlite_file::private(&sibling) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err("occupied");
            }
        }
    }
    let identity = crate::sqlite_file::private(&path).map_err(|_| "occupied")?;
    let launches = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| "occupied")?;
    crate::sqlite_file::bind_private(&launches, &path, identity).map_err(|_| "occupied")?;
    launches
        .busy_timeout(std::time::Duration::ZERO)
        .map_err(|_| "busy")?;
    launch_available(&launches, &origin.launch_id, roster)
        .map_err(|e| {
            if super::is_busy(&e) {
                "busy"
            } else {
                "occupied"
            }
        })?
        .then_some(())
        .ok_or("occupied")
}

fn launch_available(
    db: &Connection,
    launch: &str,
    roster: Option<&Connection>,
) -> rusqlite::Result<bool> {
    // Current ledgers look up the exact launch. The older state index
    // covers a store capped at 16,384 rows / 64 MiB. Filter out unrelated
    // launches before the limit, including while preview is off. Version 1
    // predates the budget, so bound the entire file before a legacy read.
    // The actor is the only process that upgrades this database.
    let version: u32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    match version {
        2..=4 => (),
        1 => {
            let bytes: u64 = db.query_row(
                "SELECT page_size*page_count FROM pragma_page_size,pragma_page_count",
                [],
                |r| r.get(0),
            )?;
            if bytes > 64 << 20 {
                return Ok(false);
            }
        }
        _ => return Ok(false),
    }
    let mut statement = db.prepare(
        "SELECT team,member FROM originals
         WHERE json_extract(data,'$.state') IN ('launch_intent','launch_unknown','submitted')
           AND json_extract(data,'$.plan.launch_id')=?1 LIMIT 2",
    )?;
    let mut rows = statement.query([launch])?;
    let Some(row) = rows.next()? else {
        return Ok(true);
    };
    let Some(roster) = roster else {
        return Ok(false);
    };
    let (member, status): (String, String) = roster.query_row(
        "SELECT m.state,t.status FROM members m JOIN teams t ON m.team=t.id WHERE m.team=? AND m.id=?",
        params![row.get::<_,String>(0)?,row.get::<_,String>(1)?],
        |r|Ok((r.get(0)?,r.get(1)?)),
    )?;
    Ok(retired(&member, &status) && rows.next()?.is_none())
}

fn retired(member: &str, status: &str) -> bool {
    member == r#""removed""# || matches!(status, r#""finished""# | r#""stopped""# | r#""archived""#)
}

fn permitted(db: &Connection, origin: &Origin, project: &str, digest: &str) -> Option<bool> {
    // All three lookups use unique indexes. Refuse ambiguous, partial and
    // unreadable bindings. A plain pause does not release a member.
    let mut statement = db.prepare(
        "WITH bound(team,member) AS (
           SELECT team,id FROM members WHERE machine=?1 AND session_id IN (?2,?3)
           UNION SELECT team,member FROM member_handles WHERE machine=?1 AND session_id=?4
         ) SELECT b.team,m.state,t.status,t.revision,t.person_paused,m.person_stopped,m.machine,m.session_id,t.lead=b.member
           FROM bound b LEFT JOIN teams t ON t.id=b.team
           LEFT JOIN members m ON m.team=b.team AND m.id=b.member LIMIT 2"
    ).ok()?;
    let launch = format!("launch_id:{}", origin.launch_id);
    let run = format!("run_id:{}", origin.run_id);
    let mut rows = statement
        .query(params![origin.machine_id, launch, run, origin.session_id])
        .ok()?;
    let Some(row) = rows.next().ok()? else {
        return Some(false);
    };
    let team: String = row.get(0).ok()?;
    let member: String = row.get(1).ok()?;
    let status: String = row.get(2).ok()?;
    let revision: u64 = row.get(3).ok()?;
    let paused: bool = row.get(4).ok()?;
    let stopped: bool = row.get(5).ok()?;
    let machine: String = row.get(6).ok()?;
    let key: String = row.get(7).ok()?;
    let lead: bool = row.get(8).ok()?;
    if rows.next().ok()?.is_some() {
        return None;
    }
    if retired(&member, &status) {
        return Some(false);
    }
    if status != r#""paused""#
        || lead
        || !paused
        || stopped
        || member != r#""active""#
        || machine != origin.machine_id
        || key != launch
    {
        return None;
    }
    let hold = queue_hold(db, &team).ok()??;
    hold.permits(project, digest, revision).then_some(true)
}
