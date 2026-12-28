//! One local namespace per installation. The package lock remains held for
//! this bounded exchange. No provider code runs and no native task is touched.
use super::{auth, engine, jobs, Action, Binding, Error, Request, Result, MAX_REVISION};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

use zerus_extension_contract::board::PAGE_SIZE as PAGE;
use zerus_extension_contract::{
    board::process::{Process, Transition},
    Workflow,
};
pub(super) const SCHEMA: &str = "
CREATE TABLE owner(singleton INTEGER PRIMARY KEY CHECK(singleton=1), installation TEXT NOT NULL) STRICT;
CREATE TABLE tasks(
 task TEXT PRIMARY KEY, title TEXT NOT NULL, assignee TEXT NOT NULL, status TEXT NOT NULL,
 attempt INTEGER NOT NULL, created INTEGER NOT NULL UNIQUE,
 machine TEXT, conversation TEXT
) STRICT;
CREATE INDEX tasks_link ON tasks(machine,conversation,created);
CREATE TABLE events(
 revision INTEGER PRIMARY KEY, request TEXT NOT NULL UNIQUE, task TEXT NOT NULL REFERENCES tasks(task),
 attempt INTEGER NOT NULL, action TEXT NOT NULL, assignee TEXT NOT NULL, note TEXT,
 machine TEXT, conversation TEXT
) STRICT;
CREATE INDEX events_task ON events(task,revision);
CREATE INDEX events_link ON events(machine,conversation,revision);
PRAGMA user_version=1;";

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                Error::Busy
            }
            _ => Error::Storage,
        }
    }
}

pub(super) fn database(dir: &Path, key: &str, create: bool) -> Result<Connection> {
    open(dir, key, create, true)
}

// A package can retain a board across update, disable and rollback. Close
// old scheduler admission even when the current manifest has no engine.
// Visiting an ordinary board here must not cause a schema migration.
pub(in super::super) fn retire(dir: &Path, key: &str) -> Result<()> {
    drop(open(dir, key, false, false)?);
    Ok(())
}

