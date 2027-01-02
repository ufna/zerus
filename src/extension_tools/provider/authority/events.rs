//! Read one page for an acquired slot. The trusted operator starts each
//! subscription at a null cursor and keeps the returned position private.
use super::*;

#[derive(Deserialize)]
pub(super) struct Worker {
    pub(super) grant: String,
    key: String,
    owner: String,
    target: String,
    slot: u32,
    pub(super) origin: Origin,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    #[serde(flatten)]
    worker: Worker,
    after: Option<i64>,
}

pub(in super::super) fn events(state: &Path, machine: &str, bytes: &[u8]) -> Result<Value> {
    read(state, machine, bytes, |slot, origin, after| {
        native::verified_worker(slot, origin)
            .ok_or("origin")?
            .events(state, after)
    })
}

pub(super) fn read(
    state: &Path,
    machine: &str,
    bytes: &[u8],
    page: impl FnOnce(&Slot, &Origin, Option<i64>) -> Result<Value>,
) -> Result<Value> {
    // Require named fields and an explicit baseline or cursor. Decode the
    // original bytes too, so duplicate fields are refused.
    let wire: Value = decode(bytes)?;
    if !wire["origin"].is_object() || wire.get("after").is_none() {
        return Err("input");
    }
    let q: Query = decode(bytes)?;
    if q.after.is_some_and(|seq| seq < 0) {
        return Err("input");
    }
    observe(state, machine, &q.worker, |_, slot| {
        page(slot, &q.worker.origin, q.after)
    })
}

/// Both native observations concern a single acquired worker. Keep the
/// caller proof, grant and controller checks identical for either read.
pub(super) fn observe(
    state: &Path,
    machine: &str,
    q: &Worker,
    read: impl FnOnce(&Connection, &Slot) -> Result<Value>,
) -> Result<Value> {
    if q.owner != machine || q.origin.machine_id != machine {
        return Err("authority");
    }
    let mut db = open_inbox(state, false, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = db.transaction().map_err(|_| "busy")?;
    let (revoked, expires) = control(&tx, machine, &q.grant, &q.key)?;
    if revoked || now()? >= expires {
        return Ok(json!({"status":"closed"}));
    }
    let (project, digest): (String, String) = tx
        .query_row(
            "SELECT s.project,s.digest FROM delegations d JOIN scopes s USING(grant_id)
              WHERE grant_id=? AND d.retired=0 AND d.owner_id=s.owner
                AND d.package_id=s.package AND d.project_id=s.project",
            [&q.grant],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| "authority")?;
    let slot = actions::worker_slot(&tx, &q.grant, &q.target, q.slot, &q.origin)?;
    tx.commit().map_err(|_| "busy")?;

    // Release the inbox snapshot during journal I/O. A concurrent revoke,
    // suspend or rotation must still fence this page before publication.
    let mut gate = crate::session_control::Admission::new(state);
    if slot.existing.is_some() {
        gate.check(&q.origin, &project, &digest)?;
    }
    let result = read(&db, &slot);
    let (revoked, expires) = control(&db, machine, &q.grant, &q.key)?;
    if revoked || now()? >= expires {
        return Ok(json!({"status":"closed"}));
    }
    result
}
