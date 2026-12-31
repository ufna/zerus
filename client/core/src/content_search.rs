//! Qt's public-content `hgs search` read. Only a bounded reply crosses the
//! computer boundary; the client never reads provider transcripts itself.
use crate::actions::{Exit, Invocation};
use crate::fleet::valid_alias;
use crate::reads::{Read, ReadError};
use crate::run::{run_cancellable, Stopped};
use crate::ComputerId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub const MAX_HITS: usize = 100;
pub const MAX_REPLY: usize = 8 << 20;
pub const INVALID: &str = "Invalid search response; update hgs on this machine.";
const MARKER: &str = "hgs [@host] search --query";
const INDEX_MARKER: &str = "content-search-query-v1";

/// Display-only data. Never forward a neighbour's event, native handles,
/// attachment metadata or actions from a remote host to the renderer.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ContextRow {
    mine: bool,
    at: f64,
    text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Context {
    before: Vec<ContextRow>,
    after: Vec<ContextRow>,
}

fn read_context<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Context>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    // Discard a malformed optional preview without hiding the match.
    if ["before", "after"]
        .iter()
        .any(|side| value[*side].as_array().is_none_or(|rows| rows.len() > 2))
    {
        return Ok(None);
    }
    Ok(serde_json::from_value::<Context>(value)
        .ok()
        .filter(|context| {
            !(context.before.is_empty() && context.after.is_empty())
                && context.before.iter().chain(&context.after).all(|row| {
                    (0.0..=8.64e12).contains(&row.at)
                        && !row.text.trim().is_empty()
                        && row.text.chars().count() <= 1025
                })
        }))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Hit {
    pub name: String,
    #[serde(default, deserialize_with = "empty_string")]
    pub run_id: String,
    #[serde(default, deserialize_with = "empty_string")]
    pub conversation_id: String,
    #[serde(default, deserialize_with = "empty_string")]
    pub archive_id: String,
    pub message_id: String,
    pub at: f64,
    pub role: String,
    #[serde(default)]
    pub category: String,
    pub snippet: String,
    pub event: Value,
    #[serde(
        default,
        deserialize_with = "read_context",
        skip_serializing_if = "Option::is_none"
    )]
    pub context: Option<Context>,
    #[serde(default)]
    pub content_truncated: bool,
    #[serde(default)]
    pub session: Option<Value>,
    /// Shared project placement of an archive, resolved by the app's pump.
    #[serde(default)]
    pub group: String,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchNotice {
    IndexUnavailable,
    Indexing,
    AtCapacity,
    Partial,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Reply {
    pub query: String,
    pub results: Vec<Hit>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub unavailable_sessions: u64,
    #[serde(default)]
    pub contents_unavailable: bool,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub search_notice: Option<SearchNotice>,
}
fn empty_string<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}
fn invalid() -> ReadError {
    ReadError::Invalid {
        message: INVALID.into(),
    }
}
fn printable(text: &str, max: usize) -> bool {
    text.chars().count() <= max && !text.chars().any(char::is_control)
}
pub fn invocation(computer: &ComputerId, query: &str) -> Result<Invocation, ReadError> {
    if query.trim() != query
        || query.chars().count() < 2
        || !printable(query, 256)
        || computer.alias().is_some_and(|alias| !valid_alias(alias))
    {
        return Err(ReadError::BadRequest {
            message: "Search requires 2..256 printable characters and a valid computer.".into(),
        });
    }
    let mut args: Vec<String> = computer
        .alias()
        .map(|alias| format!("@{alias}"))
        .into_iter()
        .collect();
    args.extend(["search", "--query", query, "--limit", "100"].map(str::to_owned));
    Ok(Invocation {
        args,
        stdin: None,
        timeout: Duration::from_secs(if computer.is_local() { 12 } else { 20 }),
        request_id: None,
    })
}
pub fn decode(query: &str, value: Value) -> Result<Reply, ReadError> {
    let mut reply = decode_results(query, value)?;
    // Source and sequence are used only during the merge. Sanitize both
    // indexed and legacy events before any reply can reach the renderer.
    for hit in &mut reply.results {
        // A preview is public message text, never a source of attachment,
        // permission or terminal actions from a peer-provided event.
        let event = &hit.event;
        hit.event = serde_json::json!({ "type": if hit.role == "user" { "UserPromptSubmit" } else { "AgentMessage" },
            "detail": event["detail"], "at": hit.at, "message_id": hit.message_id,
            "content_truncated": hit.content_truncated });
    }
    Ok(reply)
}