fn open(dir: &Path, key: &str, create: bool, upgrade_board: bool) -> Result<Connection> {
    if !super::uuid(key) {
        return Err(Error::Storage);
    }
    let folder = dir.join("extension-boards-v1");
    let path = folder.join(format!("{key}.sqlite"));
    if !folder.try_exists().map_err(|_| Error::Storage)? {
        if !create {
            return Err(Error::Storage);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&folder)
                .map_err(|_| Error::Storage)?;
        }
        #[cfg(windows)]
        zerus_client_core::fsx::ensure_private_dir(&folder).map_err(|_| Error::Storage)?;
    }
    let meta = folder.symlink_metadata().map_err(|_| Error::Storage)?;
    if !meta.is_dir() {
        return Err(Error::Storage);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no arguments.
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(Error::Storage);
        }
    }
    #[cfg(windows)]
    zerus_client_core::fsx::ensure_private_dir(&folder).map_err(|_| Error::Storage)?;
    match path.symlink_metadata() {
        Ok(meta) => {
            if create || meta.len() == 0 || !meta.is_file() {
                return Err(Error::Storage);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                // SAFETY: geteuid has no arguments.
                if meta.uid() != unsafe { libc::geteuid() }
                    || meta.nlink() != 1
                    || meta.mode() & 0o077 != 0
                {
                    return Err(Error::Storage);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !create {
                return Err(Error::Storage);
            }
            let mut opts = std::fs::OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            opts.create_new(true)
                .write(true)
                .open(&path)
                .map_err(|_| Error::Storage)?;
        }
        Err(_) => return Err(Error::Storage),
    };
    let connection = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    connection.busy_timeout(Duration::ZERO)?;
    connection.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;",
    )?;
    if create {
        let tx = connection.unchecked_transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.execute("INSERT INTO owner VALUES(1, ?1)", [key])?;
        tx.commit()?;
    }
    let version = connection.query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))?;
    if !matches!(version, 1..=5) {
        return Err(Error::Storage);
    }
    let actual: String = connection.query_row(
        "SELECT installation FROM owner WHERE singleton=1",
        [],
        |row| row.get(0),
    )?;
    if actual != key {
        return Err(Error::Storage);
    }
    if version == 4 {
        // Older desktops reject versions above 4 before their first tick,
        // handoff or share. Commit that barrier and disarm together. Leave
        // the plan, cursor, identities, pending jobs and receipts untouched.
        let tx = rusqlite::Transaction::new_unchecked(
            &connection,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if tx.execute(
            "UPDATE team_state SET package_revision=NULL,sponsor=NULL WHERE singleton=1",
            [],
        )? != 1
        {
            return Err(Error::Storage);
        }
        tx.execute_batch("PRAGMA user_version=5;")?;
        tx.commit()?;
    }
    if version == 1 && upgrade_board {
        // Add constant defaults without rewriting existing history. The
        // earlier host rejects version 2 rather than bypassing protection.
        let tx = connection.unchecked_transaction()?;
        tx.execute_batch("ALTER TABLE owner ADD COLUMN protected INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE tasks ADD COLUMN stages TEXT;
            ALTER TABLE tasks ADD COLUMN stage INTEGER NOT NULL DEFAULT 1;
            ALTER TABLE tasks ADD COLUMN member TEXT;
            ALTER TABLE tasks ADD COLUMN link TEXT;
            ALTER TABLE tasks ADD COLUMN submitted_by TEXT;
            ALTER TABLE events ADD COLUMN stage INTEGER NOT NULL DEFAULT 1;
            ALTER TABLE events ADD COLUMN stage_name TEXT;
            ALTER TABLE events ADD COLUMN actor TEXT NOT NULL DEFAULT 'local';
            ALTER TABLE events ADD COLUMN member TEXT;
            ALTER TABLE events ADD COLUMN link TEXT;
            CREATE TABLE members(member TEXT PRIMARY KEY,role TEXT NOT NULL CHECK(role IN ('lead','member')),fingerprint TEXT NOT NULL UNIQUE) STRICT;
            CREATE TABLE decisions(revision INTEGER PRIMARY KEY, request TEXT UNIQUE NOT NULL,actor TEXT NOT NULL,verb TEXT NOT NULL,member TEXT NOT NULL,role TEXT NOT NULL) STRICT;
            PRAGMA user_version=2;")?;
        jobs::ensure_schema(&tx)?;
        tx.commit()?;
    }
    Ok(connection)
}

// Before the host commits a new installation, provision its database.
// A missing database for an existing key must never reset a journal to zero.
pub(in super::super) fn provision(dir: &Path, key: &str) -> Result<()> {
    drop(database(dir, key, true)?);
    #[cfg(unix)]
    for folder in [dir.join("extension-boards-v1"), dir.to_path_buf()] {
        std::fs::File::open(folder)
            .and_then(|f| f.sync_all())
            .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

pub(in super::super) fn ensure_removable(dir: &Path, key: &str) -> Result<()> {
    jobs::ensure_removable(&database(dir, key, false)?)
}

fn binding(row: &Row<'_>) -> rusqlite::Result<Option<Binding>> {
    match row.get::<_, Option<String>>("machine")? {
        None => Ok(None),
        Some(machine) => Ok(Some(Binding {
            machine,
            conversation: row.get("conversation")?,
        })),
    }
}

fn optional_text(
    row: &Row<'_>,
    column: &str,
    key: &str,
    value: &mut Value,
) -> rusqlite::Result<()> {
    if let Some(s) = row.get::<_, Option<String>>(column)? {
        value[key] = json!(s);
    }
    Ok(())
}

fn optional_json(row: &Row<'_>, key: &str, value: &mut Value) -> rusqlite::Result<()> {
    if let Some(text) = row.get::<_, Option<String>>(key)? {
        value[key] = serde_json::from_str(&text).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                row.as_ref().column_index(key).unwrap_or_default(),
                rusqlite::types::Type::Text,
                Box::new(err),
            )
        })?;
    }
    Ok(())
}

