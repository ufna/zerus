//! A result grant opens an inbox only. The separate session authority binds
//! an explicit operator approval to one machine before any native action.
mod authority;
mod documents;
mod native;
use crate::{
    sqlite_file,
    state::provider_origin::{self, Origin},
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    io::Read,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
    process::ExitCode,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;
const MAX_TARGETS: usize = 16;
const RESULT_TEXT_BYTES: usize = 384;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS scopes(
 grant_id TEXT PRIMARY KEY, key_hash TEXT NOT NULL, owner TEXT NOT NULL,
 package TEXT NOT NULL, digest TEXT NOT NULL, project TEXT NOT NULL, generation TEXT NOT NULL,
 expires INTEGER NOT NULL, remaining INTEGER NOT NULL, budget INTEGER NOT NULL,
 revoked INTEGER NOT NULL DEFAULT 0, UNIQUE(package,project,generation)
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS active_scope ON scopes(package,project) WHERE revoked=0;
CREATE TABLE IF NOT EXISTS requests(
 grant_id TEXT NOT NULL REFERENCES scopes(grant_id), request TEXT NOT NULL,
 digest TEXT NOT NULL, launch TEXT NOT NULL, binding TEXT NOT NULL,
 ticket TEXT NOT NULL UNIQUE, value INTEGER, late INTEGER, abandoned INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(grant_id,request)
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS pending ON requests(grant_id,launch) WHERE value IS NULL AND abandoned=0;
";
const HELP: &str = "hgs extension provider --describe
hgs extension provider origin NAME --json
hgs extension provider grant|expect|assignment|result|receipt|abandon|revoke --json
hgs extension provider authorize|renew|start|first|send|interrupt|action|events|turn|close --json
hgs extension provider access|suspend|unblock --json
hgs extension provider caller --json
Read one JSON object from standard input except for origin and caller. Linux and macOS.
Result grants cannot control sessions. Only authorize enrolls reviewed launch slots.
Interrupt requires a separately approved Codex slot and a current turn proof.
Renew extends a live approval's deadline with its original slots and remaining budget.
Set the optional check flag to true to verify renewal eligibility without changing the approval.
Use access with {} to list local approvals, then suspend with owner and grant.
Unblock permits fresh enrollment only. See docs/provider-sessions.md.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    package: String,
    sha256: String,
    project: String,
    generation: String,
    expires: i64,
    limit: u32,
    key: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Control {
    grant: String,
    key: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    grant: String,
    key: String,
    request: String,
    input_sha256: String,
    #[serde(default)]
    origin: Option<Origin>,
    #[serde(default, deserialize_with = "present")]
    result_text_bytes: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    document: Option<String>,
    #[serde(default, deserialize_with = "present")]
    result_document_bytes: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    ticket: String,
    value: u32,
    #[serde(default, deserialize_with = "present")]
    text: Option<String>,
    #[serde(default, deserialize_with = "present")]
    document: Option<String>,
}

impl Request {
    fn has_options(&self) -> bool {
        self.result_text_bytes.is_some()
            || self.document.is_some()
            || self.result_document_bytes.is_some()
    }
}

// Missing is an older numeric-only wire. Explicit null is never an omission.
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

fn printable(text: &str) -> bool {
    // Unicode letters, marks, numbers, punctuation, symbols and ordinary spaces.
    // Excludes format and bidi controls, C0/C1, private use and other separators.
    // Python 3.9 (the oldest supported operator) knows Unicode 13. A later
    // code point can look unassigned there after the receipt is final.
    static LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\A[[\pL\pM\pN\pP\pS ]&&\p{Age=13.0}]+\z").unwrap()
    });
    (1..=RESULT_TEXT_BYTES).contains(&text.len()) && text.trim() == text && LINE.is_match(text)
}

#[derive(Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Pending,
    Numeric,
    Text(String),
    Document(documents::Document),
}

// Admission and reconciliation need the pin after validating the whole binding.
fn decode_binding(raw: &str, confirmed: bool) -> Result<(Origin, Answer)> {
    let b = documents::Binding::decode(raw, confirmed)?;
    Ok((b.origin, b.answer))
}