fn decode_results(query: &str, value: Value) -> Result<Reply, ReadError> {
    let Some(abi) = value.get("abi") else {
        return decode_channel(query, value);
    };
    if abi != INDEX_MARKER
        || !matches!(
            value["index_coverage"]["state"].as_str(),
            Some("ready" | "cold" | "indexing" | "partial" | "unavailable")
        )
    {
        return Err(invalid());
    }
    let has_cursor = match &value["next_cursor"] {
        Value::Null => false,
        Value::String(cursor) if !cursor.is_empty() && printable(cursor, 1024) => true,
        _ => return Err(invalid()),
    };
    let coverage = &value["index_coverage"];
    let value_coverage_incomplete = coverage["state"] != "ready";
    // A drained live catalog still reports "indexing" when it relies on
    // fresh fallback. Do not promise more background progress in that case.
    let pending = value["catalog"]["pending_paths"].as_u64();
    let notice = if coverage["state"] == "unavailable" {
        SearchNotice::IndexUnavailable
    } else if value["catalog"]["replay_pending"] == true {
        SearchNotice::Indexing
    } else if coverage["evicted"] == true {
        SearchNotice::AtCapacity
    } else if coverage["state"] == "cold"
        || pending.is_some_and(|count| count > 0)
        || (coverage["state"] == "indexing" && pending.is_none())
        || value["catalog"]["decoder_pending"] == true
    {
        SearchNotice::Indexing
    } else {
        SearchNotice::Partial
    };
    let incomplete = value_coverage_incomplete || has_cursor;
    let fallback = value.get("fallback").cloned().ok_or_else(invalid)?;
    let mut reply = decode_channel(query, value)?;
    reply.truncated |= incomplete;
    let mut complete_fallback = false;
    if !fallback.is_null() {
        let discovered = fallback["discovery"]["complete"] == true;
        let fallback = decode_channel(query, fallback)?;
        complete_fallback = discovered
            && !fallback.truncated
            && fallback.unavailable_sessions == 0
            && !fallback.contents_unavailable;
        if complete_fallback && !reply.contents_unavailable && reply.unavailable_sessions == 0 {
            reply.truncated = has_cursor;
        }
        reply.truncated |= fallback.truncated;
        reply.unavailable_sessions = reply
            .unavailable_sessions
            .saturating_add(fallback.unavailable_sessions);
        reply.contents_unavailable |= fallback.contents_unavailable;
        let primary = std::mem::replace(&mut reply.results, fallback.results);
        for hit in primary {
            if let Some(fresh) = reply.results.iter_mut().find(|row| same_hit(row, &hit)) {
                if fresh.context.is_none()
                    && fresh.role == hit.role
                    && fresh.at == hit.at
                    && fresh.event["source"] == hit.event["source"]
                    && fresh.event["detail"] == hit.event["detail"]
                {
                    fresh.context = hit.context;
                }
            } else {
                reply.results.push(hit);
            }
        }
        reply.results.sort_by(|a, b| {
            b.at.total_cmp(&a.at)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.message_id.cmp(&b.message_id))
        });
    }
    remove_journal_echoes(&mut reply.results);
    if reply.results.len() > MAX_HITS {
        reply.results.truncate(MAX_HITS);
        reply.truncated = true;
    }
    reply.contents_unavailable |= value_coverage_incomplete && !complete_fallback;
    if reply.contents_unavailable || reply.unavailable_sessions > 0 {
        reply.search_notice = Some(notice);
    }
    Ok(reply)
}

// Transcript and Activity receipts for one public turn have different IDs.
// Only compare complete messages across those two sources on this bounded
// page. Keep all distinct native turns, including consecutive identical text.
fn remove_journal_echoes(results: &mut Vec<Hit>) {
    let mut keep = vec![true; results.len()];
    let mut paired = vec![false; results.len()];
    for (i, hit) in results.iter().enumerate() {
        if hit.event["source"] != "journal"
            || hit.content_truncated
            || !matches!(hit.role.as_str(), "user" | "assistant")
            || hit.at <= 0.0
            || hit.run_id.is_empty()
            || hit.conversation_id.is_empty()
        {
            continue;
        }
        let nearest = results
            .iter()
            .enumerate()
            .filter(|(j, other)| {
                !paired[*j]
                    && other.name == hit.name
                    && other.run_id == hit.run_id
                    && other.conversation_id == hit.conversation_id
                    && other.archive_id == hit.archive_id
                    && other.role == hit.role
                    && !other.content_truncated
                    && other.at > 0.0
                    && (other.at - hit.at).abs() <= 3.0
                    && other.event["source"]
                        .as_str()
                        .is_some_and(|s| s.ends_with("_transcript"))
                    && other.event["detail"] == hit.event["detail"]
            })
            .min_by(|(_, a), (_, b)| (a.at - hit.at).abs().total_cmp(&(b.at - hit.at).abs()));
        if let Some((j, _)) = nearest {
            paired[j] = true;
            keep[i] = false;
        }
    }
    let mut flags = keep.into_iter();
    results.retain(|_| flags.next().unwrap_or(true));
}

