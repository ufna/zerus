//! Display categories for public search hits. A sender label is never authority.
use super::*;
use search_index::Identity;
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::state) struct Scope {
    pub filter: Filter,
    pub target: Option<Identity>,
    /// Optional display data never changes matching or cursor identity.
    #[serde(skip)]
    pub context: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::state) enum Filter {
    #[default]
    All,
    Chat,
    Mine,
    Reply,
    Tool,
    Output,
    Peer,
    Log,
    Unknown,
}

impl Scope {
    pub fn parse(value: &str) -> Result<Self> {
        if value.len() > 4096 {
            return Err("Search scope too long".into());
        }
        let scope: Self = serde_json::from_str(value).map_err(|_| "Invalid search scope")?;
        if let Some(t) = &scope.target {
            if t.name.trim().is_empty()
                || [&t.name, &t.run_id, &t.conversation_id, &t.archive_id]
                    .iter()
                    .any(|id| id.len() > 1024 || id.chars().any(char::is_control))
                || (!t.archive_id.is_empty() && uuid::Uuid::parse_str(&t.archive_id).is_err())
            {
                return Err("Invalid search target".into());
            }
        }
        Ok(scope)
    }

    pub fn cursor_prefix(&self) -> Result<String> {
        if self.filter == Filter::All && self.target.is_none() {
            return Ok(String::new());
        }
        let digest = Sha256::digest(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        Ok(format!("{digest:x}."))
    }

    pub fn includes(&self, hit: &zerus_content_search::Hit) -> bool {
        self.target.as_ref().is_none_or(|t| {
            t.name == hit.target.name
                && t.run_id == hit.target.run_id
                && t.conversation_id == hit.target.conversation_id
                && t.archive_id == hit.target.archive_id
        }) && self.filter.includes(indexed_category(hit))
    }
}

impl Filter {
    pub fn includes(self, category: Self) -> bool {
        self == Self::All
            || self == category
            || (self == Self::Chat && matches!(category, Self::Mine | Self::Reply))
    }
}

pub(super) fn indexed_category(hit: &zerus_content_search::Hit) -> Filter {
    let m = &hit.message;
    // A window from the middle cannot establish a prompt's sender.
    if m.role == zerus_content_search::Role::User && hit.part.as_ref().is_some_and(|p| p.offset > 0)
    {
        return Filter::Unknown;
    }
    category(public_role(&m.role), &m.kind, &m.text)
}

pub(super) fn category(role: &str, kind: &str, text: &str) -> Filter {
    use Filter::*;
    let prompt = matches!(
        kind,
        "UserPromptSubmit" | "UserPromptQueued" | "TurnStarted"
    );
    if role == "user" || (role == "event" && prompt) {
        let start = text.trim_start();
        if [
            "<zerus-message",
            "<agent-message",
            "<teammate-message",
            "<subagent_notification>",
            "<task-notification>",
        ]
        .iter()
        .any(|tag| start.starts_with(tag))
            || (role == "event" && start.starts_with("Message from "))
        {
            return Peer;
        }
        if start == keep_warm::TEXT
            || [
                "[Scheduled follow-up",
                "[Zerus task ",
                "[Zerus scheduled ",
                "[Lead tick ",
                "[Zerus external result: ",
                "[HGS automatic recovery]",
            ]
            .iter()
            .any(|prefix| start.starts_with(prefix))
        {
            return Log;
        }
    }
    match (role, kind) {
        ("user", _) => Mine,
        ("assistant", _) => Reply,
        (_, "PreToolUse" | "ToolCall" | "ToolUse" | "CommandExecution") => Tool,
        (
            _,
            "PostToolUse" | "PostToolUseFailure" | "ToolResult" | "ToolOutput" | "ToolProgress",
        ) => Output,
        ("event", "AgentMessage" | "Stop") => Peer,
        ("event", _) if prompt => Unknown,
        ("event", _) if !kind.is_empty() => Log,
        _ => Unknown,
    }
}