fn now() -> Result<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|_| "clock")
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn id(s: &str) -> bool {
    Uuid::parse_str(s).is_ok_and(|v| !v.is_nil() && v.to_string() == s)
}
fn fresh() -> String {
    Uuid::new_v4().to_string()
}

// Keep a live sender visible across the entire gap from admission to
// settlement. A process stopped before spawning its CLI still holds the lock.
// The lock never authorizes a send or release with positive credit.
struct Sender {
    path: std::path::PathBuf,
    guard: std::sync::Arc<zerus_client_core::run::custody::InheritedLock>,
}

impl Sender {
    fn acquire(db: &Connection, state: &Path, request: &str) -> Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        if !id(request) {
            return Err("request");
        }
        let path = state
            .join("provider-inbox-v1")
            .join(format!("send-{request}.lock"));
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .map_err(|_| "store")?;
        let token = sender_identity(&file).ok_or("store")?;
        let guard =
            zerus_client_core::run::custody::InheritedLock::try_lock(file).map_err(|_| "busy")?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS send_guards(request TEXT PRIMARY KEY,identity TEXT NOT NULL) STRICT;").map_err(|_|"store")?;
        db.execute(
            "INSERT INTO send_guards VALUES(?,?)",
            params![request, token],
        )
        .map_err(|_| "store")?;
        Ok(Self { path, guard })
    }
}

fn sender_identity(file: &fs::File) -> Option<String> {
    let m = file.metadata().ok()?;
    // SAFETY: geteuid has no preconditions.
    (m.is_file()
        && m.nlink() == 1
        && m.uid() == unsafe { libc::geteuid() }
        && m.mode() & 0o077 == 0)
        .then(|| format!("{}:{}", m.dev(), m.ino()))
}

fn inactive(db: &Connection, state: &Path, request: &str, admitted: i64) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    // The grace period is additional to proving release of the original
    // inherited lock. Wall time alone cannot establish exit across sleep.
    if !id(request) || admitted <= 0 || !now().is_ok_and(|t| t.saturating_sub(admitted) > 65) {
        return false;
    }
    let path = state
        .join("provider-inbox-v1")
        .join(format!("send-{request}.lock"));
    match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
    {
        Err(_) => false,
        Ok(f) => sender_identity(&f).is_some_and(|identity| {
            db.query_row(
                "SELECT identity FROM send_guards WHERE request=?",
                [request],
                |r| r.get::<_, String>(0),
            )
            .is_ok_and(|expected| identity == expected)
                && zerus_client_core::run::custody::InheritedLock::try_lock(f).is_ok()
        }),
    }
}
fn hash(key: &str) -> String {
    hex::encode(Sha256::digest(key.as_bytes()))
}

fn open(state: &Path, create: bool) -> Result<Connection> {
    open_inbox(state, create, OpenFlags::SQLITE_OPEN_READ_WRITE)
}

fn open_inbox(state: &Path, create: bool, access: OpenFlags) -> Result<Connection> {
    let dir = state.join("provider-inbox-v1");
    if create {
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err("store"),
        }
    }
    let m = fs::symlink_metadata(&dir).map_err(|_| "store")?;
    // SAFETY: geteuid has no preconditions.
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err("store");
    }
    let path = dir.join("results.sqlite3");
    if create {
        sqlite_file::create(&path).map_err(|_| "store")?
    }
    for side in [
        "results.sqlite3-journal",
        "results.sqlite3-wal",
        "results.sqlite3-shm",
    ] {
        let side = dir.join(side);
        // A concurrent COMMIT may remove the rollback journal before this read.
        match sqlite_file::private(&side) {
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err("store"),
        }
    }
    let expected = sqlite_file::private(&path).map_err(|_| "store")?;
    let db = Connection::open_with_flags(&path, access | OpenFlags::SQLITE_OPEN_NOFOLLOW)
        .map_err(|_| "store")?;
    sqlite_file::bind_private(&db, &path, expected).map_err(|_| "store")?;
    db.busy_timeout(Duration::from_secs(2))
        .map_err(|_| "store")?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY;").map_err(|_|"store")?;
    Ok(db)
}

