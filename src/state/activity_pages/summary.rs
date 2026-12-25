//! An on-demand owner report. The host resolves the exact binding on every
//! call. A checkpoint correlates one retained window, never authorizes a read.
use super::*;
use serde::{Deserialize, Serialize};

mod job;
pub(crate) use job::activity_summary_job;

const MAX_ROWS: usize = 128;
const MAX_BYTES: usize = 2 << 20;
const WINDOW: Duration = Duration::from_millis(250);
const INVALID: &str =
    "Expected Activity schema 1 with a session name and optional session_id and checkpoint";
const UNAVAILABLE: &str =
    "No verified current binding and indexed Activity journal for this selection";
const AMBIGUOUS: &str =
    "Cannot prove a unique session name. Supply the session_id from hgs ls --json";
const CHANGED: &str =
    "Activity source or checkpoint changed. Discard accumulated counts and restart";
const GAP: &str = "Activity retention gap. Discard accumulated counts and restart";
const PAUSED: &str = "Activity summary paused. Retry the same request";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: u32,
    name: String,
    session_id: Option<String>,
    checkpoint: Option<Checkpoint>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    after: i64,
    next: i64,
    through: i64,
    stamp: String,
}

impl Checkpoint {
    fn stamp(&self, source: &str) -> String {
        let data = json!([
            "activity-summary-v1",
            source,
            self.after,
            self.next,
            self.through
        ]);
        format!("{:x}", Sha256::digest(data.to_string()))
    }
}

#[derive(Deserialize, Serialize, PartialOrd, Ord, PartialEq, Eq)]
pub(super) enum Category {
    UserPromptSubmit,
    TurnStarted,
    AgentMessage,
    Stop,
    StopFailure,
    PreToolUse,
    PostToolUse,
    PostToolUseFailure,
    PermissionRequest,
    #[serde(other, rename = "other")]
    Other,
}

pub(super) enum Observation {
    Event(Category),
    Malformed,
    Oversize,
}

/// Decode only a fixed tag. Unknown kinds never become keys in the output.
pub(super) fn classify(bytes: &[u8]) -> Delivery {
    #[derive(Deserialize)]
    struct Header<'a> {
        #[serde(rename = "type", borrow)]
        kind: std::borrow::Cow<'a, str>,
    }
    if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
        return Delivery::Malformed;
    }
    let Ok(header) = serde_json::from_slice::<Header>(bytes) else {
        return Delivery::Malformed;
    };
    if header.kind.is_empty() {
        return Delivery::Malformed;
    }
    let tag = serde::de::value::StrDeserializer::<serde::de::value::Error>::new(&header.kind);
    Delivery::Summary(Category::deserialize(tag).unwrap_or(Category::Other))
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Counts {
    by_kind: BTreeMap<Category, u64>,
    rows: u64,
    malformed: u64,
    oversized: u64,
}

impl Counts {
    fn accept(&mut self, row: Observation) -> Ack {
        match row {
            Observation::Event(kind) => *self.by_kind.entry(kind).or_default() += 1,
            Observation::Malformed => self.malformed += 1,
            Observation::Oversize => self.oversized += 1,
        }
        self.rows += 1;
        Ack::Advance
    }

    fn output(&self) -> Value {
        json!({"schema":1,"scope":"retained_activity","rows":self.rows,"counts":self.by_kind,
            "malformed":self.malformed,"oversized":self.oversized,
            "partial":self.malformed > 0 || self.oversized > 0})
    }
}

fn exists(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(UNAVAILABLE.into()),
    }
}

