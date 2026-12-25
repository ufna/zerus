//! An on-demand owner report. The host resolves the exact binding on every
//! call. A checkpoint correlates one retained window, never authorizes a read.
use super::*;
use serde::{Deserialize, Serialize};

mod job;
mod package;
pub(crate) use job::activity_summary_job;
use package::Projection;

const MAX_ROWS: usize = 128;
const MAX_BYTES: usize = 2 << 20;
const WINDOW: Duration = Duration::from_millis(250);
const YIELD: Duration = Duration::from_millis(20);
const BATCH_PAGES: u32 = 8;
const INVALID: &str = "Expected Activity schema 1 or 2 with a session name, optional session_id and checkpoint, and package_json only for schema 2";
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
    #[serde(default, deserialize_with = "present_value")]
    run_id: Option<String>,
    #[serde(default, deserialize_with = "present_value")]
    conversation_id: Option<String>,
    #[serde(default, deserialize_with = "present_value")]
    max_pages: Option<u32>,
    #[serde(default, rename = "package_json", deserialize_with = "parse_package")]
    package: Option<Projection>,
}

fn present_value<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

// Decode the original package string, including duplicate keys. An explicit
// null or malformed package must never fall back to a general summary.
fn parse_package<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<Projection>, D::Error> {
    let text = String::deserialize(input)?;
    Projection::parse(&text)
        .map(Some)
        .map_err(serde::de::Error::custom)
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
    PermissionResult,
    SubagentStart,
    SubagentStop,
    Interrupt,
    CompactFailure,
    ToolProgress,
    CommandExecution,
    #[serde(other, rename = "other")]
    Other,
}

impl Category {
    fn from_tag(tag: &str) -> Self {
        let tag = serde::de::value::StrDeserializer::<serde::de::value::Error>::new(tag);
        Self::deserialize(tag).unwrap_or(Self::Other)
    }

    fn legacy(self) -> Self {
        match self {
            Self::PermissionResult
            | Self::SubagentStart
            | Self::SubagentStop
            | Self::Interrupt
            | Self::CompactFailure
            | Self::ToolProgress
            | Self::CommandExecution => Self::Other,
            kind => kind,
        }
    }
}

pub(super) enum Observation {
    Event(Category),
    Excluded,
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
    Delivery::Summary(Category::from_tag(&header.kind).legacy())
}