fn grant(db: &Connection, machine: &str, scope: Grant) -> Result<Value> {
    if super::package_identity(&scope.package).is_err()
        || !digest(&scope.sha256)
        || !id(&scope.generation)
        || !id(&scope.project)
        || !(1..=10000).contains(&scope.limit)
        || scope
            .key
            .as_ref()
            .is_some_and(|k| !id(k) || Uuid::parse_str(k).map(|u| u.get_version_num()) != Ok(4))
        || (scope.key.is_none() && scope.expires > now()? + 86400)
        || scope.expires > 253402300799
        || scope.expires <= now()?
    {
        return Err("scope");
    }
    db.execute_batch(SCHEMA).map_err(|_| "store")?;
    db.execute(
        "UPDATE scopes SET revoked=1 WHERE package=? AND project=? AND revoked=0 AND expires<=?",
        params![scope.package, scope.project, now()?],
    )
    .map_err(|_| "store")?;
    let grant = fresh();
    let key = scope.key.unwrap_or_else(fresh);
    db.execute(
        "INSERT INTO scopes(grant_id,key_hash,owner,package,digest,project,generation,expires,remaining,budget)
         VALUES(?,?,?,?,?,?,?,?,?,?) ON CONFLICT DO NOTHING",
        params![grant,hash(&key),machine,scope.package,scope.sha256,scope.project,scope.generation,
                scope.expires,scope.limit,scope.limit],
    ).map_err(|_|"store")?;
    // Only the original operator with the identical scope can recover a lost
    // grant response. A retry never resets the unspent budget or its deadline.
    let actual: String = db
        .query_row(
            "SELECT grant_id FROM scopes WHERE package=? AND project=? AND generation=? AND owner=?
         AND key_hash=? AND digest=? AND expires=? AND budget=? AND revoked=0",
            params![
                scope.package,
                scope.project,
                scope.generation,
                machine,
                hash(&key),
                scope.sha256,
                scope.expires,
                scope.limit
            ],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| "store")?
        .ok_or("generation")?;
    Ok(json!({"grant":actual,"key":key,"owner":machine}))
}

// Latch observed expiry while holding the same transaction used for admission.
// A clock correction cannot reopen an installation once it has been closed.
fn closed(db: &Connection, grant: &str, revoked: bool, expires: i64) -> Result<bool> {
    if revoked {
        return Ok(true);
    }
    if now()? < expires {
        return Ok(false);
    }
    db.execute("UPDATE scopes SET revoked=1 WHERE grant_id=?", [grant])
        .map_err(|_| "store")?;
    Ok(true)
}