// Do not scan the fleet or repair a missing label index. A requested UUID
// selects only its own slot or a verified matching first holder.
fn binding(request: &Request) -> Result<Value> {
    let name = &request.name;
    let provider = provider_binding::Provider::named(name);
    let first = labels::first_path(name);
    let selected = if let Some(id) = &request.session_id {
        let path = labels::id_path_for_label(name, id).ok_or(INVALID)?;
        exists(&path)?.then(|| id.clone())
    } else {
        let directory = provider.map_or_else(|| root().join("sessions"), |p| p.directory());
        let populated = exists(&directory)?
            && std::fs::read_dir(directory)
                .map_err(|_| UNAVAILABLE)?
                .next()
                .is_some();
        let ids = if populated {
            labels::listed_in(&root(), name).ok_or(AMBIGUOUS)?
        } else {
            Vec::new()
        };
        match ids.as_slice() {
            [] => None,
            [id] if !exists(&first)? => Some(id.clone()),
            _ => return Err(AMBIGUOUS.into()),
        }
    };
    let record = match (provider, selected.as_deref()) {
        (Some(p), Some(id)) => p.read_id(id),
        (Some(p), None) => p.read_label(name),
        (None, id) => {
            let path = match id {
                Some(id) => storage::id_record_path(id).ok_or(UNAVAILABLE)?,
                None => first,
            };
            let bytes = labels::read_file(&path, MAX_BYTES as u64)
                .map_err(|_| UNAVAILABLE)?
                .ok_or(UNAVAILABLE)?;
            storage::verify_metadata_at(&path, name, &bytes)
        }
    }
    .map_err(|_| UNAVAILABLE)?;
    if record["name"] != *name
        || record["rename_shadow"] == true
        || !string(&record, "archive_id").is_empty()
        || !session_id::canonical(string(&record, "session_id"))
        || request
            .session_id
            .as_ref()
            .is_some_and(|id| record["session_id"] != *id)
        || string(&record, "run_id").is_empty()
        || string(&record, "conversation_id").is_empty()
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(record)
}

fn source(reader: &Journal, record: &Value, prior: &Value) -> String {
    let key = json!([
        "activity-summary-v1",
        record["name"],
        record["session_id"],
        record["run_id"],
        record["layout"],
        record["backend"]
    ]);
    reader.scope(&key.to_string(), record, prior)
}

fn failure(error: ReadError) -> String {
    match error {
        ReadError::Paused => PAUSED,
        ReadError::Revoked => CHANGED,
        ReadError::Unavailable => UNAVAILABLE,
    }
    .into()
}

pub(crate) fn activity_summary(bytes: &[u8]) -> Result<Value> {
    local_sessions()?;
    if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
        return Err(INVALID.into());
    }
    let request: Request = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    validate(&request)?;
    report(request, Instant::now() + WINDOW)
}

fn validate(request: &Request) -> Result<()> {
    if request.schema != 1
        || request.name.is_empty()
        || request.name.len() > 512
        || request.name.chars().any(char::is_control)
    {
        return Err(INVALID.into());
    }
    Ok(())
}

fn report(request: Request, deadline: Instant) -> Result<Value> {
    let (counts, checkpoint) = read_page(&request, deadline)?;
    let mut output = counts.output();
    output["checkpoint"] = json!(checkpoint);
    Ok(output)
}

fn read_page(request: &Request, deadline: Instant) -> Result<(Counts, Option<Checkpoint>)> {
    let record = binding(request)?;
    if Instant::now() >= deadline {
        return Err(PAUSED.into());
    }
    let prior = earlier(&record).map_err(failure)?;
    let mut reader = Journal::indexed(&root(), deadline, &mut 0)
        .map_err(failure)?
        .ok_or(UNAVAILABLE)?;
    let scope = source(&reader, &record, &prior);
    let (after, expected, through) = match &request.checkpoint {
        None => (0, None, None),
        Some(c)
            if 0 < c.after
                && c.after < c.next
                && c.next <= c.through
                && c.stamp == c.stamp(&scope) =>
        {
            (c.after, Some(c.next), Some(c.through))
        }
        Some(_) => return Err(CHANGED.into()),
    };
    let mut grant = reader
        .grant(
            &record,
            prior,
            Purpose::Summary { through },
            Some(after),
            scope,
            false,
        )
        .map_err(failure)?;
    grant.expected = expected;
    let mut counts = Counts::default();
    let receipt = grant
        .dispatch_summary(MAX_ROWS, MAX_BYTES, |row| counts.accept(row))
        .map_err(failure)?;
    if receipt.gap {
        return Err(GAP.into());
    }
    if receipt.more && counts.rows == 0 {
        return Err(PAUSED.into());
    }
    let fresh = binding(request)?;
    grant.reader.check().map_err(failure)?;
    if source(grant.reader, &fresh, &earlier(&fresh).map_err(failure)?) != grant.scope {
        return Err(CHANGED.into());
    }
    let checkpoint = if receipt.more {
        let Purpose::Summary {
            through: Some(through),
        } = grant.purpose
        else {
            return Err(UNAVAILABLE.into());
        };
        let mut next = Checkpoint {
            after: grant.position.ok_or(UNAVAILABLE)?,
            next: grant.expected.ok_or(UNAVAILABLE)?,
            through,
            stamp: String::new(),
        };
        next.stamp = next.stamp(&grant.scope);
        Some(next)
    } else {
        None
    };
    Ok((counts, checkpoint))
}

#[cfg(all(test, unix))]
mod tests;
