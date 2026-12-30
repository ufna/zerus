//! A provisional origin identifies one freshly started process. Its first
//! input is immutable. A result may bind one conversation only when the
//! original launch, submission, prompt acknowledgement and start agree.
use super::*;

pub(in super::super) fn check_first(db: &Connection, grant: &str, origin: &Origin) -> Result<()> {
    // Inbox-only grants must never issue provisional tickets. The launch must
    // be one of this installation's own confirmed, as yet unbound allocations.
    let found = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM delegations d JOIN destinations t USING(root)
         WHERE d.grant_id=? AND t.launch=? AND t.allocation=? AND t.worker IS NULL)",
            params![
                grant,
                origin.launch_id,
                format!("{}/{}", origin.session_id, origin.run_id)
            ],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|_| "authority")?;
    found.then_some(()).ok_or("authority")
}

pub(super) fn reserve_first(db: &Connection, grant: &str, request: &str, wire: &str) -> Result<()> {
    // Additive and lazy for profiles with existing result-only inboxes.
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS first_messages(
            ticket TEXT PRIMARY KEY REFERENCES requests(ticket),
            wire_digest TEXT NOT NULL, verified TEXT
        ) STRICT;",
    )
    .map_err(|_| "store")?;
    let count = db
        .execute(
            "INSERT INTO first_messages(ticket,wire_digest)
         SELECT ticket,? FROM requests WHERE grant_id=? AND request=?",
            params![hash(wire), grant, request],
        )
        .map_err(|_| "store")?;
    (count == 1).then_some(()).ok_or("store")
}

pub(in super::super) fn resolved(db: &Connection, ticket: &str) -> Result<Origin> {
    let value: String = db
        .query_row(
            "SELECT verified FROM first_messages WHERE ticket=?",
            [ticket],
            |row| row.get(0),
        )
        .map_err(|_| "store")?;
    let verified: Origin = serde_json::from_str(&value).map_err(|_| "store")?;
    if verified.conversation_id.is_empty() {
        return Err("store");
    }
    Ok(verified)
}

pub(in super::super) fn verify_first(
    db: &Connection,
    ticket: &str,
    prior: &Origin,
    current: &Origin,
    accepted: bool,
) -> Result<()> {
    if accepted {
        let saved = resolved(db, ticket)?;
        return saved.same_worker(current).then_some(()).ok_or("result");
    }
    let (request, digest): (String, String) = db
        .query_row(
            "SELECT r.request,f.wire_digest FROM first_messages f JOIN requests r USING(ticket)
         JOIN admissions a ON a.grant_id=r.grant_id AND a.request=r.request AND a.input=r.digest
         WHERE f.ticket=? AND f.verified IS NULL AND a.operation='send' AND a.admitted IS NOT NULL",
            [ticket],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| "result")?;
    provider_origin::first_delivery(prior, current, &request, &digest)
        .then_some(())
        .ok_or("result")
}

// Run inside the same writer transaction as the first successful result.
// The original binding and wire remain untouched for lost delivery queries.
pub(in super::super) fn bind_first(
    db: &Connection,
    ticket: &str,
    prior: &Origin,
    current: &Origin,
) -> Result<()> {
    let bound = db
        .execute(
            "UPDATE destinations SET worker=? WHERE launch=? AND worker=? AND allocation=?",
            params![
                current.fingerprint,
                prior.launch_id,
                prior.fingerprint,
                format!("{}/{}", current.session_id, current.run_id)
            ],
        )
        .map_err(|_| "store")?;
    let saved = db
        .execute(
            "UPDATE first_messages SET verified=? WHERE ticket=? AND verified IS NULL",
            params![serde_json::to_string(current).map_err(|_| "store")?, ticket],
        )
        .map_err(|_| "store")?;
    (bound == 1 && saved == 1).then_some(()).ok_or("store")
}
