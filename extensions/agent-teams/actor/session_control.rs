//! Teams keeps its own assignment and handover rules. The controller checks
//! both legacy keys and the durable member handle, even when preview is off.
//! The IMMEDIATE transaction excludes binding or reclaim through admission.
//! It never writes team data. The opposite path only reads the provider ledger.
use super::Store;
use crate::state::provider_origin::Origin;
use crate::teams::ops::handover::queue_hold;
use rusqlite::{params, Connection};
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
                return Ok(());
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
        Ok(())
    }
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
    if member == r#""removed""#
        || matches!(
            status.as_str(),
            r#""finished""# | r#""stopped""# | r#""archived""#
        )
    {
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