fn task(row: &Row<'_>) -> rusqlite::Result<Value> {
    let mut value = json!({"task":row.get::<_,String>("task")?,"title":row.get::<_,String>("title")?,
        "assignee":row.get::<_,String>("assignee")?,"attempt":row.get::<_,i64>("attempt")?,
        "status":row.get::<_,String>("status")?});
    value["stage"] = json!(row.get::<_, i64>("stage")?);
    optional_json(row, "stages", &mut value)?;
    if row.as_ref().column_index("process").is_ok() {
        if let Some(text) = row.get::<_, Option<String>>("process")? {
            let process: Process =
                serde_json::from_str(&text).map_err(|_| rusqlite::Error::InvalidQuery)?;
            if !process.matches(&value) {
                return Err(rusqlite::Error::InvalidQuery);
            }
            value["workflow"] = json!(process.workflow);
            value["round"] = json!(process.round);
            value["escalated"] = json!(process.escalated);
        }
    }
    optional_json(row, "link", &mut value)?;
    optional_text(row, "member", "memberId", &mut value)?;
    optional_text(row, "submitted_by", "submittedBy", &mut value)?;
    // Version 1 recorded only local reports. Derive their author on read
    // so migration never scans the task table under the writer lock.
    if value["status"] == "review" && value.get("submittedBy").is_none() {
        value["submittedBy"] = json!("local");
    }
    if let Some(b) = binding(row)? {
        value["binding"] = json!(b)
    }
    Ok(value)
}

fn event(row: &Row<'_>) -> rusqlite::Result<Value> {
    let mut value = json!({"task":row.get::<_,String>("task")?,"attempt":row.get::<_,i64>("attempt")?,
        "assignee":row.get::<_,String>("assignee")?,"revision":row.get::<_,i64>("revision")?,
        "action":row.get::<_,String>("action")?,"requestId":row.get::<_,String>("request")?});
    value["stage"] = json!(row.get::<_, i64>("stage")?);
    value["actor"] = json!(row.get::<_, String>("actor")?);
    optional_text(row, "stage_name", "stageName", &mut value)?;
    if row.as_ref().column_index("transition").is_ok() {
        if let Some(text) = row.get::<_, Option<String>>("transition")? {
            let route: Transition =
                serde_json::from_str(&text).map_err(|_| rusqlite::Error::InvalidQuery)?;
            value["round"] = json!(route.round);
            value["nextStage"] = json!(route.next_stage);
            value["nextRound"] = json!(route.next_round);
            value["escalated"] = json!(route.escalated);
        }
    }
    optional_text(row, "member", "memberId", &mut value)?;
    optional_json(row, "link", &mut value)?;
    if let Some(note) = row.get::<_, Option<String>>("note")? {
        value["note"] = json!(note)
    }
    Ok(value)
}

fn load(db: &Connection, req: &Request) -> Result<Value> {
    let item = db
        .query_row("SELECT * FROM tasks WHERE task=?1", [&req.task], task)
        .optional()?
        .ok_or(Error::Conflict)?;
    if req.binding.is_some() && item["binding"] != json!(req.binding) {
        return Err(Error::Conflict);
    }
    Ok(item)
}

fn receipt(db: &Connection, req: &Request) -> Result<Value> {
    let mut stmt = db.prepare("SELECT * FROM events WHERE request=?1")?;
    let mut rows = stmt.query([&req.request_id])?;
    let row = rows.next()?.ok_or(Error::Conflict)?;
    if req.binding.is_some() && binding(row)? != req.binding {
        return Err(Error::Conflict);
    }
    Ok(event(row)?)
}

fn list(db: &Connection, req: &Request, reply: &mut Value) -> Result<()> {
    use Action::*;
    // Fixed SQL variants let SQLite seek directly to the correct index even
    // when a single conversation has few matches on a very large board.
    let (column, table, order, key) = match req.action {
        List => ("created", "tasks", "< ?1 ORDER BY created DESC", "tasks"),
        Events | Sync => ("revision", "events", "> ?1 ORDER BY revision ASC", "events"),
        History => (
            "revision",
            "events",
            "< ?1 ORDER BY revision DESC",
            "events",
        ),
        _ => return Err(Error::Invalid),
    };
    let mut values: Vec<rusqlite::types::Value> =
        vec![(req.cursor.or(req.after).unwrap_or(MAX_REVISION + 1) as i64).into()];
    let filter = if req.action == History {
        load(db, req)?;
        values.push(req.task.clone().ok_or(Error::Invalid)?.into());
        "task=?2 AND "
    } else if let Some(b) = &req.binding {
        values.extend([b.machine.clone().into(), b.conversation.clone().into()]);
        "machine=?2 AND conversation=?3 AND "
    } else {
        ""
    };
    let mut stmt = db.prepare(&format!(
        "SELECT * FROM {table} WHERE {filter}{column} {order} LIMIT {}",
        PAGE + 1
    ))?;
    let mut rows = stmt.query(rusqlite::params_from_iter(values))?;
    let mut items = Vec::new();
    let mut next = 0u64;
    while let Some(row) = rows.next()? {
        if items.len() == PAGE {
            reply["next"] = json!(next);
            break;
        }
        next = u64::try_from(row.get::<_, i64>(column)?).map_err(|_| Error::Storage)?;
        items.push(if req.action == List {
            task(row)?
        } else {
            event(row)?
        });
    }
    reply[key] = json!(items);
    Ok(())
}