/// Match the desktop's Stop normalization without constructing a message.
/// The indexed timeline already establishes ownership across Clear. An
/// earlier run in that timeline is valid, an inherited fork row is not.
pub(super) fn classify_package(bytes: &[u8]) -> Delivery {
    use serde_json::value::RawValue;
    use std::borrow::Cow;

    fn present<'de, D: serde::Deserializer<'de>>(input: D) -> std::result::Result<bool, D::Error> {
        serde::de::IgnoredAny::deserialize(input).map(|_| true)
    }

    #[derive(Deserialize)]
    struct Header<'a> {
        #[serde(rename = "type", borrow)]
        kind: Cow<'a, str>,
        #[serde(default, deserialize_with = "present")]
        inherited_from: bool,
        #[serde(borrow)]
        detail: Option<&'a RawValue>,
        #[serde(borrow)]
        attachments: Option<&'a RawValue>,
        #[serde(borrow)]
        voice: Option<&'a RawValue>,
        agent_id: Option<Cow<'a, str>>,
        source: Option<Cow<'a, str>>,
        origin: Option<Cow<'a, str>>,
    }
    if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
        return Delivery::Malformed;
    }
    let Ok(h) = serde_json::from_slice::<Header>(bytes) else {
        return Delivery::Malformed;
    };
    if h.inherited_from || h.kind == "Inherited" {
        return Delivery::Excluded;
    }
    if h.kind.is_empty() {
        return Delivery::Malformed;
    }
    if h.kind != "Stop" {
        return Delivery::Summary(Category::from_tag(&h.kind));
    }
    let detail = h
        .detail
        .is_some_and(|v| v.get().starts_with('"') && v.get().len() > 2);
    let attachments = h
        .attachments
        .and_then(|v| v.get().strip_prefix('['))
        .is_some_and(|rest| !rest.trim_start().starts_with(']'));
    let voice = h.source.as_deref() == Some("hgs_voice")
        && h.voice.is_some_and(|v| v.get().starts_with(['{', '[']));
    let assistant = (detail || attachments)
        && !voice
        && matches!(h.agent_id.as_deref(), None | Some("" | "main"))
        && !matches!(
            h.origin.as_deref(),
            Some("peer_message" | "subagent_report" | "task_notification")
        );
    Delivery::Summary(if assistant {
        Category::AgentMessage
    } else {
        Category::Stop
    })
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Counts {
    by_kind: BTreeMap<Category, u64>,
    rows: u64,
    malformed: u64,
    oversized: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    excluded: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl Counts {
    fn merge(&mut self, page: Counts) {
        self.rows += page.rows;
        self.malformed += page.malformed;
        self.oversized += page.oversized;
        self.excluded += page.excluded;
        for (kind, n) in page.by_kind {
            *self.by_kind.entry(kind).or_default() += n;
        }
    }

    fn accept(&mut self, row: Observation) -> Ack {
        match row {
            Observation::Event(kind) => *self.by_kind.entry(kind).or_default() += 1,
            Observation::Excluded => self.excluded += 1,
            Observation::Malformed => self.malformed += 1,
            Observation::Oversize => self.oversized += 1,
        }
        self.rows += 1;
        Ack::Advance
    }

    fn output(&self, digest: Option<&str>, package: Option<&Projection>) -> Value {
        let mut reply = json!({"schema":1,"scope":"retained_activity","rows":self.rows,
            "malformed":self.malformed,"oversized":self.oversized,
            "partial":self.malformed > 0 || self.oversized > 0});
        if let Some(digest) = digest {
            reply["schema"] = json!(2);
            reply["package_digest"] = json!(digest);
            reply["excluded"] = json!(self.excluded);
            if let Some(package) = package {
                package.render(self, &mut reply);
            }
        } else {
            reply["counts"] = json!(self.by_kind);
        }
        reply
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
    if request
        .run_id
        .as_ref()
        .is_some_and(|id| record["run_id"] != *id)
        || request
            .conversation_id
            .as_ref()
            .is_some_and(|id| record["conversation_id"] != *id)
    {
        return Err(CHANGED.into());
    }
    Ok(record)
}

fn source(reader: &Journal, record: &Value, prior: &Value, package: Option<&Projection>) -> String {
    let mut key = json!([
        "activity-summary-v1",
        record["name"],
        record["session_id"],
        record["run_id"],
        record["layout"],
        record["backend"]
    ]);
    if let Some(package) = package {
        key = json!(["activity-package-v2", package.digest(), key]);
    }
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

fn parse_request(bytes: &[u8]) -> Result<Request> {
    local_sessions()?;
    if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
        return Err(INVALID.into());
    }
    let request: Request = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    validate(&request)?;
    Ok(request)
}

pub(crate) fn activity_summary(bytes: &[u8]) -> crate::cli::Result<Value> {
    let request = parse_request(bytes).map_err(|e| crate::cli::Error::new(1, e))?;
    let budget = WINDOW * request.max_pages.unwrap_or(1);
    let package = request.schema == 2;
    report(request, Instant::now() + budget).map_err(|e| {
        // Only a transient refusal permits retrying a retained prefix.
        // Keep v1 exit codes and avoid parsing stderr in the desktop.
        let code = if package && e == PAUSED { 75 } else { 1 };
        crate::cli::Error::new(code, e)
    })
}

fn validate(request: &Request) -> Result<()> {
    let pins = match (&request.run_id, &request.conversation_id) {
        (None, None) => true,
        (Some(run), Some(conversation)) if request.schema == 2 && request.session_id.is_some() => {
            [run, conversation]
                .iter()
                .all(|v| !v.is_empty() && v.len() <= 1024 && !v.chars().any(char::is_control))
        }
        _ => false,
    };
    if !matches!(
        (request.schema, request.package.is_some()),
        (1, false) | (2, true)
    ) || request.name.is_empty()
        || request.name.len() > 512
        || request.name.chars().any(char::is_control)
        || !pins
        || request
            .max_pages
            .is_some_and(|n| request.schema != 2 || !(1..=BATCH_PAGES).contains(&n))
    {
        return Err(INVALID.into());
    }
    Ok(())
}

fn report(mut request: Request, deadline: Instant) -> Result<Value> {
    let mut counts = Counts::default();
    for index in 0..request.max_pages.unwrap_or(1) {
        if index > 0 {
            if Instant::now() + YIELD >= deadline {
                break;
            }
            std::thread::sleep(YIELD);
        }
        // A busy reader can return its verified prefix. Errors that invalidate
        // the source must discard the entire batch, even on the last page.
        match read_page(&request, deadline.min(Instant::now() + WINDOW)) {
            Err(error) if index > 0 && error == PAUSED => break,
            Err(error) => return Err(error),
            Ok((page, next)) => {
                counts.merge(page);
                request.checkpoint = next;
                if request.checkpoint.is_none() {
                    break;
                }
            }
        }
    }
    let package = request.package.as_ref();
    let mut output = counts.output(package.map(Projection::digest), package);
    output["checkpoint"] = json!(request.checkpoint);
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
    let package = request.package.as_ref();
    let scope = source(&reader, &record, &prior, package);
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
            Purpose::Summary {
                through,
                package: package.is_some(),
            },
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
    if source(
        grant.reader,
        &fresh,
        &earlier(&fresh).map_err(failure)?,
        package,
    ) != grant.scope
    {
        return Err(CHANGED.into());
    }
    let checkpoint = if receipt.more {
        let Purpose::Summary {
            through: Some(through),
            ..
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
