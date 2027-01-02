//! A committed row is the point of admission. A duplicate only reads it.
//! The process that made this reservation is the only one that may execute.
use super::*;
mod interrupt;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    grant: String,
    key: String,
    request: String,
    input_sha256: String,
    target: String,
    slot: u32,
    // Older owners reject this field before execution, including a
    // downgrade between enrollment and a later start or send.
    expected_model: Option<String>,
    #[serde(default, deserialize_with = "present_level")]
    expected_effort: Option<String>,
    origin: Option<Origin>,
    wire: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire<'a> {
    request_id: &'a str,
    expected_run_id: &'a str,
    expected_conversation_id: &'a str,
    only_when_idle: bool,
    text: String,
}

fn authenticated(
    db: &Connection,
    machine: &str,
    grant: &str,
    key: &str,
    request: &str,
    input: &str,
) -> Result<(bool, i64)> {
    if !id(request) || !digest(input) {
        return Err("request");
    }
    let authority = control(db, machine, grant, key)?;
    let enrolled = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM delegations WHERE grant_id=?)",
            [grant],
            |r| r.get::<_, bool>(0),
        )
        .map_err(|_| "authority")?;
    if !enrolled {
        return Err("authority");
    }
    Ok(authority)
}

fn lookup(
    db: &Connection,
    grant: &str,
    request: &str,
    input: &str,
    fingerprint: Option<&str>,
) -> Result<Option<Value>> {
    let existing = db
        .query_row(
            "SELECT grant_id,input,fingerprint,outcome FROM admissions WHERE request=?",
            [request],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()
        .map_err(|_| "store")?;
    let Some((owner, digest, signature, outcome)) = existing else {
        return Ok(None);
    };
    if owner != grant || digest != input || fingerprint.is_some_and(|v| v != signature) {
        return Err("conflict");
    }
    match outcome {
        None => Ok(Some(json!({"status":"unknown"}))),
        Some(encoded) => serde_json::from_str(&encoded)
            .map(Some)
            .map_err(|_| "store"),
    }
}

struct Destination {
    root: String,
    slot: Slot,
    directory: DirectoryId,
    launch: Option<String>,
    allocation: Option<String>,
    worker: Option<String>,
}

fn destination(
    db: &Connection,
    grant: &str,
    target: &str,
    slot: u32,
) -> Result<Option<Destination>> {
    db.query_row(
        "SELECT root,specification,directory,launch,allocation,worker FROM destinations
       JOIN delegations USING(root) WHERE grant_id=? AND target=? AND slot=?",
        params![grant, target, slot],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        },
    )
    .optional()
    .map_err(|_| "store")?
    .map(|(root, spec, directory, launch, allocation, worker)| {
        let slot = serde_json::from_str(&spec).map_err(|_| "store")?;
        Ok(Destination {
            root,
            slot,
            directory: serde_json::from_str(&directory).map_err(|_| "store")?,
            launch,
            allocation,
            worker,
        })
    })
    .transpose()
}

// A fresh allocation is pinned to its original launch, session and run.
// The first send adds the native fingerprint. Attachments have it from start.
fn allocated(db: &Connection, d: &Destination, origin: &Origin) -> Result<bool> {
    let assigned = match &d.slot.existing {
        Some(pin) => {
            pin == origin
                && d.worker.as_ref() == Some(&pin.fingerprint)
                && attachment::owns(db, &d.root, &pin.launch_id)?
        }
        None => d.launch.as_ref() == Some(&origin.launch_id),
    };
    Ok(assigned
        && d.allocation.as_deref() == Some(&format!("{}/{}", origin.session_id, origin.run_id))
        && d.worker.as_ref().is_none_or(|p| p == &origin.fingerprint))
}

pub(super) fn worker_slot(
    db: &Connection,
    grant: &str,
    target: &str,
    slot: u32,
    origin: &Origin,
) -> Result<Slot> {
    let d = destination(db, grant, target, slot)?.ok_or("authority")?;
    if d.slot.target != target
        || d.slot.slot != slot
        || !allocated(db, &d, origin)?
        || d.slot.directory() != Ok(d.directory)
    {
        return Err("origin");
    }
    Ok(d.slot)
}