fn control(db: &Connection, machine: &str, grant: &str, key: &str) -> Result<(bool, i64)> {
    if !id(grant) || !id(key) {
        return Err("authority");
    }
    db.query_row(
        "SELECT revoked,expires FROM scopes WHERE grant_id=? AND key_hash=? AND owner=?",
        params![grant, hash(key), machine],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(|_| "store")?
    .ok_or("authority")
}

fn request(
    db: &Connection,
    machine: &str,
    mut r: Request,
    abandon: bool,
    resolve: impl FnOnce(&Origin) -> Option<Origin>,
) -> Result<Value> {
    if r.has_options() && (r.origin.is_none() || abandon) {
        return Err("input");
    }
    let registration = r
        .origin
        .take()
        .map(|origin| documents::Binding::pending(origin, &mut r))
        .transpose()?;
    let (revoked, expires) = control(db, machine, &r.grant, &r.key)?;
    if !id(&r.request) || !digest(&r.input_sha256) {
        return Err("request");
    }
    let existing = db
        .query_row(
            "SELECT digest,binding,ticket,value,late,abandoned FROM requests WHERE grant_id=? AND request=?",
            params![r.grant, r.request],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<u32>>(3)?,
                    row.get::<_, Option<u32>>(4)?,
                    row.get::<_,bool>(5)?,
                ))
            },
        )
        .optional()
        .map_err(|_| "store")?;
    if existing.as_ref().is_some_and(|e| e.0 != r.input_sha256) {
        return Err("conflict");
    }
    if abandon {
        let Some((_, _, _, value, _, _)) = existing else {
            return Err("absent");
        };
        if value.is_some() {
            return Err("settled");
        }
        db.execute(
            "UPDATE requests SET abandoned=1 WHERE grant_id=? AND request=? AND value IS NULL",
            params![r.grant, r.request],
        )
        .map_err(|_| "store")?;
        return Ok(json!({"status":"abandoned","active":false}));
    }
    let Some(binding) = registration else {
        let active = !closed(db, &r.grant, revoked, expires)?;
        return Ok(match existing {
            Some((_, _, _, _, late, true)) => {
                json!({"status":"abandoned","active":false,"late":late})
            }
            Some((_, raw, ticket, Some(value), _, _)) => {
                let mut reply = json!({"status":"confirmed","value":value,"active":active});
                if active {
                    let (origin, answer) = decode_binding(&raw, true)?;
                    if origin.conversation_id.is_empty() {
                        reply["origin"] = json!(authority::resolved(db, &ticket)?);
                    }
                    match answer {
                        Answer::Text(text) => reply["text"] = json!(text),
                        Answer::Document(doc) => doc.publish(&mut reply),
                        _ => (),
                    }
                }
                reply
            }
            Some((_, _, _, None, late, _)) if !active || late.is_some() => {
                json!({"status":"closed","late":late,"active":false})
            }
            Some(_) => json!({"status":"waiting","active":true}),
            None => json!({"status":"absent","active":active}),
        });
    };
    let origin = &binding.origin;
    if origin.machine_id != machine || resolve(origin).as_ref() != Some(origin) {
        return Err("origin");
    }
    if closed(db, &r.grant, revoked, expires)? {
        return Ok(json!({"status":"closed"}));
    }
    if origin.conversation_id.is_empty() {
        authority::check_first(db, &r.grant, origin)?;
    }
    if let Some((_, original, ticket, value, _, abandoned)) = existing {
        let prior = documents::Binding::decode(&original, value.is_some())?;
        if abandoned || !prior.same_registration(&binding) {
            return Err("conflict");
        }
        return Ok(binding.registered(&ticket));
    }
    let ticket = fresh();
    if db
        .execute(
            "UPDATE scopes SET remaining=remaining-1 WHERE grant_id=? AND remaining>0",
            [&r.grant],
        )
        .map_err(|_| "store")?
        != 1
    {
        return Err("limit");
    }
    let inserted = db.execute(
        "INSERT INTO requests(grant_id,request,digest,launch,binding,ticket) VALUES(?,?,?,?,?,?)
         ON CONFLICT(grant_id,launch) WHERE value IS NULL AND abandoned=0 DO NOTHING",
        params![r.grant, r.request, r.input_sha256, binding.origin.launch_id, binding.encode()?, ticket],
    ).map_err(|_| "store")?;
    if inserted != 1 {
        return Err("pending");
    }
    Ok(binding.registered(&ticket))
}

fn verify_worker(
    db: &Connection,
    machine: &str,
    ticket: &str,
    expected: &Origin,
    worker: &Origin,
    accepted: bool,
) -> Result<()> {
    if expected.machine_id != machine || worker.machine_id != machine {
        return Err("result");
    }
    if expected.conversation_id.is_empty() {
        authority::verify_first(db, ticket, expected, worker, accepted)
    } else {
        expected.same_worker(worker).then_some(()).ok_or("result")
    }
}

