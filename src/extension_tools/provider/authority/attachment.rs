//! A slot can acquire one specific, already running session. Ownership and the
//! binding receipt are owner-side transactions. Neither operation enters the
//! launcher or sends input. Native birth and conversation are checked again at
//! each send, and a competing activation cannot inherit an old approval.
use super::*;

pub(super) fn present<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<Option<Origin>, D::Error> {
    Origin::deserialize(value).map(Some)
}

pub(super) fn owns(db: &Connection, root: &str, launch: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_claims WHERE launch=? AND root=?)",
        params![launch, root],
        |r| r.get(0),
    )
    .map_err(|_| "store")
}

fn previous(db: &Connection, launch: &str) -> Result<Option<String>> {
    db.query_row(
        "SELECT coalesce((SELECT root FROM session_claims WHERE launch=?),
                         (SELECT root FROM destinations WHERE launch=?))",
        params![launch, launch],
        |r| r.get(0),
    )
    .map_err(|_| "store")
}

/// The previous coordinator may have deleted its keys after a disconnect.
/// Only recover facts from the original owner. No evidence or authority is
/// transferred from the new applicant. Never hold the writer for file reads.
pub(super) fn recover(db: &Connection, state: &Path, machine: &str, a: &Approval) -> Result<()> {
    if a.previous.is_some() || a.owner != machine || a.slots.len() > 64 {
        return Ok(());
    }
    let mut roots = std::collections::BTreeSet::new();
    let mut remaining = 64;
    for origin in a.slots.iter().filter_map(|s| s.existing.as_ref()) {
        if remaining == 0 {
            break;
        }
        if origin.machine_id != machine || !id(&origin.launch_id) {
            continue;
        }
        if let Some(root) = previous(db, &origin.launch_id)? {
            if roots.insert(root.clone()) {
                remaining -= actions::recover_closed(db, state, machine, &root, remaining)?;
            }
        }
    }
    Ok(())
}

/// Called in the enrollment writer transaction, once per existing slot of a
/// new root. Compatible upgrades keep the original root. A new approval after
/// release fences any delayed rotation of the old one, including an original
/// launch made before attachment support existed.
pub(super) fn claim(db: &Connection, root: &str, launch: &str) -> Result<()> {
    if let Some(prior) = previous(db, launch)? {
        if prior == root {
            return Err("slot");
        }
        let (grant, revoked, expires): (String, bool, i64) = db
            .query_row(
                "SELECT d.grant_id, s.revoked, s.expires
               FROM delegations d JOIN scopes s USING(grant_id)
              WHERE d.root=? ORDER BY d.seq DESC LIMIT 1",
                [&prior],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|_| "store")?;
        if !closed(db, &grant, revoked, expires)?
            || db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM admissions WHERE root=? AND outcome IS NULL)",
                    [&prior],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(|_| "store")?
        {
            return Err("occupied");
        }
        db.execute(
            "UPDATE delegations SET retired=1 WHERE grant_id=?",
            [&grant],
        )
        .map_err(|_| "store")?;
    }
    db.execute(
        "INSERT INTO session_claims(launch,root) VALUES(?,?)
         ON CONFLICT(launch) DO UPDATE SET root=excluded.root",
        params![launch, root],
    )
    .map_err(|_| "store")?;
    Ok(())
}
