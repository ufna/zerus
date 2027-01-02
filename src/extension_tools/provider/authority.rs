//! Machine-local admission. This ledger shares the inbox transaction only
//! for enrollment, revocation and ticket validation. No agent or SSH call
//! ever runs under the SQLite writer lock.
use super::*;
use crate::state::live_checkout::DirectoryId;
use serde::Serialize;

mod actions;
mod attachment;
mod events;
mod first;
mod renewal;
mod turn;
pub(super) use actions::{answered, dispatch};
pub(super) use events::events;
pub(super) use first::{bind_first, check_first, resolved, verify_first};
pub(super) use renewal::renew;
pub(super) use turn::turn;

const SESSION_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS delegations(
 seq INTEGER PRIMARY KEY, grant_id TEXT NOT NULL UNIQUE REFERENCES scopes(grant_id),
 owner_id TEXT NOT NULL, package_id TEXT NOT NULL, project_id TEXT NOT NULL,
 parent TEXT UNIQUE REFERENCES delegations(grant_id),
 root TEXT NOT NULL, spec TEXT NOT NULL, remaining INTEGER NOT NULL, hourly INTEGER NOT NULL,
 retired INTEGER NOT NULL DEFAULT 0, refusals INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX IF NOT EXISTS by_approval ON delegations(owner_id,package_id,project_id,seq);
CREATE INDEX IF NOT EXISTS by_page ON delegations(owner_id,seq);
CREATE INDEX IF NOT EXISTS by_root ON delegations(root,seq);
CREATE TABLE IF NOT EXISTS destinations(
 root TEXT NOT NULL, target TEXT NOT NULL, slot INTEGER NOT NULL, specification TEXT NOT NULL,
 directory TEXT NOT NULL, launch TEXT UNIQUE, allocation TEXT, worker TEXT,
 PRIMARY KEY(root,target,slot)
) STRICT;
CREATE TABLE IF NOT EXISTS admissions(
 request TEXT PRIMARY KEY, grant_id TEXT NOT NULL REFERENCES delegations(grant_id), root TEXT NOT NULL,
 input TEXT NOT NULL, operation TEXT NOT NULL, fingerprint TEXT NOT NULL, admitted INTEGER,
 outcome TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS by_interval ON admissions(root,admitted);
CREATE INDEX IF NOT EXISTS unsettled_by_root ON admissions(root) WHERE outcome IS NULL;
CREATE TABLE IF NOT EXISTS interrupt_pins(
 request TEXT PRIMARY KEY REFERENCES admissions(request), send TEXT UNIQUE NOT NULL REFERENCES admissions(request),
 marker TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS session_claims(
 launch TEXT PRIMARY KEY, root TEXT NOT NULL REFERENCES delegations(grant_id),
 session_id TEXT, run_id TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS by_run ON session_claims(run_id);
CREATE INDEX IF NOT EXISTS by_session ON session_claims(session_id);
CREATE INDEX IF NOT EXISTS by_project ON delegations(project_id,root);
CREATE TABLE IF NOT EXISTS pinned_roots(
 root TEXT PRIMARY KEY REFERENCES delegations(grant_id)
) STRICT;
CREATE TABLE IF NOT EXISTS suspended(
 owner TEXT NOT NULL, package TEXT NOT NULL, project TEXT NOT NULL, grant_id TEXT UNIQUE NOT NULL,
 PRIMARY KEY(owner,package,project)
) STRICT;
CREATE TABLE IF NOT EXISTS cancelled(
 owner TEXT NOT NULL, package TEXT NOT NULL, project TEXT NOT NULL, generation TEXT NOT NULL, key_hash TEXT NOT NULL,
 PRIMARY KEY(owner,package,project,generation)
) STRICT;

";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Slot {
    pub(super) target: String,
    pub(super) slot: u32,
    pub(super) agent: String,
    pub(super) folder: String,
    /// Optional refusal-only constraint from a trusted native folder picker.
    /// Omit it on the wire for older approvals and their rotation hashes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_directory: Option<(u64, u64)>,
    pub(super) account: Option<String>,
    pub(super) model: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_server"
    )]
    pub(super) server: Option<zerus_client_core::model_servers::DirectServer>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_level"
    )]
    pub(super) effort: Option<String>,
    /// Omission requests a fresh process. An explicit null must never do so.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "attachment::present"
    )]
    existing: Option<Origin>,
    // Absence preserves every older slot and approval hash byte for byte.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    interrupt: Option<bool>,
}

