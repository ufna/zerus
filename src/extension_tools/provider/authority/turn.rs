//! Read-only proof of a still-running turn attributed to one provider send.
//! This observation has no authority to change the session or settle the job.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    #[serde(flatten)]
    worker: events::Worker,
    request: String,
    input_sha256: String,
}

pub(in super::super) fn turn(state: &Path, machine: &str, bytes: &[u8]) -> Result<Value> {
    read(state, machine, bytes, |slot, origin, request, wire| {
        native::verified_worker(slot, origin)?.current_turn(request, wire)
    })
}

pub(super) fn read(
    state: &Path,
    machine: &str,
    bytes: &[u8],
    inspect: impl FnOnce(&Slot, &Origin, &str, &str) -> Option<String>,
) -> Result<Value> {
    if !decode::<Value>(bytes)?["origin"].is_object() {
        return Err("input");
    }
    let q: Query = decode(bytes)?;
    if !id(&q.request) || !digest(&q.input_sha256) {
        return Err("request");
    }
    events::observe(state, machine, &q.worker, |db, slot| {
        let unproven = || Ok(json!({"status":"unproven", "request":q.request}));
        let origin = &q.worker.origin;
        if slot.agent != "codex" || origin.conversation_id.is_empty() {
            return unproven();
        }
        let Some(wire) = pending(db, &q.worker.grant, origin, &q.request, &q.input_sha256)? else {
            return unproven();
        };
        let Some(marker) = inspect(slot, origin, &q.request, &wire) else {
            return unproven();
        };
        // A result or abandon can arrive while we read native evidence.
        if pending(db, &q.worker.grant, origin, &q.request, &q.input_sha256)?.as_ref()
            != Some(&wire)
        {
            return unproven();
        }
        let pin = proof(
            &q.worker.grant,
            origin,
            &q.request,
            &q.input_sha256,
            &wire,
            &marker,
        );
        Ok(json!({"status":"current", "request":q.request, "turn":pin}))
    })
}

pub(super) fn proof(
    grant: &str,
    origin: &Origin,
    request: &str,
    input: &str,
    wire: &str,
    marker: &str,
) -> String {
    hash(
        &json!([
            "session.turn/1",
            grant,
            request,
            input,
            origin.fingerprint,
            wire,
            marker
        ])
        .to_string(),
    )
}

// A standalone result ticket, even for this worker, proves no send.
pub(super) fn pending(
    db: &Connection,
    grant: &str,
    worker: &Origin,
    request: &str,
    input: &str,
) -> Result<Option<String>> {
    if !actions::has_delivery_pins(db)? {
        return Ok(None);
    }
    let row: Option<(String, String, String)> = db
        .query_row(
            "SELECT r.binding,p.digest,a.outcome FROM admissions a
             JOIN requests r USING(grant_id,request) JOIN delivery_pins p USING(request)
             WHERE a.request=? AND a.grant_id=? AND a.input=? AND r.digest=a.input
               AND a.operation='send' AND a.admitted IS NOT NULL AND a.outcome IS NOT NULL
               AND r.launch=? AND r.value IS NULL AND r.late IS NULL AND r.abandoned=0",
            params![request, grant, input, worker.launch_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|_| "store")?;
    let Some((binding, wire, outcome)) = row else {
        return Ok(None);
    };
    let (origin, _) = decode_binding(&binding, false)?;
    // The owner always writes a compact JSON value. A second key can
    // disappear during decoding, so require a lossless round trip.
    let Ok(saved) = decode::<Value>(outcome.as_bytes()) else {
        return Ok(None);
    };
    Ok((origin == *worker
        && digest(&wire)
        && serde_json::to_string(&saved).map_err(|_| "store")? == outcome
        && saved == actions::submitted_evidence(&origin, request, &wire))
    .then_some(wire))
}