fn eligible(
    db: &Connection,
    d: &Destination,
    a: &Action,
    origin: &Origin,
    wire: &str,
) -> Result<bool> {
    if !allocated(db, d, origin)? || wire.len() > 4096 {
        return Ok(false);
    }
    let Ok(data) = serde_json::from_str::<Wire<'_>>(wire) else {
        return Ok(false);
    };
    let prompt = data.text.trim_start();
    if data.request_id != a.request
        || data.expected_run_id != origin.run_id
        || data.expected_conversation_id != origin.conversation_id
        || data.only_when_idle == origin.conversation_id.is_empty()
        || prompt.is_empty()
        || prompt.starts_with(['/', '!'])
        || data
            .text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Ok(false);
    }
    let row = db
        .query_row(
            "SELECT binding,ticket FROM requests WHERE grant_id=? AND request=?
         AND digest=? AND launch=? AND value IS NULL AND late IS NULL AND abandoned=0",
            params![a.grant, a.request, a.input_sha256, origin.launch_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(|_| "store")?;
    let Some((binding, ticket)) = row else {
        return Ok(false);
    };
    let (saved, _) = decode_binding(&binding, false)?;
    Ok(saved == *origin && data.text.contains(&ticket))
}

enum Decision {
    Reply(Value),
    Admit(Box<Destination>),
    Interrupt(Box<Slot>, Box<interrupt::Verified>),
}

fn reserve(
    db: &Connection,
    machine: &str,
    op: &str,
    a: &Action,
    signature: &str,
    live: impl Fn(&Slot, &Origin) -> bool,
    gate: &mut crate::session_control::Admission<'_>,
) -> Result<Decision> {
    let (revoked, expires) =
        authenticated(db, machine, &a.grant, &a.key, &a.request, &a.input_sha256)?;
    if let Some(reply) = lookup(db, &a.grant, &a.request, &a.input_sha256, Some(signature))? {
        return Ok(Decision::Reply(reply));
    }
    let refused = || {
        // A late duplicate must not launch after a transient refusal, e.g.
        // when an hourly window rolls over or a folder is restored. Refusals
        // have a separate bound and never count against the execution rate.
        let reply = json!({"status":"refused"});
        if db
            .execute(
                "UPDATE delegations SET refusals=refusals+1 WHERE grant_id=? AND refusals<10000",
                [&a.grant],
            )
            .map_err(|_| "store")?
            != 1
        {
            return Err("limit");
        }
        db.execute(
            "INSERT INTO admissions(request,grant_id,root,input,operation,fingerprint,outcome)
            SELECT ?,grant_id,root,?,?,?,? FROM delegations WHERE grant_id=?",
            params![
                a.request,
                a.input_sha256,
                op,
                signature,
                reply.to_string(),
                a.grant
            ],
        )
        .map_err(|_| "store")?;
        Ok(Decision::Reply(reply))
    };
    if closed(db, &a.grant, revoked, expires)? {
        return refused();
    }
    let Some(d) = destination(db, &a.grant, &a.target, a.slot)? else {
        return refused();
    };
    // An app restart without the local preview is reversible. No admission
    // or budget change until the owner can verify the route again.
    if d.slot.server.is_some() && std::env::var("HGS_MODEL_SERVERS_PREVIEW").as_deref() != Ok("1") {
        return Ok(Decision::Reply(
            json!({"status":"busy","owner":machine,"request":a.request}),
        ));
    }
    if d.slot.target != a.target
        || d.slot.slot != a.slot
        || d.slot.directory() != Ok(d.directory)
        || (d.slot.server.is_some() && a.expected_model.is_none())
        || a.expected_model
            .as_ref()
            .is_some_and(|id| Some(id) != d.slot.model.as_ref())
        || a.expected_effort != d.slot.effort
        || (a.expected_effort.is_some() && a.expected_model.is_none())
    {
        return refused();
    }
    let mut interrupt = None;
    match (op, &a.origin, &a.wire) {
        ("start", None, None) if d.launch.is_none() && d.allocation.is_none() => {
            if let Some(origin) = &d.slot.existing {
                if origin.machine_id != machine
                    || origin.conversation_id.is_empty()
                    || !attachment::owns(db, &d.root, &origin.launch_id)?
                    || !live(&d.slot, origin)
                {
                    return refused();
                }
            } else if std::env::var_os("HGS_TRACKING").is_some_and(|v| v == "0") {
                return refused();
            }
        }
        ("send", Some(origin), Some(wire))
            if origin.machine_id == machine
                && eligible(db, &d, a, origin, wire)?
                && live(&d.slot, origin)
                && zerus_client_core::run::custody::InheritedLock::check_inheritance().is_ok() => {}
        ("interrupt", Some(origin), Some(wire))
            if origin.machine_id == machine
                && d.slot.interrupt == Some(true)
                && allocated(db, &d, origin)? =>
        {
            interrupt =
                interrupt::Verified::check(db, &a.grant, origin, wire, |request, digest| {
                    native::verified_worker(&d.slot, origin)?.current_turn(request, digest)
                })?;
            if interrupt.is_none() {
                return refused();
            }
        }
        _ => return refused(),
    }
    if let Some(origin) = &d.slot.existing {
        let (project, digest): (String, String) = db
            .query_row(
                "SELECT project,digest FROM scopes WHERE grant_id=?",
                [&a.grant],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|_| "store")?;
        match gate.check(origin, &project, &digest) {
            Err("busy") => {
                return Ok(Decision::Reply(
                    json!({"status":"busy","owner":machine,"request":a.request}),
                ))
            }
            Err(_) => return refused(),
            Ok(()) => (),
        }
    }
    // Preserve the hourly window across updates. Even uncertain actions
    // cost one unit and consume their launch slot. A refusal costs no rate.
    let stamp = now()?;
    if closed(db, &a.grant, false, expires)? {
        return refused();
    }
    if db
        .execute(
            "UPDATE delegations SET remaining=remaining-1 WHERE grant_id=? AND remaining>0
                AND hourly>(SELECT count(*) FROM admissions WHERE root=? AND admitted>?)",
            params![a.grant, d.root, stamp - 3600],
        )
        .map_err(|_| "store")?
        != 1
    {
        return refused();
    }
    if let ("start", Some(origin)) = (op, &d.slot.existing) {
        let reply =
            json!({"status":"attached","owner":machine,"request":a.request,"origin":origin});
        let allocation = format!("{}/{}", origin.session_id, origin.run_id);
        if db
            .execute(
                "UPDATE destinations SET allocation=?,worker=? WHERE root=? AND target=? AND slot=?
             AND allocation IS NULL AND launch IS NULL AND worker IS NULL",
                params![allocation, origin.fingerprint, d.root, a.target, a.slot],
            )
            .map_err(|_| "store")?
            != 1
        {
            return Err("conflict");
        }
        db.execute(
            "INSERT INTO admissions(request,grant_id,root,input,operation,fingerprint,admitted,outcome)
             VALUES(?,?,?,?,'attach',?,?,?)",
            params![a.request,a.grant,d.root,a.input_sha256,signature,stamp,reply.to_string()]
        ).map_err(|_|"store")?;
        return Ok(Decision::Reply(reply));
    }
    if op == "send" {
        let origin = a.origin.as_ref().ok_or("input")?;
        let wire = a.wire.as_deref().ok_or("input")?;
        if origin.conversation_id.is_empty() {
            first::reserve_first(db, &a.grant, &a.request, wire)?;
        }
        // A pre-existing slot is already bound. A new launch has a launch
        // request to promote on its first send.
        if d.slot.existing.is_none() && db.execute(
                "UPDATE destinations SET worker=? WHERE root=? AND target=? AND slot=? AND launch=?",
                params![origin.fingerprint,d.root,a.target,a.slot,origin.launch_id],
            ).map_err(|_| "store")? != 1 {
            return Err("conflict");
        }
        db.execute_batch("CREATE TABLE IF NOT EXISTS delivery_pins(
            request TEXT PRIMARY KEY, digest TEXT NOT NULL
        ) STRICT;").map_err(|_| "store")?;
        db.execute("INSERT INTO delivery_pins VALUES(?,?)", params![a.request,hash(wire)])
            .map_err(|_|"store")?;
    } else if op == "start" && db.execute("UPDATE destinations SET launch=? WHERE root=? AND target=? AND slot=? AND launch IS NULL",
            params![a.request,d.root,a.target,a.slot]).map_err(|_| "store")? != 1 {
        return Err("conflict");
    }
    db.execute(
        "INSERT INTO admissions(request,grant_id,root,input,operation,fingerprint,admitted)
            VALUES(?,?,?,?,?,?,?)",
        params![
            a.request,
            a.grant,
            d.root,
            a.input_sha256,
            op,
            signature,
            stamp
        ],
    )
    .map_err(|_| "store")?;
    if let Some(effect) = interrupt {
        effect.reserve(db, &a.request)?;
        return Ok(Decision::Interrupt(Box::new(d.slot), Box::new(effect)));
    }
    Ok(Decision::Admit(Box::new(d)))
}

// Settlement can finish after a revoke. It never reopens a slot or grants
// another effect. A missing commit leaves an explicit unknown, not a retry.
fn settle(db: &mut Connection, a: &Action, signature: &str, reply: &Value) -> Result<()> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "unknown")?;
    if reply["status"] == "started" {
        let session = reply["session_id"]
            .as_str()
            .filter(|v| id(v))
            .ok_or("unknown")?;
        let run = reply["run_id"]
            .as_str()
            .filter(|v| id(v))
            .ok_or("unknown")?;
        let allocation = format!("{session}/{run}");
        if tx
            .execute(
                "UPDATE destinations SET allocation=? WHERE launch=? AND allocation IS NULL",
                params![allocation, a.request],
            )
            .map_err(|_| "unknown")?
            != 1
        {
            return Err("unknown");
        }
    }
    if tx.execute("UPDATE admissions SET outcome=? WHERE grant_id=? AND request=? AND fingerprint=? AND outcome IS NULL",
        params![reply.to_string(),a.grant,a.request,signature]).map_err(|_|"unknown")?!=1{return Err("unknown")}
    tx.commit().map_err(|_| "unknown")
}