fn same_hit(a: &Hit, b: &Hit) -> bool {
    a.run_id == b.run_id
        && a.conversation_id == b.conversation_id
        && a.archive_id == b.archive_id
        && (a.message_id == b.message_id
            // A legacy hook and its indexed receipt use different display
            // IDs. The exact journal sequence distinguishes adjacent tool events.
            || (a.name == b.name && !a.run_id.is_empty() && !a.conversation_id.is_empty()
                && a.role == b.role && a.at == b.at
                && a.event["source"] == "journal" && b.event["source"] == "journal"
                && a.event["seq"].as_u64().is_some_and(|seq| seq > 0 && b.event["seq"] == seq)))
}

fn decode_channel(query: &str, value: Value) -> Result<Reply, ReadError> {
    let mut reply: Reply = serde_json::from_value(value).map_err(|_| invalid())?;
    if reply.query != query || reply.results.len() > MAX_HITS {
        return Err(invalid());
    }
    for hit in &mut reply.results {
        if hit.name.is_empty()
            || !printable(&hit.name, 1024)
            || !printable(&hit.run_id, 1024)
            || !printable(&hit.conversation_id, 1024)
            || !printable(&hit.archive_id, 256)
            || hit.message_id.is_empty()
            || !printable(&hit.message_id, 1024)
            || !hit.at.is_finite()
            || !["user", "assistant", "tool", "event"].contains(&hit.role.as_str())
            || hit.snippet.chars().count() > 1024
            || !hit.event.is_object()
            || hit.event["detail"]
                .as_str()
                .is_none_or(|text| text.chars().count() > 32_002)
        {
            return Err(invalid());
        }
        if hit.category.is_empty() {
            let text = hit.event["detail"].as_str().unwrap_or("").trim_start();
            hit.category = match hit.role.as_str() {
                "user"
                    if [
                        "<zerus-message",
                        "<teammate-message",
                        "<agent-message",
                        "<task-notification>",
                    ]
                    .iter()
                    .any(|tag| text.starts_with(tag)) =>
                {
                    "peer"
                }
                "user" if !hit.content_truncated => "mine",
                "assistant" => "reply",
                _ => match hit.event["type"].as_str() {
                    Some("PreToolUse") => "tool",
                    Some("PostToolUse" | "PostToolUseFailure") => "output",
                    _ => "unknown",
                },
            }
            .into();
        }
        if !CATEGORIES.contains(&hit.category.as_str()) {
            return Err(invalid());
        }
        if hit.archive_id.is_empty() {
            if hit
                .session
                .as_ref()
                .is_some_and(|row| row["state"] == "archived")
            {
                return Err(invalid());
            }
            hit.session = None;
        } else {
            let Some(session) = hit.session.as_ref() else {
                return Err(invalid());
            };
            if session["name"] != hit.name
                || session["run_id"].as_str().unwrap_or("") != hit.run_id
                || session["conversation_id"].as_str().unwrap_or("") != hit.conversation_id
                || session["archive_id"] != hit.archive_id
                || session["state"] != "archived"
            {
                return Err(invalid());
            }
            let field = |key: &str| {
                session[key]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(4096)
                    .collect::<String>()
            };
            let project = field("project");
            let tag = field("tag");
            let agent = session["cmd"]
                .as_str()
                .or_else(|| session["agent"].as_str())
                .unwrap_or("");
            let title = if tag.is_empty() {
                project
            } else {
                format!("{project} / {tag}")
            };
            // A scope is an identity: oversized values become unknown, never
            // another profile or folder obtained by truncating a common prefix.
            let scope = |key: &str, max| {
                session[key]
                    .as_str()
                    .filter(|v| v.chars().count() <= max)
                    .unwrap_or("")
            };
            let bad_binding = [("account_id", 4096), ("account_home", 16 << 10)]
                .iter()
                .any(|(key, max)| {
                    session.get(key).is_some_and(|v| {
                        !v.is_null() && v.as_str().is_none_or(|s| s.chars().count() > *max)
                    })
                });
            hit.session = Some(serde_json::json!({ "name": hit.name, "run_id": hit.run_id,
                "conversation_id": hit.conversation_id, "archive_id": hit.archive_id,
                "title": if title.is_empty() { hit.name.clone() } else { title },
                "agent": agent.chars().take(128).collect::<String>(), "state":"archived", "status":"ended", "caption":"Archived",
                "tracked": true, "resumable": session["resumable"] == true, "cwd": field("cwd"),
                "cwd_canonical":scope("cwd_canonical", 16 << 10), "git_root":scope("git_root", 16 << 10),
                "account_provider":agent.chars().take(128).collect::<String>(),
                "account_id":if bad_binding { "" } else { scope("account_id",4096) }, "account_home":if bad_binding { "" } else { scope("account_home",16 << 10) },
                "account_binding_reported":!bad_binding && (session.get("account_id").is_some_and(Value::is_string) || session.get("account_home").is_some_and(Value::is_string)),
                "archived_at": session["archived_at"].as_f64().filter(|at| at.is_finite()).unwrap_or(0.0) }));
        }
    }
    Ok(reply)
}
const SCOPE_MARKER: &str = "content-search-scope-v1";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub filter: String,
    pub target: Option<Target>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub name: String,
    pub run_id: String,
    pub conversation_id: String,
    pub archive_id: String,
}
const CATEGORIES: [&str; 7] = ["mine", "reply", "tool", "output", "peer", "log", "unknown"];