// Omission keeps the byte representation of earlier approvals. In particular,
// null or a malformed explicit choice must never select the account default.
fn present_level<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

fn present_server<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<Option<zerus_client_core::model_servers::DirectServer>, D::Error> {
    // The slot wire format allows a named object only. A derived struct
    // deserializer also accepts a positional array by default.
    struct Named;
    impl<'de> serde::de::Visitor<'de> for Named {
        type Value = zerus_client_core::model_servers::DirectServer;
        fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
            out.write_str("a direct model server object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            Self::Value::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    value.deserialize_map(Named).map(Some)
}

fn valid_target(target: &str) -> bool {
    target.len() == 32
        && target
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn label(value: &str) -> bool {
    value.len() <= 128
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl Slot {
    fn directory(&self) -> Result<DirectoryId> {
        let path = Path::new(&self.folder);
        if !valid_target(&self.target)
            || self.slot >= 8
            || self.interrupt.is_some_and(|allow| !allow || self.agent != "codex")
            || !matches!(
                (self.agent.as_str(), self.existing.is_some()),
                ("codex" | "claude", _) | ("kimi", true)
            )
            || !path.is_absolute()
            || self.folder.len() > 4096
            || self.folder.chars().any(char::is_control)
            // Launch normalizes separators and '.' components. Binding later
            // requires the exact spelling approved here, even on macOS.
            || path.components().collect::<std::path::PathBuf>().as_os_str() != path.as_os_str()
            || path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
            || self.account.as_deref().is_some_and(|s| !label(s))
            || match &self.server {
                None => self.model.as_deref().is_some_and(|s| !label(s)),
                Some(pin) => self.account.is_some() || self.existing.is_some() || self.effort.is_some()
                    || !self.model.as_deref().is_some_and(|model| pin.valid(model))
                    || !crate::state::model_servers::direct_available(pin, &self.agent),
            }
            || self.effort.as_deref().is_some_and(|level| {
                self.account.is_none()
                    || self.model.as_ref().is_none_or(|model| model.len() > 120)
                    || self.existing.is_some()
                    || !crate::providers::launch::get(&self.agent)
                        .is_some_and(|codec| codec.valid_account_effort(level))
            })
        {
            return Err("slot");
        }
        DirectoryId::capture(path)
            .map_err(|_| "folder")?
            .filter(|id| {
                self.expected_directory
                    .is_none_or(|pin| pin == (id.device, id.inode))
            })
            .ok_or("folder")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    package: String,
    sha256: String,
    project: String,
    generation: String,
    expires: i64,
    limit: u32,
    per_hour: Option<u32>,
    key: String,
    owner: String,
    slots: Vec<Slot>,
    previous: Option<Control>,
}

// Preserve the enrollment hash format and the original order. Checking the
// live directory identities also catches a replaced folder at the same path.
fn slot_spec(slots: &[Slot]) -> Result<(String, Vec<DirectoryId>)> {
    if !(1..=64).contains(&slots.len()) {
        return Err("scope");
    }
    let mut pins = Vec::new();
    let mut targets = std::collections::BTreeSet::new();
    for slot in slots {
        targets.insert(&slot.target);
        pins.push(slot.directory()?);
    }
    if targets.len() > MAX_TARGETS {
        return Err("scope");
    }
    let spec = hash(&serde_json::to_string(&(slots, &pins)).map_err(|_| "scope")?);
    Ok((spec, pins))
}

fn blocked(db: &Connection, machine: &str, package: &str, project: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM suspended WHERE owner=? AND package=? AND project=?)",
        params![machine, package, project],
        |r| r.get(0),
    )
    .map_err(|_| "store")
}

fn latest(db: &Connection, machine: &str, package: &str, project: &str) -> Result<Option<String>> {
    db.query_row("SELECT grant_id FROM delegations WHERE owner_id=? AND package_id=? AND project_id=? ORDER BY seq DESC LIMIT 1",
        params![machine,package,project],|r|r.get(0)).optional().map_err(|_|"store")
}

pub(super) fn authorize(
    db: &mut Connection,
    state: &Path,
    machine: &str,
    bytes: &[u8],
) -> Result<Value> {
    let a: Approval = decode(bytes)?;
    if a.slots.iter().any(|slot| slot.interrupt.is_some()) {
        // An older positional slot can never opt into a new authority.
        let wire: Value = decode(bytes)?;
        if !wire["slots"]
            .as_array()
            .is_some_and(|slots| slots.iter().all(Value::is_object))
        {
            return Err("input");
        }
    }
    // Missing tables on first use and missing proofs both fall through to
    // normal admission. Only a committed receipt can clear a prior claim.
    let _ = attachment::recover(db, state, machine, &a);
    let mut gate = crate::session_control::Admission::new(state);
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "busy")?;
    let report = enroll(&tx, machine, a, &mut gate)?;
    tx.commit().map_err(|_| "unknown")?;
    Ok(report)
}

pub(super) fn after_revoke(db: &Connection, state: &Path, machine: &str, grant: &str) {
    // Receipt repair cannot delay the actual fence or undo a revocation.
    // Result-only grants have no delegation.
    if let Ok(root) = db.query_row(
        "SELECT root FROM delegations WHERE grant_id=? AND owner_id=?",
        params![grant, machine],
        |r| r.get::<_, String>(0),
    ) {
        let _ = actions::recover_closed(db, state, machine, &root, 64);
    }
}

fn enroll(
    db: &Connection,
    machine: &str,
    a: Approval,
    gate: &mut crate::session_control::Admission<'_>,
) -> Result<Value> {
    let hourly = a.per_hour.unwrap_or(a.limit);
    if a.owner != machine
        || !id(machine)
        || !(1..=10000).contains(&hourly)
        || a.expires > now()? + 86400
    {
        return Err("scope");
    }
    db.execute_batch(SCHEMA).map_err(|_| "store")?;
    db.execute_batch(SESSION_SCHEMA).map_err(|_| "store")?;
    if blocked(db,machine,&a.package,&a.project)? ||
        db.query_row("SELECT EXISTS(SELECT 1 FROM cancelled WHERE owner=? AND package=? AND project=? AND generation=?)",
        params![machine,a.package,a.project,a.generation],|r|r.get::<_,bool>(0)).map_err(|_|"store")? {
        return Err("closed")
    }

    // Only identical slots, original lifetime and unspent budget may cross an
    // approved update. The launch bindings and rate window live on the root.
    let (spec, pins) = slot_spec(&a.slots)?;
    let parent = a.previous.as_ref().map(|p| p.grant.as_str());
    let root = if let Some(previous) = &a.previous {
        if previous.key == a.key || !control(db, machine, &previous.grant, &previous.key)?.0 {
            return Err("authority");
        }
        Some(
            db.query_row(
                "SELECT root FROM delegations d JOIN scopes s USING(grant_id)
          WHERE grant_id=? AND package=? AND project=? AND expires=? AND d.remaining>=?
          AND hourly=? AND spec=? AND generation<>? AND retired=0",
                params![
                    previous.grant,
                    a.package,
                    a.project,
                    a.expires,
                    a.limit,
                    hourly,
                    spec,
                    a.generation
                ],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| "store")?
            .ok_or("authority")?,
        )
    } else {
        None
    };
    let existing = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM scopes WHERE package=? AND project=? AND generation=?)",
            params![a.package, a.project, a.generation],
            |r| r.get::<_, bool>(0),
        )
        .map_err(|_| "store")?;
    let mut result = grant(
        db,
        machine,
        Grant {
            package: a.package.clone(),
            sha256: a.sha256.clone(),
            project: a.project.clone(),
            generation: a.generation,
            expires: a.expires,
            limit: a.limit,
            key: Some(a.key),
        },
    )?;
    let grant_id = result["grant"].as_str().ok_or("store")?.to_owned();
    let grant = grant_id.as_str();
    if existing {
        // An existing result-only grant can never acquire a session port.
        let same=db.query_row("SELECT EXISTS(SELECT 1 FROM delegations WHERE grant_id=? AND spec=? AND hourly=? AND parent IS ?)",
            params![grant,spec,hourly,parent],|r|r.get::<_,bool>(0)).map_err(|_|"store")?;
        if !same {
            return Err("authority");
        }
        if db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pinned_roots WHERE root=?)",
                [grant],
                |r| r.get::<_, bool>(0),
            )
            .map_err(|_| "store")?
        {
            result["pinned"] = json!(true);
        }
        return Ok(result);
    }
    if parent.is_some() && latest(db, machine, &a.package, &a.project)?.as_deref() != parent {
        return Err("stale");
    }
    let root = root.as_deref().unwrap_or(grant);
    if parent.is_some()
        && db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pinned_roots WHERE root=?)",
                [root],
                |r| r.get::<_, bool>(0),
            )
            .map_err(|_| "store")?
    {
        return Err("authority");
    }
    for slot in &a.slots {
        if let Some(origin) = &slot.existing {
            if origin.machine_id != machine
                || origin.conversation_id.is_empty()
                || (parent.is_none() && !native::check_worker(slot, origin))
            {
                return Err("origin");
            }
            gate.check(origin, &a.project, &a.sha256)?;
        }
    }
    db.execute(
        "INSERT INTO delegations(grant_id,parent,root,spec,remaining,hourly,owner_id,package_id,project_id) VALUES(?,?,?,?,?,?,?,?,?)",
        params![grant, parent, root, spec, a.limit, hourly,machine,a.package,a.project],
    )
    .map_err(|_| "generation")?;
    if parent.is_none() {
        if gate.pinned() {
            db.execute("INSERT INTO pinned_roots VALUES(?)", [root])
                .map_err(|_| "store")?;
            result["pinned"] = json!(true);
        }
        for (slot, pin) in a.slots.iter().zip(pins) {
            if let Some(origin) = &slot.existing {
                attachment::claim(db, root, &origin.launch_id)?;
                db.execute(
                    "UPDATE session_claims SET session_id=?,run_id=? WHERE launch=? AND root=?",
                    params![origin.session_id, origin.run_id, origin.launch_id, root],
                )
                .map_err(|_| "store")?;
            }
            db.execute("INSERT INTO destinations(root,target,slot,specification,directory) VALUES(?,?,?,?,?)",
                params![root,slot.target,slot.slot,serde_json::to_string(slot).map_err(|_|"slot")?,serde_json::to_string(&pin).map_err(|_|"folder")?]).map_err(|_|"slot")?;
        }
    }
    Ok(result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancellation {
    owner: String,
    package: String,
    project: String,
    generation: String,
    key: String,
}

// An enrollment reply may never arrive. Fence its exact generation even
// when the delayed enrollment has not reached this machine yet.
pub(super) fn close(db: &Connection, machine: &str, bytes: &[u8]) -> Result<Value> {
    let c: Cancellation = decode(bytes)?;
    if c.owner != machine
        || !id(&c.generation)
        || !id(&c.project)
        || !id(&c.key)
        || super::super::package_identity(&c.package).is_err()
    {
        return Err("scope");
    }
    db.execute_batch(SCHEMA).map_err(|_| "store")?;
    db.execute_batch(SESSION_SCHEMA).map_err(|_| "store")?;
    let key = hash(&c.key);
    let args = params![machine, c.package, c.project, c.generation];
    for sql in [
        "SELECT key_hash FROM scopes WHERE owner=? AND package=? AND project=? AND generation=?",
        "SELECT key_hash FROM cancelled WHERE owner=? AND package=? AND project=? AND generation=?",
    ] {
        let found = db
            .query_row(sql, args, |r| r.get::<_, String>(0))
            .optional()
            .map_err(|_| "store")?;
        if found.is_some_and(|s| s != key) {
            return Err("authority");
        }
    }
    db.execute(
        "INSERT OR IGNORE INTO cancelled VALUES (?,?,?,?,?)",
        params![machine, c.package, c.project, c.generation, key],
    )
    .map_err(|_| "store")?;
    db.execute(
        "UPDATE scopes SET revoked=1 WHERE owner=? AND package=? AND project=? AND generation=?",
        args,
    )
    .map_err(|_| "store")?;
    Ok(json!({"status":"revoked"}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    after: Option<i64>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    owner: String,
    grant: String,
}

pub(super) fn require_local_owner() -> Result<()> {
    if crate::caller::ancestry::check().is_err()
        || crate::state::dsh::host_refusal().is_some()
        || crate::state::dsh::claims_deepseek()
        || std::env::var_os("HGS_SESSION").is_some()
        || std::env::var_os("HGS_RUN_ID").is_some()
    {
        return Err("local_terminal");
    }
    Ok(())
}

pub(super) fn access(db: Option<&Connection>, machine: &str, bytes: &[u8]) -> Result<Value> {
    let q: Page = decode(bytes)?;
    let after = q.after.unwrap_or(0);
    let limit = q.limit.unwrap_or(25);
    if after < 0 || !(1..=100).contains(&limit) {
        return Err("page");
    }
    let empty = || Ok(json!({"owner":machine,"entries":[],"next":null}));
    let Some(db) = db else { return empty() };
    if !db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='delegations')",
            [],
            |r| r.get::<_, bool>(0),
        )
        .map_err(|_| "store")?
    {
        return empty();
    }
    let mut stmt = db.prepare(
        "SELECT d.seq,s.grant_id,s.package,s.project,s.generation,s.digest,s.expires,
             s.revoked,d.remaining,d.hourly,(SELECT count(*) FROM destinations t WHERE t.root=d.root),
             EXISTS(SELECT 1 FROM suspended b WHERE b.grant_id=s.grant_id)
             FROM scopes s JOIN delegations d USING(grant_id)
             WHERE d.owner_id=? AND d.seq>? ORDER BY d.seq LIMIT ?"
    ).map_err(|_| "store")?;
    let rows = stmt
        .query_map(params![machine, after, limit + 1], |row| {
            let grant: String = row.get(1)?;
            let expires: i64 = row.get(6)?;
            let entry = json!({
                "grant":grant, "package":row.get::<_, String>(2)?,
                "project":row.get::<_, String>(3)?, "generation":row.get::<_, String>(4)?,
                "sha256":row.get::<_, String>(5)?, "expires":expires,
                "remaining":row.get::<_, u32>(8)?, "per_hour":row.get::<_, u32>(9)?,
                "slots":row.get::<_, u32>(10)?, "blocked":row.get::<_, bool>(11)?
            });
            Ok((
                row.get::<_, i64>(0)?,
                grant,
                row.get::<_, bool>(7)?,
                expires,
                entry,
            ))
        })
        .map_err(|_| "store")?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "store")?;
    drop(stmt);
    let next = (rows.len() > limit as usize).then(|| rows[limit as usize - 1].0);
    let mut entries = Vec::new();
    for (_, grant, revoked, expires, mut entry) in rows.into_iter().take(limit as usize) {
        entry["active"] = json!(!closed(db, &grant, revoked, expires)?);
        entries.push(entry);
    }
    Ok(json!({"owner":machine,"entries":entries,"next":next}))
}