pub(in super::super) fn dispatch(
    db: &mut Connection,
    state: &Path,
    machine: &str,
    op: &str,
    bytes: &[u8],
) -> Result<Value> {
    if op == "action" {
        let r: Request = decode(bytes)?;
        if r.origin.is_some()
            || r.result_text_bytes.is_some()
            || r.document.is_some()
            || r.result_document_bytes.is_some()
        {
            return Err("input");
        }
        authenticated(db, machine, &r.grant, &r.key, &r.request, &r.input_sha256)?;
        reconcile(db, state, machine, &r.grant, &r.request, &r.input_sha256);
        let mut reply = lookup(db, &r.grant, &r.request, &r.input_sha256, None)?
            .unwrap_or_else(|| json!({"status":"absent"}));
        if reply["status"] == "unknown" {
            let stamp:Option<i64> = db.query_row(
                "SELECT admitted FROM admissions JOIN scopes USING(grant_id)
                   WHERE request=? AND grant_id=? AND operation='send' AND revoked=1 AND outcome IS NULL",
                params![r.request,r.grant],|r|r.get(0)
            ).optional().map_err(|_|"store")?;
            if stamp.is_some_and(|at| inactive(db, state, &r.request, at)) {
                reply["inactive"] = json!(true);
            }
        }
        return Ok(reply);
    }
    if op == "interrupt" && !decode::<Value>(bytes)?["origin"].is_object() {
        return Err("input");
    }
    let a: Action = decode(bytes)?;
    // Preserve the original fingerprint of pre-existing requests exactly.
    let fields = (op, &a.target, a.slot, &a.origin, &a.wire);
    let signature = hash(
        &match (&a.expected_model, &a.expected_effort) {
            (model, Some(level)) => serde_json::to_string(&(fields, model, level)),
            (Some(model), None) => serde_json::to_string(&(fields, model)),
            (None, None) => serde_json::to_string(&fields),
        }
        .map_err(|_| "input")?,
    );
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "busy")?;
    let mut gate = crate::session_control::Admission::new(state);
    let decision = reserve(
        &tx,
        machine,
        op,
        &a,
        &signature,
        native::check_worker,
        &mut gate,
    )?;
    // Only the native sender inherits custody. Never infer that a tmux
    // interruption has ended just because its owner process has exited.
    let sender = if op == "send" && matches!(&decision, Decision::Admit(_)) {
        Some(Sender::acquire(&tx, state, &a.request)?)
    } else {
        None
    };
    tx.commit().map_err(|_| "unknown")?;
    drop(gate);
    let outcome = match decision {
        Decision::Reply(reply) => return Ok(reply),
        Decision::Interrupt(slot, effect) => effect.dispatch(db, machine, &a, &slot),
        Decision::Admit(d) => match (&a.origin, &a.wire) {
        (None, None) if d.slot.existing.is_none() => native::start(machine, &d.slot, &a.request, d.directory).map(|(name,session_id,run_id)| {
            json!({
                "status":"started","owner":machine,"request":a.request,"name":name,"session_id":session_id,"run_id":run_id
            })
        }),
        (Some(origin), Some(wire)) => native::send(machine, origin, wire, &a.request,sender.as_ref().ok_or("unknown")?),
        _ => Err("unknown"),
        },
    };
    if let Ok(reply) = outcome {
        if settle(db, &a, &signature, &reply).is_ok() {
            if let Some(sender) = sender {
                let _ = fs::remove_file(sender.path);
            }
            return Ok(reply);
        }
    }
    reconcile(db, state, machine, &a.grant, &a.request, &a.input_sha256);
    let reply = lookup(db, &a.grant, &a.request, &a.input_sha256, Some(&signature))?
        .unwrap_or_else(|| json!({"status":"unknown"}));
    if reply["status"] != "unknown" {
        if let Some(sender) = sender {
            let _ = fs::remove_file(sender.path);
        }
    }
    Ok(reply)
}

