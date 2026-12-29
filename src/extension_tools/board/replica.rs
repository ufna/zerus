//! A local read model. The remote board is authoritative. Never hold a
//! database transaction over SSH or persist the original request / credential.
use super::{issue, Request, Result, PAGE_SIZE};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use zerus_extension_contract::board::{process::Process, Action};

fn storage<E>(_: E) -> Value {
    issue("storage","Could not access a private board replica. Refresh with the same scope or select a fresh name.")
}
fn invalid() -> Value {
    issue("invalid","Use a local replica name of 1–48 lowercase letters, digits or hyphens, and sync with after 0.")
}
fn stale() -> Value {
    issue(
        "stale",
        "The replica or its scope changed. Refresh the same scope or use a new name.",
    )
}
fn hex(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}
// Only retain known projections. Extra fields could carry credentials,
// even inside a nominally valid binding, stage list, or native task link.
fn closed(v: &Value, fields: &[&str]) -> bool {
    v.as_object().is_some_and(|o| {
        o.iter().all(|(k, x)| {
            if !fields.contains(&k.as_str()) {
                return false;
            }
            match k.as_str() {
                "link" => closed(x, &["machine", "project", "task"]),
                "binding" => closed(x, &["machine", "conversation"]),
                "workflow" => super::workflow(x),
                "escalated" => x.is_boolean(),
                "stages" => x
                    .as_array()
                    .is_some_and(|a| a.len() <= 12 && a.iter().all(Value::is_string)),
                _ => x.is_string() || x.is_u64(),
            }
        })
    })
}
// A projection may be newer than the event. Only the policy and the
// stage names are immutable. Re-evaluate the historical decision with
// that policy, even if a different package version is now installed.
fn routed_events(task: &Value, events: &[Value]) -> bool {
    let Ok(process) = Process::from_task(task) else {
        return false;
    };
    events
        .iter()
        .filter(|e| e["task"] == task["task"])
        .all(|e| {
            let Some(p) = &process else {
                return ["round", "nextRound", "nextStage", "escalated"]
                    .iter()
                    .all(|k| e.get(k).is_none());
            };
            let (Some(stage @ 1..=12), Some(round @ 1..=8), Ok(action)) = (
                e["stage"].as_u64(),
                e["round"].as_u64(),
                serde_json::from_value::<Action>(e["action"].clone()),
            ) else {
                return false;
            };
            if e["stageName"] != task["stages"][stage as usize - 1] {
                return false;
            }
            // A reassignment could have followed an escalation. Links preserve
            // its state. Reconstruct either admissible prior state for the event.
            [false, true].into_iter().any(|escalated| {
                let mut state = Process {
                    workflow: p.workflow.clone(),
                    round: round as u32,
                    escalated,
                };
                state.route(stage as u32, action).is_ok_and(|v| {
                    e["nextStage"] == v.next_stage
                        && e["nextRound"] == v.next_round
                        && e["escalated"] == v.escalated
                })
            })
        })
}

pub(super) fn valid(req: &Value, page: &Value) -> bool {
    let (Some(events), Some(tasks), Some(after), Some(rev)) = (
        page["events"].as_array(),
        page["tasks"].as_array(),
        req["after"].as_u64(),
        page["revision"].as_u64(),
    ) else {
        return false;
    };
    if !events.iter().all(|e| {
        closed(
            e,
            &[
                "revision",
                "task",
                "attempt",
                "action",
                "assignee",
                "requestId",
                "stage",
                "actor",
                "stageName",
                "round",
                "nextRound",
                "nextStage",
                "escalated",
                "memberId",
                "note",
                "link",
            ],
        )
    }) || !tasks.iter().all(|t| {
        closed(
            t,
            &[
                "task",
                "title",
                "assignee",
                "attempt",
                "status",
                "stage",
                "stages",
                "workflow",
                "round",
                "escalated",
                "link",
                "memberId",
                "submittedBy",
                "binding",
            ],
        )
    }) || events.len() > PAGE_SIZE
        || tasks.len() > PAGE_SIZE
        || rev < after
        || !hex(&page["epoch"])
        || page["resume"]["epoch"] != page["epoch"]
        || page["resume"]["after"].as_u64() != Some(page["next"].as_u64().unwrap_or(rev))
    {
        return false;
    }
    let mut ids: BTreeSet<_> = events
        .iter()
        .filter_map(|row| row["task"].as_str())
        .collect();
    ids.len() == tasks.len()
        && tasks.iter().all(|t| {
            t["task"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && ids.remove(id))
                && t["title"].is_string()
                && t["assignee"].is_string()
                && t["attempt"].is_u64()
                && t["stage"].is_u64()
                && routed_events(t, events)
                && matches!(
                    t["status"].as_str(),
                    Some("todo" | "working" | "review" | "accepted")
                )
                && req.get("binding").is_none_or(|b| t["binding"] == *b)
        })
}