fn check_pin(req: &Request, item: &Value, required: bool) -> Result<()> {
    if req.attempt.is_none() && !required {
        return Ok(());
    }
    if item["stage"].as_u64() != req.stage || item["attempt"].as_u64() != req.attempt {
        return Err(Error::Stale);
    }
    Ok(())
}

fn write(
    db: &Connection,
    req: &Request,
    revision: u64,
    actor: &auth::Principal,
    workflow: Option<&Workflow>,
) -> Result<()> {
    use Action::*;
    if revision > MAX_REVISION {
        return Err(Error::Limit);
    }
    let task = req.task.as_deref().ok_or(Error::Invalid)?;
    if !actor.lead() && !matches!(req.action, Start | Submit) {
        return Err(Error::Permissions);
    }
    if let Some(member) = &req.member_id {
        auth::check_member(db, member)?;
    }
    let mut current = if req.action == Create {
        json!({"task":task,"title":req.title,"status":"todo","attempt":0,"stage":1,
            "assignee":req.assignee,"stages":req.stages,"memberId":req.member_id,
            "link":req.link,"binding":req.binding})
    } else {
        let item = load(db, req)?;
        check_pin(req, &item, actor.protected() || item["stages"].is_array())?;
        if matches!(req.action, Start | Submit) && !actor.worker(&item) {
            return Err(Error::Permissions);
        }
        if matches!(req.action, Accept | Return)
            && actor.protected()
            && item["submittedBy"] == actor.id
        {
            return Err(Error::Permissions);
        }
        if req.action == Reassign
            && item["escalated"] == true
            && actor.protected()
            && item["memberId"] == json!(req.member_id)
        {
            return Err(Error::Conflict);
        }
        jobs::ensure_idle(db, task)?;
        item
    };
    let stage = current["stage"].as_u64().ok_or(Error::Storage)?;
    let names = current["stages"].as_array();
    let total = names.map_or(1, Vec::len) as u64;
    if !(1..=total).contains(&stage) {
        return Err(Error::Storage);
    }
    let label = names
        .and_then(|a| a[(stage - 1) as usize].as_str())
        .map(str::to_owned);
    let status = current["status"].as_str().ok_or(Error::Storage)?.to_owned();
    // Upgrades and rollbacks only affect future tasks. Pin the exact rule
    // alongside the first write, including its acknowledgement of stage IDs.
    let process = if req.action == Create {
        let process = workflow.cloned().map(Process::new);
        if process.as_ref().is_some_and(|p| !p.matches(&current)) {
            return Err(Error::Conflict);
        }
        process
    } else {
        Process::from_task(&current).map_err(|_| Error::Storage)?
    };
    let decision = process
        .map(|mut process| -> Result<_> {
            let transition = process
                .route(stage as u32, req.action)
                .map_err(|_| Error::Conflict)?;
            Ok((process, transition))
        })
        .transpose()?;
    match (status.as_str(), req.action) {
        ("todo", Create) => (),
        ("todo", Start) => {
            let previous = current["attempt"].as_u64().ok_or(Error::Storage)?;
            current["attempt"] = json!(previous.checked_add(1).ok_or(Error::Limit)?);
            current["status"] = json!("working");
        }
        ("working", Submit) => {
            current["status"] = json!("review");
            current["submittedBy"] = json!(actor.id);
        }
        ("review", Return) => {
            if !decision.as_ref().is_some_and(|(_, r)| r.escalated) {
                current["status"] = json!("todo");
            }
        }
        ("review", Accept) if stage < total => {
            current["stage"] = json!(stage + 1);
            current["status"] = json!("todo");
        }
        ("review", Accept) => current["status"] = json!("accepted"),
        ("todo" | "working" | "review", Reassign)
            if current["assignee"] != json!(req.assignee)
                || current["memberId"] != json!(req.member_id) =>
        {
            current["assignee"] = json!(req.assignee);
            current["memberId"] = json!(req.member_id);
            current["status"] = json!("todo");
        }
        ("todo" | "working" | "review", Link) if current["link"] != json!(req.link) => {
            current["link"] = json!(req.link)
        }
        ("todo" | "working" | "review", Unlink) if !current["link"].is_null() => {
            current["link"] = Value::Null
        }
        _ => return Err(Error::Conflict),
    }
    if let Some((_, r)) = &decision {
        current["stage"] = json!(r.next_stage);
    }
    if current["status"] != "review" {
        current["submittedBy"] = Value::Null;
    }
    let assignee = current["assignee"].as_str().ok_or(Error::Storage)?;
    let state = current["status"].as_str().ok_or(Error::Storage)?;
    let member = current["memberId"].as_str();
    let attempt = current["attempt"].as_i64().ok_or(Error::Storage)?;
    let next_stage = current["stage"].as_i64().ok_or(Error::Storage)?;
    let link = (!current["link"].is_null()).then(|| current["link"].to_string());
    let machine = current["binding"]["machine"].as_str();
    let conversation = current["binding"]["conversation"].as_str();
    let revision = revision as i64;
    let changed = if req.action == Create {
        let stages = req.stages.as_ref().map(|_| current["stages"].to_string());
        db.execute("INSERT INTO tasks(task,title,assignee,status,attempt,created,machine,conversation,stages,member,link)
          VALUES(?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(task) DO NOTHING",
          params![task,req.title,assignee,state,attempt,revision,machine,conversation,stages,member,link])?
    } else {
        db.execute("UPDATE tasks SET status=?, attempt=?, assignee=?, member=?, link=?, stage=?, submitted_by=? WHERE task=?",
            params![state,attempt,assignee,member,link,next_stage,current["submittedBy"].as_str(),task])?
    };
    if changed != 1 {
        return Err(Error::Conflict);
    }
    let action = serde_json::to_value(req.action).map_err(|_| Error::Invalid)?;
    let count=db.execute("INSERT INTO events(revision,request,task,attempt,action,assignee,note,machine,conversation,stage,stage_name,actor,member,link)
        VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(request) DO NOTHING",
        params![revision,req.request_id,task,attempt,action.as_str(),assignee,req.note,machine,conversation,stage as i64,label,actor.id,member,link])?;
    if count != 1 {
        return Err(Error::Conflict);
    }
    if let Some((process, transition)) = decision {
        // Leave ordinary v2 boards readable on earlier hosts. From the first
        // routed task onward an earlier host must refuse the whole database.
        if req.action == Create {
            ensure_process(db)?;
        }
        if db.execute(
            "UPDATE tasks SET process=? WHERE task=?",
            params![json!(process).to_string(), task],
        )? != 1
            || db.execute(
                "UPDATE events SET transition=? WHERE revision=?",
                params![json!(transition).to_string(), revision],
            )? != 1
        {
            return Err(Error::Storage);
        }
    }
    Ok(())
}

// The cursor advances only over committed events. Include at most one
// current projection per affected task, in the same SQLite snapshot.
fn sync(db: &Connection, req: &Request, reply: &mut Value, revision: u64) -> Result<()> {
    let events = reply["events"].as_array().ok_or(Error::Storage)?;
    let mut ids = std::collections::BTreeSet::new();
    let mut tasks = Vec::new();
    let mut statement = db.prepare("SELECT * FROM tasks WHERE task=?1")?;
    for event in events {
        let id = event["task"].as_str().ok_or(Error::Storage)?;
        if ids.insert(id) {
            let item = statement.query_row([id], task)?;
            if req.binding.is_some() && item["binding"] != json!(req.binding) {
                return Err(Error::Storage);
            }
            tasks.push(item)
        }
    }
    reply["tasks"] = json!(tasks);
    reply["resume"] =
        json!({"epoch":reply["epoch"],"after":reply["next"].as_u64().unwrap_or(revision)});
    Ok(())
}

pub(super) fn ensure_process(db: &Connection) -> Result<()> {
    if db.query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))? == 2 {
        db.execute_batch(
            "ALTER TABLE tasks ADD COLUMN process TEXT;
                ALTER TABLE events ADD COLUMN transition TEXT;
                PRAGMA user_version=3;",
        )?;
    }

    Ok(())
}
pub(super) fn revision(db: &Connection) -> Result<u64> {
    let revision=db.query_row("SELECT max(coalesce((SELECT max(revision) FROM events),0),coalesce((SELECT max(revision) FROM decisions),0))",[],|row|row.get::<_,i64>(0))?;
    let revision = u64::try_from(revision).map_err(|_| Error::Storage)?;
    if revision > MAX_REVISION {
        return Err(Error::Storage);
    }

    if engine::available(db)? {
        let n: i64 = db.query_row(
            "SELECT coalesce(max(revision),0) FROM team_events",
            [],
            |row| row.get(0),
        )?;
        let n = u64::try_from(n).map_err(|_| Error::Storage)?;
        if n > MAX_REVISION {
            return Err(Error::Storage);
        }
        return Ok(n.max(revision));
    }
    Ok(revision)
}
pub(super) fn exchange(
    dir: &Path,
    key: &str,
    req: &Request,
    reply: &mut Value,
    window: bool,
    workflow: Option<&Workflow>,
    provider: Option<&zerus_extension_contract::Engine>,
) -> Result<()> {
    use Action::*;
    let mut db = database(dir, key, false)?;
    let tx = db.transaction()?;
    let actor = auth::authorize(&tx, req, window, key, reply)?;
    let revision = revision(&tx)?;
    reply["revision"] = json!(revision);
    match req.action {
        Engine => return Err(Error::Permissions),
        Plan | Journal => {
            let policy = workflow.zip(provider).ok_or(Error::Permissions)?;
            engine::handle(&tx, req, &actor, reply, revision, policy)?;
            if req.action == Plan {
                super::shared::project(&tx, key, &req.id, &actor, reply)?;
            }
        }
        List | Events | History | Sync => {
            if req.after.is_some_and(|a| a > revision) {
                return Err(Error::Stale);
            }
            list(&tx, req, reply)?;
            if req.action == List {
                if let Some(workflow) = workflow {
                    reply["workflow"] = json!(workflow);
                }
            }
            if req.action == Sync {
                sync(&tx, req, reply, revision)?;
            }
        }
        Watch => reply["changed"] = json!(Some(revision) != req.revision),
        Members => auth::listing(&tx, &actor, reply)?,
        Receipt => {
            reply["receipt"] = match auth::management_receipt(&tx, req, &actor)? {
                Some(event) => event,
                None if provider.is_some() => match engine::receipt(&tx, req)? {
                    Some(event) => event,
                    None => receipt(&tx, req)?,
                },
                None => receipt(&tx, req)?,
            }
        }
        Job | Jobs => {
            if req.action == Job && req.revision != Some(revision) {
                return Err(Error::Stale);
            }
            let item = load(&tx, req)?;
            check_pin(req, &item, req.action == Job)?;
            if !actor.lead() && !actor.worker(&item) {
                return Err(Error::Permissions);
            }
            if req.action == Job {
                if duplicate(&tx, req)? {
                    return Err(Error::Conflict);
                }
                if !actor.worker(&item)
                    && matches!(
                        req.job.as_ref().and_then(|j| j["op"].as_str()),
                        Some("claim" | "admit" | "finish" | "drain")
                    )
                {
                    return Err(Error::Permissions);
                }
            }
            jobs::handle(&tx, req, revision, reply, actor.lead(), &actor.id)?;
        }
        _ => {
            if req.revision != Some(revision) {
                return Err(Error::Stale);
            }
            if duplicate(&tx, req)? {
                return Err(Error::Conflict);
            }
            if matches!(req.action, Protect | Grant | Revoke) {
                auth::manage(&tx, req, &actor, revision + 1, reply)?;
            } else {
                write(&tx, req, revision + 1, &actor, workflow)?;
                reply["revision"] = json!(revision + 1);
                reply["receipt"] = receipt(&tx, req)?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn duplicate(db: &Connection, req: &Request) -> Result<bool> {
    if engine::duplicate(db, req.request_id.as_deref().ok_or(Error::Invalid)?)? {
        return Ok(true);
    }
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM events WHERE request=?1)
       OR EXISTS(SELECT 1 FROM decisions WHERE request=?1)
       OR EXISTS(SELECT 1 FROM board_job_receipts WHERE request=?1)",
        [&req.request_id],
        |row| row.get(0),
    )?)
}