// A worker can be acquired before the first send creates the pins table.
// Result-only stores and older owners need no session tables either.
pub(super) fn has_delivery_pins(db: &Connection) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='delivery_pins')",
        [],
        |r| r.get(0),
    )
    .map_err(|_| "store")
}

pub(in super::super) fn answered(db: &Connection, ticket: &str, origin: &Origin) -> Result<()> {
    if !has_delivery_pins(db)? {
        return Ok(());
    }
    let found = db
        .query_row(
            "SELECT a.request,p.digest FROM requests r JOIN admissions a USING(grant_id,request)
           JOIN delivery_pins p USING(request)
           WHERE r.ticket=? AND a.operation='send' AND a.outcome IS NULL
             AND a.input=r.digest AND a.admitted IS NOT NULL AND r.value IS NOT NULL",
            [ticket],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(|_| "store")?;
    if let Some((request, digest)) = found {
        let reply = submitted_evidence(origin, &request, &digest);
        db.execute(
            "UPDATE admissions SET outcome=? WHERE request=? AND outcome IS NULL",
            params![reply.to_string(), request],
        )
        .map_err(|_| "store")?;
    }
    Ok(())
}

pub(super) fn submitted_evidence(origin: &Origin, request: &str, digest: &str) -> Value {
    json!({"status":"submitted","name":origin.name,"request_id":request,
        "conversation_id":origin.conversation_id,"run_id":origin.run_id,
        "transport":"terminal","digest":digest})
}

/// Read a bounded set of unsettled sends, then release the SQLite cursor
/// before opening any receipt. The original slot and admission checks in
/// claim still run under the enrollment lock even after successful repair.
pub(super) fn recover_closed(
    db: &Connection,
    state: &Path,
    machine: &str,
    root: &str,
    limit: usize,
) -> Result<usize> {
    let rows = db
        .prepare(
            "SELECT a.grant_id,a.request,a.input FROM admissions a
              JOIN scopes s USING(grant_id)
             WHERE a.root=? AND a.outcome IS NULL AND a.operation IN ('send','interrupt')
               AND s.owner=? AND (s.revoked=1 OR s.expires<=?)
             LIMIT ?",
        )
        .map_err(|_| "store")?
        .query_map(params![root, machine, now()?, limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|_| "store")?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "store")?;
    for (grant, request, input) in &rows {
        reconcile(db, state, machine, grant, request, input);
    }
    Ok(rows.len())
}

/// Pre-upgrade or incomplete pins provide no evidence. Only a native terminal
/// outcome settles this admission, including after revocation. Keep the read
/// outside the writer transaction. The original sender may settle concurrently.
fn reconcile(
    db: &Connection,
    state: &Path,
    machine: &str,
    grant: &str,
    request: &str,
    input: &str,
) {
    interrupt::reconcile(db, machine, grant, request, input);
    let Ok((binding, digest, confirmed)) = db.query_row(
        "SELECT r.binding,p.digest,r.value IS NOT NULL FROM admissions a
            JOIN requests r USING(grant_id, request) JOIN delivery_pins p USING(request)
            WHERE a.request=? AND a.grant_id=? AND a.input=? AND r.digest=a.input
            AND a.operation='send' AND a.admitted IS NOT NULL AND a.outcome IS NULL",
        params![request, grant, input],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
            ))
        },
    ) else {
        return;
    };
    let Ok((origin, _)) = decode_binding(&binding, confirmed) else {
        return;
    };
    if origin.machine_id != machine {
        return;
    }
    let reply = match provider_origin::delivery(state, &origin, request, &digest) {
        Some(true) => submitted_evidence(&origin, request, &digest),
        Some(false) => json!({"status":"not_offered","proof":"native_input_lock"}),
        None => return,
    };
    let _ = db.execute(
        "UPDATE admissions SET outcome=? WHERE request=? AND grant_id=?
        AND input=? AND operation='send' AND outcome IS NULL",
        params![reply.to_string(), request, grant, input],
    );
}