pub(super) fn local(db: &Connection, machine: &str, op: &str, bytes: &[u8]) -> Result<Value> {
    let choice: Choice = decode(bytes)?;
    if choice.owner != machine || !id(&choice.grant) {
        return Err("authority");
    }
    let (package,project,retired):(String,String,bool)=db.query_row(
        "SELECT package,project,retired FROM scopes JOIN delegations USING(grant_id) WHERE owner=? AND grant_id=?",
        params![machine,choice.grant],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(|_|"store")?.ok_or("authority")?;
    if op == "unblock" {
        // This is not a resume. Even if the operator returns with the old
        // credential it can never use that generation again.
        if db
            .execute(
                "DELETE FROM suspended WHERE owner=? AND grant_id=?",
                params![machine, choice.grant],
            )
            .map_err(|_| "store")?
            != 1
        {
            return Err("stale");
        }
        return Ok(json!({"status":"unblocked"}));
    }
    // A coordinator can close the inbox, disconnect and rotate much
    // later. The local owner must still be able to veto that handoff.
    if latest(db, machine, &package, &project)?.as_ref() != Some(&choice.grant) {
        return Err("stale");
    }
    if retired {
        let same = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM suspended WHERE owner=? AND grant_id=?)",
                params![machine, choice.grant],
                |r| r.get::<_, bool>(0),
            )
            .map_err(|_| "store")?;
        if !same {
            return Err("stale");
        }
    } else {
        db.execute(
            "INSERT INTO suspended VALUES(?,?,?,?)",
            params![machine, package, project, choice.grant],
        )
        .map_err(|_| "store")?;
        db.execute(
            "UPDATE delegations SET retired=1 WHERE grant_id=?",
            [&choice.grant],
        )
        .map_err(|_| "store")?;
        db.execute(
            "UPDATE scopes SET revoked=1 WHERE grant_id=?",
            [choice.grant],
        )
        .map_err(|_| "store")?;
    }
    Ok(json!({"status":"suspended"}))
}

#[cfg(test)]
mod tests;