fn result(
    db: &Connection,
    machine: &str,
    r: Reply,
    caller: impl FnOnce() -> Option<Origin>,
) -> Result<Value> {
    if !id(&r.ticket) {
        return Err("result");
    }
    let (raw, revoked, expires, accepted, late, grant): (String, bool, i64, Option<u32>, Option<u32>,String) = db
        .query_row(
            "SELECT binding,revoked OR abandoned,expires,value,late,grant_id FROM requests JOIN scopes USING(grant_id)
        WHERE ticket=? AND owner=?",
            params![r.ticket, machine],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .optional()
        .map_err(|_| "store")?
        .ok_or("result")?;
    let mut binding = documents::Binding::decode(&raw, accepted.is_some())?;
    let answer = binding.reply(&r.ticket, r.text, r.document)?;
    let worker = caller().ok_or("result")?;
    let expected = &binding.origin;
    verify_worker(
        db,
        machine,
        &r.ticket,
        expected,
        &worker,
        accepted.is_some(),
    )?;
    let initial = expected.conversation_id.is_empty();
    let inactive = closed(db, &grant, revoked, expires)?;
    if let Some(value) = accepted {
        return if value == r.value && binding.answer == answer {
            Ok(json!({"status":"confirmed"}))
        } else {
            Ok(json!({"error":"conflict"}))
        };
    }
    if inactive || late.is_some() {
        db.execute(
            "UPDATE requests SET late=? WHERE ticket=? AND late IS NULL AND value IS NULL",
            params![r.value, r.ticket],
        )
        .map_err(|_| "store")?;
        return Ok(json!({"status":"closed"}));
    }
    if initial {
        authority::bind_first(db, &r.ticket, expected, &worker)?;
    }
    binding.answer = answer;
    if db
        .execute(
            "UPDATE requests SET value=?,binding=? WHERE ticket=? AND value IS NULL AND late IS NULL",
            params![r.value, binding.encode()?, r.ticket],
        )
        .map_err(|_| "store")?
        != 1
    {
        return Err("store");
    }
    // The matching live recipient answered its own one-use ticket. Preserve
    // this evidence even if the submitting process never got a terminal reply.
    if !initial {
        authority::answered(db, &r.ticket, expected)?;
    }
    Ok(json!({"status":"confirmed"}))
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|_| "input")
}

fn execute(state: &Path, machine: &str, op: &str, bytes: &[u8]) -> Result<Value> {
    if op == "assignment" {
        return documents::assignment(state, machine, bytes, provider_origin::caller);
    }
    if matches!(op, "expect" | "result") {
        documents::frame(bytes)?;
    }
    if op == "access"
        && fs::symlink_metadata(state.join("provider-inbox-v1"))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return authority::access(None, machine, bytes);
    }
    if op == "renew" {
        return authority::renew(state, machine, bytes);
    }
    if op == "turn" {
        return authority::turn(state, machine, bytes);
    }
    if op == "events" {
        return authority::events(state, machine, bytes);
    }
    let mut db = open(state, matches!(op, "grant" | "authorize" | "close"))?;
    if matches!(op, "start" | "send" | "interrupt" | "action") {
        return authority::dispatch(&mut db, state, machine, op, bytes);
    }
    if op == "authorize" {
        return authority::authorize(&mut db, state, machine, bytes);
    }
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "busy")?;
    // Serde also accepts positional arrays for structs. New opt-ins must
    // explicitly name the field without changing older numeric wires.
    let object = bytes.trim_ascii_start().starts_with(b"{");
    let report = match op {
        "grant" => grant(&tx, machine, decode(bytes)?)?,
        "close" => authority::close(&tx, machine, bytes)?,
        "access" => authority::access(Some(&tx), machine, bytes)?,
        "suspend" | "unblock" => authority::local(&tx, machine, op, bytes)?,
        "expect" | "receipt" | "abandon" => {
            let r: Request = decode(bytes)?;
            if r.origin.is_some() != (op == "expect") || (r.has_options() && !object) {
                return Err("input");
            }
            request(&tx, machine, r, op == "abandon", |o| {
                if o.conversation_id.is_empty() {
                    provider_origin::resolve_first(&o.name, &o.session_id)
                } else {
                    provider_origin::resolve_exact(&o.name, &o.session_id)
                }
            })?
        }
        "result" => {
            let r: Reply = decode(bytes)?;
            if (r.text.is_some() || r.document.is_some()) && !object {
                return Err("input");
            }
            result(&tx, machine, r, provider_origin::caller)?
        }
        "revoke" => {
            let c: Control = decode(bytes)?;
            control(&tx, machine, &c.grant, &c.key)?;
            tx.execute("UPDATE scopes SET revoked=1 WHERE grant_id=?", [&c.grant])
                .map_err(|_| "store")?;
            tx.commit().map_err(|_| "unknown")?;
            authority::after_revoke(&db, state, machine, &c.grant);
            return Ok(json!({"status":"revoked"}));
        }
        _ => return Err("usage"),
    };
    tx.commit().map_err(|_| "unknown")?;
    if report["error"] == "conflict" {
        return Err("conflict");
    }
    Ok(report)
}

