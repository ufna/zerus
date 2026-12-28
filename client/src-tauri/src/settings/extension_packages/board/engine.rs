//! Read-only compatibility with retired package plans. Only ordinary board
//! operations may advance the shared revision or reserve new request IDs.
use super::{auth, Error, Request, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use zerus_extension_contract::{
    board::{Action, PAGE_SIZE},
    Engine, Workflow,
};
use zerus_team_planner::Plan;

const LIMIT: usize = 220 * 1024;

pub(super) fn available(db: &Connection) -> Result<bool> {
    Ok(db.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? >= 4)
}

fn load(db: &Connection) -> Result<Plan> {
    if !available(db)? {
        return Ok(Plan::default());
    }
    let bytes: String = db.query_row(
        "SELECT plan FROM team_state WHERE singleton=1 AND length(CAST(plan AS BLOB))<=?",
        [LIMIT as i64],
        |r| r.get(0),
    )?;
    let plan: Plan = serde_json::from_str(&bytes).map_err(|_| Error::Storage)?;
    plan.validate().map_err(|_| Error::Storage)?;
    Ok(plan)
}

pub(super) fn duplicate(db: &Connection, id: &str) -> Result<bool> {
    Ok(available(db)?
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM team_events WHERE request=?)",
            [id],
            |r| r.get(0),
        )?)
}

const EVENT: &str = "SELECT revision,
    CASE WHEN length(CAST(request AS BLOB))=36 THEN request END,
    CASE WHEN length(CAST(receipt AS BLOB))<8192 THEN receipt END FROM team_events";

fn decode((revision, request, data): (i64, String, String)) -> Result<Value> {
    let event: Value = serde_json::from_str(&data).map_err(|_| Error::Storage)?;
    if event["revision"] != revision
        || event["requestId"] != request
        || !zerus_extension_contract::board::engine::receipt(&event)
    {
        return Err(Error::Storage);
    }
    Ok(event)
}

pub(super) fn receipt(db: &Connection, req: &Request) -> Result<Option<Value>> {
    if req.binding.is_some() || !available(db)? {
        return Ok(None);
    }
    db.query_row(
        &format!("{EVENT} WHERE request=?"),
        [&req.request_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()?
    .map(decode)
    .transpose()
}

fn page(db: &Connection, after: u64, revision: u64) -> Result<Vec<Value>> {
    let mut statement = db.prepare(&format!(
        "{EVENT} WHERE revision>? AND revision<=? ORDER BY revision LIMIT ?"
    ))?;
    let mut rows = statement.query(params![after as i64, revision as i64, PAGE_SIZE as i64])?;
    let mut events = Vec::new();
    while let Some(row) = rows.next()? {
        events.push(decode((row.get(0)?, row.get(1)?, row.get(2)?))?);
    }
    Ok(events)
}

fn journal(db: &Connection, req: &Request, reply: &mut Value, revision: u64) -> Result<()> {
    let after = req.after.ok_or(Error::Invalid)?;
    if after > revision {
        return Err(Error::Stale);
    }
    let events = if available(db)? {
        page(db, after, revision)?
    } else {
        Vec::new()
    };
    reply["next"] = if events.len() == PAGE_SIZE {
        events[PAGE_SIZE - 1]["revision"].clone()
    } else {
        json!(revision)
    };
    reply["events"] = json!(events);
    Ok(())
}

pub(super) fn handle(
    db: &Connection,
    req: &Request,
    actor: &auth::Principal,
    reply: &mut Value,
    revision: u64,
    policy: (&Workflow, &Engine),
) -> Result<()> {
    if !actor.protected() && req.action != Action::Plan {
        return Err(Error::Permissions);
    }
    if req.action == Action::Journal {
        return journal(db, req, reply, revision);
    }
    reply["plan"] = json!(load(db)?);
    reply["workflow"] = json!(policy.0);
    reply["engine"] = json!(policy.1);
    reply["scheduled"] = json!(false);
    reply["readOnly"] = json!(true);
    Ok(())
}

// Stream one committed snapshot in primary-key order. The export can run
// before startup retirement. Never expose a board key or member credential.
pub(in super::super) fn export(
    db: &Connection,
    ledger: Option<&Connection>,
    key: &str,
    package: Option<&str>,
    output: &mut impl std::io::Write,
) -> Result<Option<usize>> {
    let owned: bool = db.query_row(
        "SELECT installation=? FROM owner WHERE singleton=1",
        [key],
        |r| r.get(0),
    )?;
    if !owned {
        return Err(Error::Storage);
    }
    match db.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? {
        1..=3 => return Ok(None),
        4 | 5 => (),
        _ => return Err(Error::Storage),
    }
    verify_handoffs(db, ledger, key)?;
    let board = super::archive_id(key)?;
    let revision = super::database::revision(db)?;
    let plan = load(db)?;
    writeln!(
        output,
        "{}",
        json!({"kind":"plan","board":board,"package":package,
        "revision":revision,"plan":plan})
    )
    .map_err(|_| Error::Storage)?;
    let mut count = 0;
    let mut after = 0;
    while after < revision {
        // Release the read cursor before output can block on a slow disk.
        let events = page(db, after, revision)?;
        if events.is_empty() {
            break;
        }
        for event in events {
            after = event["revision"].as_u64().ok_or(Error::Storage)?;
            writeln!(
                output,
                "{}",
                json!({"kind":"event","board":board,"receipt":event})
            )
            .map_err(|_| Error::Storage)?;
            count += 1;
        }
    }
    Ok(Some(count))
}

// A ledger reservation can predate a crash before its board witness.
// The reverse cannot happen. Never report a missing original as zero sends.
fn verify_handoffs(db: &Connection, ledger: Option<&Connection>, key: &str) -> Result<()> {
    if !db.table_exists(None, "native_handoffs")? {
        return Ok(());
    }
    let mut statement = db.prepare(
        "SELECT CASE WHEN length(CAST(task AS BLOB)) BETWEEN 1 AND 64 THEN task END,
            attempt, CASE WHEN length(CAST(request AS BLOB))=36 THEN request END
         FROM native_handoffs WHERE (task,attempt) > (?,?) ORDER BY task,attempt LIMIT ?",
    )?;
    let mut task = String::new();
    let mut attempt = 0u32;
    loop {
        let records = statement
            .query_map(params![task, attempt, PAGE_SIZE as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if records.is_empty() {
            return Ok(());
        }
        for (next, n, request) in records {
            if !super::super::handoff::witness_exists(
                ledger.ok_or(Error::Storage)?,
                &request,
                key,
                &next,
                n,
            )? {
                return Err(Error::Storage);
            }
            task = next;
            attempt = n;
        }
    }
}
