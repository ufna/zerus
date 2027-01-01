//! A reviewed deadline extension keeps the existing grant, inbox and slots.
//! An exact retry can recover a lost acknowledgement while that grant is live.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Renewal {
    grant: String,
    request: String,
    approval: Approval,
    expires: i64,
    #[serde(default)]
    check: bool,
}

fn decode_renewal(bytes: &[u8]) -> Result<Renewal> {
    // Serde accepts positional structs and treats previous:null as missing.
    // Require named fields and exclude even a null predecessor on this wire.
    let wire: Value = decode(bytes)?;
    let approval = &wire["approval"];
    if !wire.is_object()
        || approval.get("previous").is_some()
        || !approval["slots"].as_array().is_some_and(|slots| {
            slots
                .iter()
                .all(|slot| slot.is_object() && slot.get("existing").is_none_or(Value::is_object))
        })
    {
        return Err("input");
    }
    // Decode the original bytes so duplicate fields are rejected as well.
    decode(bytes)
}

pub(in super::super) fn renew(state: &Path, machine: &str, bytes: &[u8]) -> Result<Value> {
    let renewal = decode_renewal(bytes)?;
    // A check only reads a snapshot. It neither reserves the grant nor
    // replaces the independent validation inside the actual writer.
    let (access, behavior) = if renewal.check {
        (
            OpenFlags::SQLITE_OPEN_READ_ONLY,
            TransactionBehavior::Deferred,
        )
    } else {
        (
            OpenFlags::SQLITE_OPEN_READ_WRITE,
            TransactionBehavior::Immediate,
        )
    };
    let mut db = open_inbox(state, false, access)?;
    let mut gate = crate::session_control::Admission::new(state);
    let tx = db.transaction_with_behavior(behavior).map_err(|_| "busy")?;
    let reply = extend(&tx, machine, &renewal, &mut gate)?;
    // Actual renewal commits the same expiry latch as ordinary admission.
    tx.commit().map_err(|_| "unknown")?;
    Ok(reply)
}

fn extend(
    db: &Connection,
    machine: &str,
    r: &Renewal,
    gate: &mut crate::session_control::Admission<'_>,
) -> Result<Value> {
    let a = &r.approval;
    if a.owner != machine || !id(machine) || !id(&r.request) || r.expires <= a.expires {
        return Err("scope");
    }
    let (revoked, current) = control(db, machine, &r.grant, &a.key)?;
    let inactive = || {
        if r.check {
            Ok(revoked || now()? >= current)
        } else {
            closed(db, &r.grant, revoked, current)
        }
    };
    if inactive()? {
        return Ok(json!({"status":"closed"}));
    }
    let (root, spec, pinned): (String, String, bool) = db
        .query_row(
            "SELECT d.root, d.spec, EXISTS(SELECT 1 FROM pinned_roots WHERE root=d.root)
             FROM delegations d JOIN scopes s USING(grant_id)
             WHERE grant_id=? AND s.owner=? AND s.package=? AND s.project=? AND s.generation=?
               AND s.digest=? AND s.budget=? AND d.hourly=? AND d.retired=0
               AND d.owner_id=s.owner AND d.package_id=s.package AND d.project_id=s.project
               AND NOT EXISTS(SELECT 1 FROM cancelled c WHERE c.owner=s.owner AND c.package=s.package
                              AND c.project=s.project AND c.generation=s.generation)",
            params![r.grant, machine, a.package, a.project, a.generation, a.sha256, a.limit,
                    a.per_hour.unwrap_or(a.limit)],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|_| "store")?
        .ok_or("authority")?;
    if blocked(db, machine, &a.package, &a.project)?
        || latest(db, machine, &a.package, &a.project)?.as_ref() != Some(&r.grant)
        || slot_spec(&a.slots)?.0 != spec
    {
        return Err("authority");
    }
    // A reply lost after commit must still be readable when an attached
    // worker has since exited. The exact receipt grants no new time or
    // action. All fresh renewals and sends check the live worker.
    let prior = receipt(db, &r.request)?;
    for slot in &a.slots {
        if let Some(origin) = &slot.existing {
            if origin.machine_id != machine
                || !attachment::owns(db, &root, &origin.launch_id)?
                || (prior.is_none() && !native::check_worker(slot, origin))
            {
                return Err("origin");
            }
            gate.check(origin, &a.project, &a.sha256)?;
        }
    }
    if gate.pinned() != pinned {
        return Err("authority");
    }

    let horizon = now()? + 86400;
    if inactive()? {
        return Ok(json!({"status":"closed"}));
    }
    if let Some((grant, old, new)) = prior {
        if grant != r.grant || old != a.expires || new != r.expires {
            return Err("conflict");
        }
        if new != current {
            return Err("stale");
        }
    } else {
        if current != a.expires {
            return Err("stale");
        }
        if r.expires > horizon {
            return Err("scope");
        }
        if !r.check {
            record(db, r, current)?;
        }
    }
    let status = if r.check { "eligible" } else { "renewed" };
    Ok(json!({"status":status,"grant":r.grant,"request":r.request,"expires":r.expires}))
}

fn receipt(db: &Connection, request: &str) -> Result<Option<(String, i64, i64)>> {
    if !db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='renewals')",
            [],
            |r| r.get::<_, bool>(0),
        )
        .map_err(|_| "store")?
    {
        return Ok(None);
    }
    db.query_row(
        "SELECT grant_id,prior,expires FROM renewals WHERE request=?",
        [request],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
    .map_err(|_| "store")
}

fn record(db: &Connection, r: &Renewal, current: i64) -> Result<()> {
    if db
        .execute(
            "UPDATE scopes SET expires=? WHERE grant_id=? AND expires=? AND revoked=0",
            params![r.expires, r.grant, current],
        )
        .map_err(|_| "store")?
        != 1
    {
        return Err("stale");
    }
    // Only the first actual renewal introduces the table. Each prior
    // deadline has at most one successor.
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS renewals(
            request TEXT PRIMARY KEY, grant_id TEXT NOT NULL REFERENCES delegations(grant_id),
            prior INTEGER NOT NULL, expires INTEGER NOT NULL, UNIQUE(grant_id,prior)
         ) STRICT;",
    )
    .map_err(|_| "store")?;
    db.execute(
        "INSERT INTO renewals(request,grant_id,prior,expires) VALUES(?,?,?,?)",
        params![r.request, r.grant, current, r.expires],
    )
    .map_err(|_| "store")?;
    Ok(())
}