/// A linked controller holds its own writer while consulting this index.
/// Never wait for the other writer or create a missing store from here.
#[cfg(feature = "bundled-workflows")]
pub(crate) fn released(
    state: &Path,
    resource: crate::session_control::Resource<'_>,
) -> Result<bool> {
    use crate::session_control::Resource;
    if fs::symlink_metadata(state.join("provider-inbox-v1"))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(true);
    }
    let db = open(state, false)?;
    db.busy_timeout(Duration::ZERO).map_err(|_| "store")?;
    let present = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='session_claims')",
        [], |r|r.get::<_,bool>(0)
    ).map_err(|_|"store")?;
    if !present {
        return Ok(true);
    }
    if let Resource::Discard(project) = resource {
        // A person can exit without credit. Do not rewrite unknown outcomes
        // as refusals or free their session claims. No new approval for a
        // parked member can commit while the caller holds its writer.
        let open = db.query_row("SELECT EXISTS(SELECT 1 FROM delegations d JOIN scopes s USING(grant_id) WHERE d.project_id=? AND s.revoked=0)",
            [project],|r|r.get::<_,bool>(0)).map_err(|_|"store")?;
        if open {
            return Ok(false);
        }
        let mut query = db
            .prepare(
                "SELECT a.request,a.operation,a.admitted FROM admissions a
            JOIN delegations d ON d.grant_id=a.grant_id
            WHERE d.project_id=? AND a.outcome IS NULL LIMIT 65",
            )
            .map_err(|_| "store")?;
        let mut rows = query.query([project]).map_err(|_| "store")?;
        for _ in 0..64 {
            let Some(row) = rows.next().map_err(|_| "store")? else {
                return Ok(true);
            };
            let request: String = row.get(0).map_err(|_| "store")?;
            let operation: String = row.get(1).map_err(|_| "store")?;
            if operation != "send"
                || !inactive(&db, state, &request, row.get(2).map_err(|_| "store")?)
            {
                return Ok(false);
            }
        }
        return Ok(rows.next().map_err(|_| "store")?.is_none());
    }
    let (keys, lookup) = match resource {
        Resource::Discard(_) => unreachable!(),
        Resource::Project(id) => ("SELECT root FROM delegations WHERE project_id=?1", id),
        Resource::Launch(id) => (
            "SELECT root FROM session_claims WHERE launch=?1
                                  UNION SELECT root FROM destinations WHERE launch=?1",
            id,
        ),
        Resource::Run(id) => ("SELECT root FROM session_claims WHERE run_id=?1", id),
        Resource::Session(id) => ("SELECT root FROM session_claims WHERE session_id=?1", id),
    };
    db.query_row(
        &format!(
            "WITH roots AS ({keys})
         SELECT NOT EXISTS(SELECT 1 FROM roots r
             WHERE EXISTS(SELECT 1 FROM delegations d JOIN scopes s USING(grant_id)
                          WHERE d.root=r.root AND s.revoked=0)
                OR EXISTS(SELECT 1 FROM admissions a WHERE a.root=r.root AND a.outcome IS NULL))"
        ),
        [lookup],
        |r| r.get(0),
    )
    .map_err(|_| "store")
}