fn open(name: &str, create: bool) -> Result<Connection> {
    if name.is_empty()
        || name.len() > 48
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(invalid());
    }
    let root = crate::config::Config::load()
        .map_err(storage)?
        .state
        .join("extension-board-replicas-v1");
    let path = root.join(format!("board-{name}.sqlite3"));
    if !root.is_absolute() {
        return Err(storage(()));
    }
    #[cfg(unix)]
    {
        use std::fs;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
        if create {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&root)
                .map_err(storage)?
        }
        let uid = unsafe { libc::geteuid() };
        let check = |m: &fs::Metadata| m.uid() == uid && m.mode() & 0o077 == 0;
        let dir = root.symlink_metadata().map_err(storage)?;
        if !dir.is_dir() || !check(&dir) {
            return Err(storage(()));
        }
        if create {
            match fs::OpenOptions::new()
                .mode(0o600)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(storage(e)),
            }
        }
        let m = path.symlink_metadata().map_err(storage)?;
        if !m.is_file() || m.nlink() != 1 || !check(&m) {
            return Err(storage(()));
        }
    }
    #[cfg(not(unix))]
    {
        if root.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
            return Err(storage(()));
        }
        zerus_client_core::fsx::ensure_private_dir(&root).map_err(storage)?;
        if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
            return Err(storage(()));
        }
    }
    let flags = if create {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let db = Connection::open_with_flags(&path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)
        .map_err(storage)?;
    db.busy_timeout(std::time::Duration::ZERO)
        .map_err(storage)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")
        .map_err(storage)?;
    if create {
        db.execute_batch("PRAGMA max_page_count=65536;
        CREATE TABLE IF NOT EXISTS checkpoint(id INTEGER PRIMARY KEY CHECK(id=1),scope TEXT NOT NULL,epoch TEXT NOT NULL,cursor INTEGER NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS events(revision INTEGER PRIMARY KEY,body TEXT NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS tasks(id TEXT PRIMARY KEY,first_seen INTEGER NOT NULL UNIQUE,body TEXT NOT NULL) STRICT;").map_err(storage)?;
    }
    Ok(db)
}

type Cursor = (String, String, i64);
fn cursor(db: &Connection) -> Result<Option<Cursor>> {
    db.query_row(
        "SELECT scope,epoch,cursor FROM checkpoint WHERE id=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
    .map_err(storage)
}

pub(super) fn sync(
    name: &str,
    text: &str,
    request: &Request,
    remote: Option<&str>,
) -> Result<Value> {
    if request.action != Action::Sync || request.after != Some(0) {
        return Err(invalid());
    }
    let mut req: Value = serde_json::from_str(text).map_err(storage)?;
    let scope = json!([remote, &req["api"], &req["id"], &req["binding"]]).to_string();
    let mut db = open(name, true)?;
    let previous = cursor(&db)?;
    if let Some((source, epoch, after)) = &previous {
        if source != &scope || request.epoch.as_ref().is_some_and(|e| e != epoch) || *after < 0 {
            return Err(stale());
        }
        req["epoch"] = json!(epoch);
        req["after"] = json!(after);
    }
    let mut page = super::send_to(&req.to_string(), remote)?;
    if !valid(&req, &page) {
        return Err(stale());
    }
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage)?;
    if cursor(&tx)? != previous {
        return Err(stale());
    }
    let events = page["events"].as_array().ok_or_else(stale)?;
    for event in events {
        tx.execute(
            "INSERT INTO events VALUES(?,?)",
            params![
                event["revision"].as_i64().ok_or_else(stale)?,
                event.to_string()
            ],
        )
        .map_err(storage)?;
    }
    for task in page["tasks"].as_array().ok_or_else(stale)? {
        let id = task["task"].as_str().ok_or_else(stale)?;
        // A later page may contain a newer status for a task we already
        // know. Its policy, stage names and session scope never change.
        let previous: Option<String> = tx
            .query_row("SELECT body FROM tasks WHERE id=?", [id], |r| r.get(0))
            .optional()
            .map_err(storage)?;
        if let Some(previous) = previous {
            let prior: Value = serde_json::from_str(&previous).map_err(storage)?;
            if ["workflow", "stages", "binding"]
                .iter()
                .any(|k| prior.get(k) != task.get(k))
            {
                return Err(stale());
            }
        }
        let first_seen = events
            .iter()
            .find(|e| e["task"] == task["task"])
            .and_then(|e| e["revision"].as_i64())
            .ok_or_else(stale)?;
        tx.execute(
            "INSERT INTO tasks VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET body=excluded.body",
            params![id, first_seen, task.to_string()],
        )
        .map_err(storage)?;
    }
    tx.execute("DELETE FROM events WHERE revision <= (SELECT revision FROM events ORDER BY revision DESC LIMIT 1 OFFSET 512)",[]).map_err(storage)?;
    let after = page["resume"]["after"].as_i64().ok_or_else(stale)?;
    tx.execute(
        "INSERT OR REPLACE INTO checkpoint VALUES(1,?,?,?)",
        params![scope, page["epoch"].as_str().ok_or_else(stale)?, after],
    )
    .map_err(storage)?;
    tx.commit().map_err(storage)?;
    page["replica"] = json!({"name":name,"after":after});
    Ok(page)
}
pub(super) fn offline(name: &str, before: Option<i64>) -> Result<String> {
    let mut db = open(name, false)?;
    let tx = db.transaction().map_err(storage)?;
    let (_, epoch, after) = cursor(&tx)?.ok_or_else(stale)?;
    let mut read = tx
        .prepare("SELECT first_seen,body FROM tasks WHERE first_seen<? ORDER BY first_seen DESC LIMIT 21")
        .map_err(storage)?;
    let mut rows = read.query([before.unwrap_or(i64::MAX)]).map_err(storage)?;
    let mut tasks = Vec::new();
    let mut out = json!({"apiVersion":1,"kind":"zerus-board-offline","name":name,"epoch":epoch,"after":after});
    let mut last = 0i64;
    while let Some(row) = rows.next().map_err(storage)? {
        if tasks.len() == PAGE_SIZE {
            out["next"] = json!(last);
            break;
        }
        last = row.get(0).map_err(storage)?;
        let text: String = row.get(1).map_err(storage)?;
        tasks.push(serde_json::from_str::<Value>(&text).map_err(storage)?);
    }
    out["tasks"] = json!(tasks);
    Ok(out.to_string())
}