impl Scope {
    fn encode(&self) -> Result<String, ReadError> {
        if !(CATEGORIES.contains(&self.filter.as_str())
            || matches!(self.filter.as_str(), "chat" | "all"))
            || self.target.as_ref().is_some_and(|t| {
                t.name.trim().is_empty()
                    || [&t.name, &t.run_id, &t.conversation_id, &t.archive_id]
                        .iter()
                        .any(|id| !printable(id, 1024))
            })
        {
            return Err(invalid());
        }
        let value = serde_json::to_string(self).map_err(|_| invalid())?;
        if value.len() > 4096 {
            return Err(invalid());
        }
        Ok(value)
    }

    fn accepts(&self, hit: &Hit) -> bool {
        self.target.as_ref().is_none_or(|t| {
            hit.name == t.name
                && hit.run_id == t.run_id
                && hit.conversation_id == t.conversation_id
                && hit.archive_id == t.archive_id
        }) && (self.filter == "all"
            || hit.category == self.filter
            || (self.filter == "chat" && matches!(hit.category.as_str(), "mine" | "reply")))
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct IndexStatus {
    pub progress: Progress,
    pub coverage: Coverage,
    pub catalog: Catalog,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Progress {
    pub state: String,
    pub started: Option<f64>,
    pub elapsed_seconds: Option<u64>,
    pub remaining_bytes: Option<u64>,
    pub pass_seconds: u64,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Coverage {
    pub messages: u64,
    pub unavailable_sources: u64,
    pub partial_sources: Option<u64>,
    pub missing_sources: Option<u64>,
    pub evicted: bool,
    pub used_bytes: u64,
    pub file_cap_bytes: u64,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Catalog {
    pub pending_paths: u64,
    pub queued_paths: u64,
    pub discovery: String,
    pub decoder_pending: bool,
    pub replay_pending: bool,
    pub fts_migration_pending: bool,
    pub unsupported_native: bool,
}

fn execute(
    hgs: &Path,
    inv: &Invocation,
    cap: usize,
    cancel: &AtomicBool,
) -> Result<Exit, ReadError> {
    run_cancellable(hgs, inv, &[], cap, cancel).map_err(|error| match error {
        Stopped::Cancelled => ReadError::Superseded,
        Stopped::TooLarge(error) => ReadError::TooLarge { limit: error.cap },
    })
}

struct Capabilities {
    indexed: bool,
    scoped: bool,
    progressive: bool,
    context: bool,
}

// Older hgs builds can interpret an unknown verb as a launch.
fn capabilities(
    hgs: &Path,
    request: &Invocation,
    computer: &ComputerId,
    cancel: &AtomicBool,
) -> Result<Capabilities, ReadError> {
    let mut help = request.clone();
    help.args.truncate(usize::from(!computer.is_local()));
    help.args.push("--help".into());
    match execute(hgs, &help, 128 << 10, cancel)? {
        Exit::Code {
            code: 0, stdout, ..
        } if String::from_utf8_lossy(&stdout).contains(MARKER) => {
            let text = String::from_utf8_lossy(&stdout);
            Ok(Capabilities {
                indexed: text.contains(INDEX_MARKER),
                scoped: text.contains(SCOPE_MARKER),
                progressive: text.contains("content-search-progressive-v1"),
                context: text.contains("content-search-context-v1"),
            })
        }
        Exit::Code { code: 0, .. } => Err(ReadError::Unsupported),
        exit => {
            crate::reads::decode(&Read::Recovery, exit)?;
            Err(ReadError::Unsupported)
        }
    }
}

pub fn index_status(
    hgs: &Path,
    computer: &ComputerId,
    resume: bool,
) -> Result<IndexStatus, ReadError> {
    let cancel = AtomicBool::new(false);
    let mut request = invocation(computer, "index")?;
    if !capabilities(hgs, &request, computer, &cancel)?.scoped {
        return Err(ReadError::Unsupported);
    }
    request.args.truncate(usize::from(!computer.is_local()) + 1);
    request.args.push(
        if resume {
            "--index-resume"
        } else {
            "--index-status"
        }
        .into(),
    );
    let value = crate::reads::decode(&Read::Recovery, execute(hgs, &request, 32 << 10, &cancel)?)?;
    if value["abi"] != "content-search-index-v1" {
        return Err(invalid());
    }
    let status: IndexStatus = serde_json::from_value(value).map_err(|_| invalid())?;
    if !matches!(
        status.progress.state.as_str(),
        "cold" | "starting" | "running" | "paused" | "complete" | "unavailable"
    ) || !matches!(
        status.catalog.discovery.as_str(),
        "" | "complete" | "incomplete" | "pending" | "stale"
    ) || status.catalog.pending_paths > status.catalog.queued_paths
    {
        return Err(invalid());
    }
    Ok(status)
}

pub fn read(
    hgs: &Path,
    computer: &ComputerId,
    query: &str,
    cancel: &AtomicBool,
) -> Result<Reply, ReadError> {
    read_scoped(hgs, computer, query, cancel, None)
}
pub fn read_scoped(
    hgs: &Path,
    computer: &ComputerId,
    query: &str,
    cancel: &AtomicBool,
    scope: Option<&Scope>,
) -> Result<Reply, ReadError> {
    read_progressive(hgs, computer, query, cancel, scope, None)
}

/// Keep one cancellation permit and one verified scope across both reads.
/// Older peers still return the combined reply in a single request.
pub fn read_progressive(
    hgs: &Path,
    computer: &ComputerId,
    query: &str,
    cancel: &AtomicBool,
    scope: Option<&Scope>,
    mut preview: Option<&mut dyn FnMut(Reply)>,
) -> Result<Reply, ReadError> {
    let mut request = invocation(computer, query)?;
    let encoded = scope.map(Scope::encode).transpose()?;
    let Capabilities {
        indexed,
        scoped,
        progressive,
        context,
    } = capabilities(hgs, &request, computer, cancel)?;
    if indexed {
        request
            .args
            .insert(usize::from(!computer.is_local()) + 1, "--indexed".into());
    }
    if let Some(value) = encoded {
        if scoped {
            request.args.extend(["--scope".into(), value]);
        } else if scope.is_some_and(|s| s.target.is_some()) {
            return Err(ReadError::Unsupported);
        }
    }
    if context {
        request.args.push("--context".into());
    }
    let staged = indexed && scoped && progressive && preview.is_some();
    if staged {
        request.args.push("--index-preview".into());
    }
    let mut value =
        crate::reads::decode(&Read::Recovery, execute(hgs, &request, MAX_REPLY, cancel)?)?;
    if staged && value["supplement"] == true {
        let mut first = decode(query, value.clone())?;
        if let Some(scope) = scope {
            first.results.retain(|hit| scope.accepts(hit));
        }
        if !first.results.is_empty() && !cancel.load(std::sync::atomic::Ordering::Relaxed) {
            if let Some(send) = preview.as_mut() {
                send(first);
            }
        }
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(ReadError::Superseded);
        }
        request.args.pop();
        request.args.push("--index-supplement".into());
        value["fallback"] =
            crate::reads::decode(&Read::Recovery, execute(hgs, &request, MAX_REPLY, cancel)?)?;
    }
    let mut reply = decode(query, value)?;
    if let Some(scope) = scope {
        if !scoped && scope.filter != "all" {
            reply.truncated = true;
            reply.contents_unavailable = true;
            reply.search_notice = Some(SearchNotice::Partial);
        }
        reply.results.retain(|hit| scope.accepts(hit));
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn hit() -> Value {
        json!({"name":"claude/demo/sample","run_id":"run-one","conversation_id":"conversation-one","archive_id":"","message_id":"m1","at":10,"role":"assistant","snippet":"needle","event":{"type":"AgentMessage","detail":"needle","attachments":[{"unsafe":"ignored"}]}})
    }
    #[test]
    fn neighbours_are_optional_bounded_text_only_and_stay_with_the_exact_hit() {
        let mut old = hit();
        old["context"] = json!({"before":[{"mine":true,"at":2,"text":"question","action":"private"}],"after":[]});
        let reply = decode(
            "needle",
            indexed(
                vec![old.clone()],
                json!({"query":"needle","results":[hit()]}),
            ),
        )
        .unwrap();
        assert_eq!(
            json!(reply.results[0].context),
            json!({"before":[{"mine":true,"at":2.0,"text":"question"}],"after":[]})
        );
        let mut revised = hit();
        revised["event"]["detail"] = json!("edited needle");
        let reply = decode(
            "needle",
            indexed(
                vec![old.clone()],
                json!({"query":"needle","results":[revised]}),
            ),
        )
        .unwrap();
        assert!(reply.results[0].context.is_none());
        for bad in [
            json!([{"mine":false,"at":2,"text":"x".repeat(1026)}]),
            json!([{}, {}, {}]),
            json!([{"type":"PreToolUse","detail":"tool"}]),
        ] {
            old["context"]["after"] = bad;
            let reply = decode("needle", indexed(vec![old.clone()], Value::Null)).unwrap();
            assert!(reply.results[0].context.is_none());
        }
    }
    #[test]
    fn exact_qt_argv_and_timeouts_validate_before_a_child_can_start() {
        assert_eq!(
            invocation(&ComputerId::local(), "--literal query")
                .unwrap()
                .args,
            ["search", "--query", "--literal query", "--limit", "100"]
        );
        let peer = invocation(&ComputerId::from("studio"), "needle").unwrap();
        assert_eq!(peer.args[0], "@studio");
        assert_eq!(peer.timeout, Duration::from_secs(20));
        for query in ["a", " padded", "bad\ntext", &"x".repeat(257)] {
            assert!(invocation(&ComputerId::local(), query).is_err());
        }
        assert!(invocation(&ComputerId::from("-bad"), "needle").is_err());
    }
    #[test]
    fn a_reply_keeps_public_excerpts_and_requires_exact_query_and_archive_identity() {
        let good =
            json!({"query":"needle","results":[hit()],"truncated":true,"unavailable_sessions":2});
        let reply = decode("needle", good.clone()).unwrap();
        assert!(reply.truncated);
        assert_eq!(reply.unavailable_sessions, 2);
        assert!(reply.results[0].event.get("attachments").is_none());
        assert!(decode("other", good.clone()).is_err());
        let mut wrong = good;
        wrong["results"][0]["archive_id"] = json!("archive-one");
        assert!(decode("needle", wrong).is_err());
    }
    #[test]
    fn oversized_pages_and_unbounded_event_text_are_rejected() {
        assert!(decode(
            "needle",
            json!({"query":"needle","results":vec![hit();101]})
        )
        .is_err());
        let mut item = hit();
        item["event"]["detail"] = json!("x".repeat(32_003));
        assert!(decode("needle", json!({"query":"needle","results":[item]})).is_err());
    }
    #[test]
    fn legacy_null_run_and_conversation_ids_follow_qt_without_losing_archive_identity() {
        let mut legacy = hit();
        legacy["run_id"] = Value::Null;
        legacy["conversation_id"] = Value::Null;
        let reply = decode(
            "needle",
            json!({"query":"needle","results":[legacy.clone()]}),
        )
        .unwrap();
        assert!(reply.results[0].run_id.is_empty());
        assert!(reply.results[0].conversation_id.is_empty());
        legacy["session"] = json!({"state":"archived","archive_id":"archive-one"});
        assert!(decode("needle", json!({"query":"needle","results":[legacy]})).is_err());
    }
    fn indexed(results: Vec<Value>, fallback: Value) -> Value {
        json!({"abi":INDEX_MARKER,"query":"needle","results":results,
            "next_cursor":null,"index_coverage":{"state":"indexing"},"fallback":fallback})
    }
    #[test]
    fn a_complete_fresh_fallback_does_not_mean_contents_are_unavailable() {
        let reply = decode(
            "needle",
            indexed(
                Vec::new(),
                json!({"query":"needle",
            "results":[], "truncated":false, "unavailable_sessions":0,
            "discovery":{"complete":true}}),
            ),
        )
        .unwrap();
        assert!(!reply.contents_unavailable);
        assert_eq!(reply.search_notice, None);
        assert!(!reply.truncated);
        let reply = decode(
            "needle",
            indexed(
                Vec::new(),
                json!({"query":"needle",
            "results":[], "truncated":true, "unavailable_sessions":0,
            "discovery":{"complete":false}}),
            ),
        )
        .unwrap();
        assert!(reply.contents_unavailable);
        assert_eq!(reply.search_notice, Some(SearchNotice::Indexing));
    }
    #[test]
    fn coverage_explains_the_gap_without_trusting_peer_display_text() {
        let mut live = indexed(Vec::new(), Value::Null);
        live["catalog"] = json!({"pending_paths":0,"fallback_sources":10});
        assert_eq!(
            decode("needle", live).unwrap().search_notice,
            Some(SearchNotice::Partial)
        );
        for (state, evicted, replay, notice) in [
            ("unavailable", false, false, SearchNotice::IndexUnavailable),
            ("partial", true, true, SearchNotice::Indexing),
            ("partial", true, false, SearchNotice::AtCapacity),
            ("partial", false, false, SearchNotice::Partial),
        ] {
            let mut value = indexed(Vec::new(), Value::Null);
            value["index_coverage"] = json!({"state":state,"evicted":evicted});
            value["catalog"] = json!({"replay_pending":replay});
            value["search_notice"] = json!("untrusted");
            assert_eq!(decode("needle", value).unwrap().search_notice, Some(notice));
        }
    }
    #[test]
    fn indexed_channels_are_validated_independently_and_keep_one_bounded_sorted_page() {
        let mut primary = Vec::new();
        let mut legacy = Vec::new();
        for i in 0..100 {
            let mut item = hit();
            item["message_id"] = json!(format!("m{i}"));
            item["at"] = json!(i);
            item["event"]["detail"] = json!(format!("needle {i}"));
            primary.push(item.clone());
            item["message_id"] = json!(format!("m{}", i + 100));
            item["at"] = json!(i + 100);
            item["event"]["detail"] = json!(format!("needle {}", i + 100));
            legacy.push(item);
        }
        let reply = decode(
            "needle",
            indexed(primary, json!({"query":"needle","results":legacy})),
        )
        .unwrap();
        assert_eq!(reply.results.len(), 100);
        assert_eq!(reply.results[0].at, 199.0);
        assert_eq!(reply.results[99].at, 100.0);
        assert!(reply.truncated);
        assert!(reply.contents_unavailable);
        let old = hit();
        let mut fresh = hit();
        fresh["event"]["detail"] = json!("needle fresh public message");
        let preferred = decode(
            "needle",
            indexed(vec![old], json!({"query":"needle","results":[fresh]})),
        )
        .unwrap();
        assert_eq!(preferred.results.len(), 1);
        assert_eq!(
            preferred.results[0].event["detail"],
            "needle fresh public message"
        );
        assert!(decode("needle", indexed(vec![hit(); 101], Value::Null)).is_err());
        assert!(decode(
            "needle",
            indexed(vec![], json!({"query":"needle","results":vec![hit();101]}))
        )
        .is_err());
    }
    #[test]
    fn exact_journal_sequence_merges_the_same_hook_but_keeps_adjacent_tool_events() {
        let mut fresh = hit();
        fresh["event"]["source"] = json!("journal");
        fresh["role"] = json!("tool");
        fresh["event"]["seq"] = json!(17);
        let mut cached = fresh.clone();
        cached["message_id"] = json!("indexed-17");
        let mut next = cached.clone();
        next["message_id"] = json!("indexed-18");
        next["event"]["seq"] = json!(18);
        let reply = decode(
            "needle",
            indexed(
                vec![cached, next],
                json!({"query":"needle","results":[fresh]}),
            ),
        )
        .unwrap();
        assert_eq!(reply.results.len(), 2);
        assert!(reply
            .results
            .iter()
            .all(|hit| hit.message_id != "indexed-17"
                && hit.event.get("seq").is_none()
                && hit.event.get("source").is_none()
                && hit.event.get("attachments").is_none()));
    }

    #[test]
    fn one_activity_echo_never_swallows_a_repeated_transcript_turn() {
        let mut transcript = hit();
        transcript["event"]["source"] = json!("codex_transcript");
        let mut journal = transcript.clone();
        journal["event"]["source"] = json!("journal");
        journal["message_id"] = json!("journal-one");
        journal["at"] = json!(10.07);
        let mut repeated = transcript.clone();
        repeated["message_id"] = json!("m2");
        repeated["at"] = json!(11.0);
        let merged = indexed(
            vec![journal.clone(), repeated.clone()],
            json!({"query":"needle","results":[transcript.clone()]}),
        );
        let reply = decode("needle", merged).unwrap();
        assert_eq!(
            reply
                .results
                .iter()
                .map(|h| h.message_id.as_str())
                .collect::<Vec<_>>(),
            ["m2", "m1"]
        );
        let mut another = journal.clone();
        another["message_id"] = json!("journal-two");
        let primary = indexed(
            vec![journal.clone(), another, transcript.clone()],
            Value::Null,
        );
        assert_eq!(decode("needle", primary).unwrap().results.len(), 2);
        let primary = indexed(vec![journal.clone(), transcript.clone()], Value::Null);
        let reply = decode("needle", primary).unwrap();
        assert_eq!(reply.results.len(), 1);
        assert_eq!(reply.results[0].message_id, "m1");
        for (field, value) in [
            ("run_id", json!("another")),
            ("conversation_id", json!("different")),
            ("at", json!(15)),
            ("content_truncated", json!(true)),
            ("role", json!("user")),
        ] {
            let mut distinct = journal.clone();
            distinct[field] = value;
            let response = indexed(vec![distinct, transcript.clone()], Value::Null);
            assert_eq!(
                decode("needle", response).unwrap().results.len(),
                2,
                "{field}"
            );
        }
    }

    #[test]
    fn indexed_abi_coverage_cursor_and_fallback_query_are_checked() {
        let good = indexed(vec![hit()], Value::Null);
        for (key, bad) in [
            ("abi", json!("unknown")),
            ("index_coverage", json!({"state":"invented"})),
            ("next_cursor", json!("x".repeat(1025))),
            ("fallback", json!({"query":"different","results":[]})),
        ] {
            let mut value = good.clone();
            value[key] = bad;
            assert!(decode("needle", value).is_err(), "{key}");
        }
        let mut event = hit();
        event["role"] = json!("event");
        assert_eq!(
            decode("needle", indexed(vec![event], Value::Null))
                .unwrap()
                .results[0]
                .role,
            "event"
        );
    }
    #[test]
    fn a_ready_indexed_archive_keeps_the_exact_read_only_navigation_row() {
        let mut item = hit();
        item["archive_id"] = json!("archive-one");
        item["session"] = json!({"name":item["name"],"run_id":item["run_id"],
            "conversation_id":item["conversation_id"],"archive_id":"archive-one",
            "state":"archived","project":"example","tag":"search","cmd":"codex","archived_at":42});
        let mut value = indexed(vec![item], Value::Null);
        value["index_coverage"]["state"] = json!("ready");
        let reply = decode("needle", value).unwrap();
        assert!(!reply.truncated);
        let row = reply.results[0].session.as_ref().unwrap();
        assert_eq!(row["archive_id"], "archive-one");
        assert_eq!(row["run_id"], "run-one");
        assert_eq!(row["title"], "example / search");
        assert_eq!(row["account_binding_reported"], false);
    }

    #[test]
    fn legacy_and_indexed_archive_hits_keep_bounded_public_scope_metadata_only() {
        let mut item = hit();
        item["archive_id"] = json!("archive-one");
        item["session"] = json!({"name":item["name"],"run_id":item["run_id"],
            "conversation_id":item["conversation_id"],"archive_id":"archive-one","state":"archived","cmd":"dsh",
            "account_id":"recorded","account_home":"/srv/example/profile","cwd_canonical":"/srv/example/app/sub","git_root":"/srv/example/app",
            "credential_body":"must never be forwarded"});
        for value in [
            json!({"query":"needle","results":[item.clone()],"truncated":false,"unavailable_sessions":0}),
            indexed(vec![item], Value::Null),
        ] {
            let reply = decode("needle", value).unwrap();
            let row = reply.results[0].session.as_ref().unwrap();
            assert_eq!(row["account_provider"], "dsh");
            assert_eq!(row["account_id"], "recorded");
            assert_eq!(row["account_home"], "/srv/example/profile");
            assert_eq!(row["account_binding_reported"], true);
            assert_eq!(row["cwd_canonical"], "/srv/example/app/sub");
            assert_eq!(row["git_root"], "/srv/example/app");
            assert!(row.get("credential_body").is_none());
        }
    }

    #[test]
    fn oversized_scope_identities_are_unknown_instead_of_matching_a_shorter_prefix() {
        let mut item = hit();
        item["archive_id"] = json!("archive-one");
        item["session"] = json!({"name":item["name"],"run_id":item["run_id"],"conversation_id":item["conversation_id"],
            "archive_id":"archive-one","state":"archived","cmd":"claude","account_id":"x".repeat(4097),
            "account_home":"/srv/example/other-account","cwd_canonical":"p".repeat((16 << 10) + 1)});
        let reply = decode("needle", indexed(vec![item], Value::Null)).unwrap();
        let row = reply.results[0].session.as_ref().unwrap();
        assert_eq!(row["account_binding_reported"], false);
        assert_eq!(row["account_id"], "");
        assert_eq!(row["account_home"], "");
        assert_eq!(row["cwd_canonical"], "");
    }
}