fn command(args: &[OsString]) -> Result<Value> {
    if matches!(args,[cmd] if cmd=="--describe") {
        return Ok(
            json!({"api":"provider.result/1","localOnly":true,"bytes":4096,
            "sessionAuthority":{"api":"session.owner/1","maxTargets":MAX_TARGETS,"authorizeBytes":262144,"sendBytes":16384,
              "grant":"authorize","renew":true,"events":1,"turn":1,"interrupt":1,"operations":["renew","start","first","send","interrupt","action","events","turn","close"],"management":["access","suspend","unblock"],
              "firstMessage":true,"first":["name","session_id"],"existingSession":true,
              "existingAgents":["codex","claude","kimi"],
              "observedModel":true,"observedEffort":true,"modelServer":true,"resultTextBytes":RESULT_TEXT_BYTES,
              "documentBytes":documents::MAX_BYTES},
            "expires":"exclusive Unix seconds, max 24 h without an operator-supplied key, up to 253402300799 with one",
            "optionalGrantKey":"persist a random UUIDv4 before issue to recover an identical active grant","limit":[1,10000],
            "value":"unsigned 32-bit operator result","ids":"canonical lowercase non-nil UUIDs",
            "conversationPrefixes":{"kimi":"session_"},
            "optional":{"expect":{"result_text_bytes":RESULT_TEXT_BYTES,"document":"assignment for an admitted send",
                "result_document_bytes":documents::MAX_BYTES},
              "result":{"text":"only on opted-in tickets, one printable Unicode 13 line, 1..384 UTF-8 bytes, trimmed",
                "document":"only on opted-in tickets, exact UTF-8 text"},
              "receipt":{"text":"only with an active confirmed answer containing text",
                "document":"with document_sha256 on active confirmed document answers"}},
            "digests":"lowercase SHA-256","activeFalse":"historical only","lostReply":"read receipt, never resend",
            "commands":{"origin":["NAME"],"grant":["package","sha256","generation","project","expires","limit"],
            "expect":["grant","key","request","input_sha256","origin"],"receipt":["grant","key","request","input_sha256"],
            "assignment":["ticket"],"abandon":["grant","key","request","input_sha256"],"revoke":["grant","key"],"result":["ticket","value"]},"sessionControl":false}),
        );
    }
    if let [op, name, flag] = args {
        if op == "origin" && flag == "--json" {
            let origin =
                provider_origin::resolve(name.to_str().ok_or("origin")?).ok_or("origin")?;
            return serde_json::to_value(origin).map_err(|_| "origin");
        }
    }
    let [op, flag] = args else {
        return Err("usage");
    };
    let op = op.to_str().ok_or("usage")?;
    if flag == "--json"
        && matches!(
            op,
            "caller" | "authorize" | "renew" | "start" | "send" | "interrupt" | "events" | "turn"
        )
    {
        crate::cli::check_send_caller(false).map_err(|_| "caller")?;
        if op == "caller" {
            return Ok(json!({"status":"verified"}));
        }
    }
    if flag != "--json"
        || !matches!(
            op,
            "grant"
                | "expect"
                | "assignment"
                | "receipt"
                | "abandon"
                | "revoke"
                | "result"
                | "authorize"
                | "renew"
                | "first"
                | "start"
                | "send"
                | "interrupt"
                | "action"
                | "events"
                | "turn"
                | "close"
                | "access"
                | "suspend"
                | "unblock"
        )
    {
        return Err("usage");
    }
    if matches!(op, "suspend" | "unblock") {
        authority::require_local_owner()?;
    }
    let limit = match op {
        "authorize" | "renew" => 262_144,
        "send" => 16_384,
        "expect" | "result" => documents::MAX_INPUT,
        _ => 4096,
    };
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "input")?;
    if bytes.len() > limit {
        return Err("input");
    }
    if op == "expect" && decode::<Request>(&bytes)?.document.is_some() {
        crate::cli::check_send_caller(false).map_err(|_| "caller")?;
    }
    if op == "first" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct First {
            name: String,
            session_id: String,
        }
        let query: First = decode(&bytes)?;
        let origin =
            provider_origin::resolve_first(&query.name, &query.session_id).ok_or("origin")?;
        return serde_json::to_value(origin).map_err(|_| "origin");
    }
    let state = provider_origin::root().ok_or("store")?;
    let config = crate::config::Config::load().map_err(|_| "owner")?;
    let machine = crate::state::session_graph::caller_machine(&config).map_err(|_| "owner")?;
    execute(&state, &machine, op, &bytes)
}
pub(super) fn run(args: &[OsString]) -> ExitCode {
    if matches!(args,[flag] if flag=="--help"||flag=="-h") {
        return super::author::print_output(HELP, true);
    }
    match command(args) {
        Ok(value)
            if value["status"] == "closed"
                && !matches!(args.first(),Some(v) if v=="receipt" || v=="renew") =>
        {
            eprintln!("{value}");
            ExitCode::FAILURE
        }
        Ok(value) => super::author::print_output(&value.to_string(), true),
        Err(error) => {
            eprintln!("{}", json!({"error":error}));
            ExitCode::from(if error == "usage" { 2 } else { 1 })
        }
    }
}

#[cfg(test)]
mod tests;
