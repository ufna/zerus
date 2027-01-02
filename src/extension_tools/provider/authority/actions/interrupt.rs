//! Each submitted send permits at most one interruption, even with a
//! different interrupt UUID. Neither operation retires the result ticket.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    send: String,
    input_sha256: String,
    turn: String,
}

pub(super) struct Verified {
    intent: Intent,
    wire_digest: String,
    marker: String,
}

impl Verified {
    /// The caller checks permission and worker allocation. The opaque
    /// turn observation never substitutes for doing the native read again.
    pub(super) fn check(
        db: &Connection,
        grant: &str,
        origin: &Origin,
        wire: &str,
        inspect: impl FnOnce(&str, &str) -> Option<String>,
    ) -> Result<Option<Self>> {
        let Ok(intent) = decode::<Intent>(wire.as_bytes()) else {
            return Ok(None);
        };
        if !wire.trim_start().starts_with('{')
            || !id(&intent.send)
            || !digest(&intent.input_sha256)
            || !digest(&intent.turn)
            || origin.conversation_id.is_empty()
        {
            return Ok(None);
        }
        let Some(wire_digest) =
            turn::pending(db, grant, origin, &intent.send, &intent.input_sha256)?
        else {
            return Ok(None);
        };
        if db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM interrupt_pins WHERE send=?)",
                [&intent.send],
                |r| r.get::<_, bool>(0),
            )
            .map_err(|_| "store")?
        {
            return Ok(None);
        }
        let Some(marker) = inspect(&intent.send, &wire_digest) else {
            return Ok(None);
        };
        if turn::proof(
            grant,
            origin,
            &intent.send,
            &intent.input_sha256,
            &wire_digest,
            &marker,
        ) != intent.turn
        {
            return Ok(None);
        }
        Ok(Some(Self {
            intent,
            wire_digest,
            marker,
        }))
    }

    pub(super) fn reserve(&self, db: &Connection, request: &str) -> Result<()> {
        db.execute(
            "INSERT INTO interrupt_pins(request,send,marker) VALUES(?,?,?)",
            params![request, self.intent.send, self.marker],
        )
        .map_err(|_| "store")?;
        Ok(())
    }

    // Last owner check under the session writer. Do not retain an inbox
    // transaction during the terminal operation or call back into a worker.
    fn active(&self, db: &Connection, machine: &str, a: &Action, origin: &Origin) -> Result<bool> {
        if turn::pending(
            db,
            &a.grant,
            origin,
            &self.intent.send,
            &self.intent.input_sha256,
        )?
        .as_ref()
            != Some(&self.wire_digest)
        {
            return Ok(false);
        }
        let (revoked, expires) = control(db, machine, &a.grant, &a.key)?;
        Ok(!revoked && now()? < expires)
    }

    pub(super) fn dispatch(
        &self,
        db: &Connection,
        machine: &str,
        a: &Action,
        slot: &Slot,
    ) -> Result<Value> {
        let origin = a.origin.as_ref().ok_or("unknown")?;
        let result = native::verified_worker(slot, origin)
            .ok_or("refused")
            .and_then(|worker| {
                worker.interrupt_turn(
                    &self.intent.send,
                    &self.wire_digest,
                    &self.marker,
                    &a.request,
                    || self.active(db, machine, a, origin).unwrap_or(false),
                )
            });
        match result {
            Ok(()) => Ok(submitted(
                machine,
                &a.request,
                &self.intent.send,
                &self.intent.turn,
            )),
            Err("refused") => Ok(json!({"status":"refused"})),
            Err(_) => Err("unknown"),
        }
    }
}

fn submitted(machine: &str, request: &str, send: &str, proof: &str) -> Value {
    json!({"status":"submitted","owner":machine,"request":request,"send":send,"turn":proof})
}

// A native receipt can outlive the original command, grant or worker.
// Match its private pins rather than assuming anything from a later idle turn.
pub(super) fn reconcile(db: &Connection, machine: &str, grant: &str, request: &str, input: &str) {
    let Ok((send, marker, digest, wire, binding, answered)) = db.query_row(
        "SELECT i.send,i.marker,r.digest,p.digest,r.binding,r.value IS NOT NULL
           FROM admissions a JOIN interrupt_pins i ON i.request=a.request
           JOIN requests r ON r.request=i.send AND r.grant_id=a.grant_id
           JOIN delivery_pins p ON p.request=i.send
          WHERE a.request=? AND a.grant_id=? AND a.input=? AND a.operation='interrupt'
            AND a.admitted IS NOT NULL AND a.outcome IS NULL",
        params![request, grant, input],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, bool>(5)?,
            ))
        },
    ) else {
        return;
    };
    let Ok((origin, _)) = decode_binding(&binding, answered) else {
        return;
    };
    if origin.machine_id != machine
        || !provider_origin::interrupt_submitted(&origin, &send, &wire, &marker, request)
    {
        return;
    }
    let proof = turn::proof(grant, &origin, &send, &digest, &wire, &marker);
    let reply = submitted(machine, request, &send, &proof);
    let _ = db.execute(
        "UPDATE admissions SET outcome=? WHERE request=? AND grant_id=?
        AND input=? AND operation='interrupt' AND outcome IS NULL",
        params![reply.to_string(), request, grant, input],
    );
}
