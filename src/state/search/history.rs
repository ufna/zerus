//! Public transcript decoders. The host chooses the bound transcript, limits
//! the read and passes a single parsed event. Decoders have no paths, session
//! handles or indexing operations.
use super::{journal, number, string, timestamp};
use crate::providers::Provider;
use regex::Regex;
use serde_json::Value;
use std::borrow::Cow;

pub(super) enum Role {
    User,
    Assistant,
}

impl Role {
    pub(super) fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

pub(super) struct Message<'a> {
    pub role: Role,
    pub text: String,
    pub id: Cow<'a, str>,
    pub at: f64,
}

pub(super) struct Decoder {
    provider: Provider,
    pub source: &'static str,
    pub read: fn(&Value) -> Option<Message<'_>>,
}

const BUILTINS: &[Decoder] = &[
    Decoder {
        provider: Provider::AGY,
        source: "agy_transcript",
        read: agy,
    },
    Decoder {
        provider: Provider::KIMI,
        source: "kimi_wire",
        read: kimi,
    },
    Decoder {
        provider: Provider::CLAUDE,
        source: "claude_transcript",
        read: claude,
    },
    // Zerus records Hermes turns in Claude's format.
    Decoder {
        provider: Provider::HERMES,
        source: "claude_transcript",
        read: claude,
    },
    Decoder {
        provider: Provider::CODEX,
        source: "codex_transcript",
        read: codex,
    },
    Decoder {
        provider: Provider::QWEN,
        source: "qwen_transcript",
        read: qwen,
    },
];

pub(super) fn get(agent: &str) -> Option<&'static Decoder> {
    BUILTINS.iter().find(|entry| entry.provider.matches(agent))
}

#[cfg(test)]
pub(in crate::state) fn registered() -> impl Iterator<Item = Provider> {
    BUILTINS.iter().map(|entry| entry.provider)
}

fn text_parts(value: &Value, allowed: &[&str]) -> String {
    if let Some(text) = value.as_str() {
        return text.to_owned();
    }
    value
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter(|part| allowed.contains(&string(part, "type")))
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// Complete raw-string local-command/stdout envelopes without human-origin
/// evidence, matched before pasted content is unwrapped. Explicit human-origin
/// records, structured content and pasted wrappers are not rejected here.
/// An identical raw literal without origin evidence is inherently ambiguous and
/// is filtered too; independently recorded hook user rows remain separate.
fn claude_local_command(event: &Value) -> bool {
    static COMMAND: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    const OUTPUT: (&str, &str) = ("<local-command-stdout>", "</local-command-stdout>");
    let Some(text) = event["message"]["content"].as_str() else {
        return false;
    };
    if event["origin"]["kind"] == "human" {
        return false;
    }
    let output = text
        .strip_prefix(OUTPUT.0)
        .and_then(|rest| rest.strip_suffix(OUTPUT.1))
        .is_some_and(|body| !body.contains(OUTPUT.0) && !body.contains(OUTPUT.1));
    output || COMMAND.get_or_init(|| Regex::new(
        r"\A<command-name>[^<]*</command-name>\s*<command-message>[^<]*</command-message>\s*<command-args>[^<]*</command-args>\z",
    ).unwrap()).is_match(text)
}

fn extract_agy_user_request(raw: &str) -> String {
    if let Some(start) = raw.find("<USER_REQUEST>") {
        let after = &raw[start + "<USER_REQUEST>".len()..];
        if let Some(end) = after.find("</USER_REQUEST>") {
            return after[..end].trim().to_owned();
        }
    }
    // Strip trailing metadata tags if present without <USER_REQUEST>.
    let trimmed = raw
        .split("<ADDITIONAL_METADATA>")
        .next()
        .unwrap_or(raw)
        .split("<USER_SETTINGS_CHANGE>")
        .next()
        .unwrap_or(raw);
    trimmed.trim().to_owned()
}

fn agy(event: &Value) -> Option<Message<'_>> {
    let at = timestamp(&event["created_at"]);
    let (role, text, at) = match (string(event, "source"), string(event, "type")) {
        ("USER_EXPLICIT", "USER_INPUT") => (
            Role::User,
            extract_agy_user_request(string(event, "content")),
            at,
        ),
        ("MODEL", "PLANNER_RESPONSE") => (
            Role::Assistant,
            string(event, "content").trim().to_owned(),
            // Whole-second turn stamps sort replies after UserPromptSubmit hooks.
            if at > 0.0 && at.fract() == 0.0 {
                at + 0.95
            } else {
                at
            },
        ),
        _ => return None,
    };
    let id = event["step_index"]
        .as_u64()
        .map(|n| format!("agy-step-{n}"))
        .unwrap_or_default();
    Some(Message {
        role,
        text,
        at,
        id: id.into(),
    })
}

fn kimi(event: &Value) -> Option<Message<'_>> {
    if string(event, "type") != "agent.message.appended"
        || !["", "main"].contains(&string(event, "agentId"))
    {
        return None;
    }
    let message = &event["message"]["message"];
    let role = match string(message, "role") {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return None,
    };

    Some(Message {
        role,
        text: text_parts(&message["content"], &["text"]),
        id: string(&event["message"]["meta"], "messageId").into(),
        at: number(event, "time") / 1000.0,
    })
}

fn claude(event: &Value) -> Option<Message<'_>> {
    // A compaction summary is Claude's own context, written as a user turn.
    if event["isMeta"] == true || event["isSidechain"] == true || event["isCompactSummary"] == true
    {
        return None;
    }
    let role = match string(event, "type") {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return None,
    };
    let message = &event["message"];

    // Claude records finished background work as a system "user" turn.
    if string(message, "role") != role.as_str()
        || ["task-notification", "peer"].contains(&string(&event["origin"], "kind"))
    {
        return None;
    }
    let text = text_parts(&message["content"], &["text"]);
    if matches!(role, Role::User)
        && (journal::system_prompt(&text).is_some() || claude_local_command(event))
    {
        return None;
    }
    Some(Message {
        role,
        text: journal::pasted_text(&text).into_owned(),
        id: string(event, "uuid").into(),
        at: timestamp(&event["timestamp"]),
    })
}

fn codex(event: &Value) -> Option<Message<'_>> {
    let payload = &event["payload"];
    let (role, text, id, at) =
        if string(event, "type") == "event_msg" && string(payload, "type") == "item_completed" {
            let item = &payload["item"];
            if ["analysis", "summary"].contains(&string(item, "phase")) {
                return None;
            }
            let role = match string(item, "type") {
                "UserMessage" => Role::User,
                "AgentMessage" => Role::Assistant,
                _ => return None,
            };
            let at = if number(payload, "completed_at_ms") > 0.0 {
                number(payload, "completed_at_ms") / 1000.0
            } else {
                timestamp(&event["timestamp"])
            };
            (
                role,
                text_parts(
                    &item["content"],
                    &["text", "input_text", "output_text", "Text"],
                ),
                string(item, "id"),
                at,
            )
        } else if string(event, "type") == "event_msg"
            && ["user_message", "agent_message"].contains(&string(payload, "type"))
            && !["analysis", "summary"].contains(&string(payload, "phase"))
        {
            let role = if string(payload, "type") == "user_message" {
                Role::User
            } else {
                Role::Assistant
            };
            (
                role,
                string(payload, "message").to_owned(),
                string(payload, "id"),
                timestamp(&event["timestamp"]),
            )
        } else if string(event, "type") == "response_item"
            && string(payload, "type") == "message"
            && string(payload, "role") == "user"
        {
            (
                Role::User,
                text_parts(&payload["content"], &["input_text", "text"]),
                string(payload, "id"),
                timestamp(&event["timestamp"]),
            )
        } else if string(event, "type") == "response_item"
            && string(payload, "type") == "message"
            && string(payload, "role") == "assistant"
            && ["", "final", "commentary"].contains(&string(payload, "channel"))
            && ["", "final", "final_answer", "commentary"].contains(&string(payload, "phase"))
        {
            (
                Role::Assistant,
                text_parts(&payload["content"], &["output_text", "text"]),
                string(payload, "id"),
                timestamp(&event["timestamp"]),
            )
        } else {
            return None;
        };
    Some(Message {
        role,
        text,
        id: id.into(),
        at,
    })
}

// Qwen Code records the person's prompt (real_user) and the model's reply
// alongside thoughts, tool calls and the contents of referenced files.
fn qwen(event: &Value) -> Option<Message<'_>> {
    let role = match (string(event, "type"), string(event, "provenance")) {
        ("user", "real_user") => Role::User,
        ("assistant", _) => Role::Assistant,
        _ => return None,
    };
    let texts = event["message"]["parts"]
        .as_array()?
        .iter()
        .filter(|part| part["thought"] != true)
        .filter_map(|part| part["text"].as_str());
    // The person's prompt is the first part. Qwen appends files after it.
    let text = match role {
        Role::User => texts.take(1).collect::<String>(),
        Role::Assistant => texts.collect::<Vec<_>>().join(""),
    };
    Some(Message {
        role,
        text,
        id: string(event, "uuid").into(),
        at: timestamp(&event["timestamp"]),
    })
}

#[cfg(test)]
mod tests {
    use super::super::provider_event;
    use super::*;
    use serde_json::json;

    #[test]
    fn transcript_decoders_are_scoped_by_exact_native_id() {
        let mut providers = std::collections::BTreeSet::new();
        for decoder in BUILTINS {
            assert!(providers.insert(decoder.provider));
            let id = decoder.provider.id().strip_prefix("provider.").unwrap();
            assert_eq!(get(id).unwrap().provider, decoder.provider);
        }
        let row = json!({"type":"assistant","message":{"role":"assistant",
            "content":[{"type":"thinking","text":"hidden"},{"type":"text","text":"public"}]},
            "uuid":"message-id","timestamp":123});
        for agent in [
            "cursor",
            "grok",
            "",
            "provider.claude",
            "CLAUDE",
            "native-claude",
        ] {
            assert!(get(agent).is_none());
            assert!(provider_event(agent, &row).is_none());
        }
        for agent in ["codex", "kimi", "agy", "qwen"] {
            assert!(provider_event(agent, &row).is_none());
        }
        for agent in ["claude", "hermes"] {
            let (message, role) = provider_event(agent, &row).unwrap();
            assert_eq!(role, "assistant");
            assert_eq!(
                message,
                json!({"type":"AgentMessage","message_id":"message-id","agent_id":"",
                "at":123.0,"source":"claude_transcript","detail":"public"})
            );
        }
    }

    #[test]
    fn user_visibility_is_enforced_after_decoding() {
        let record = json!({"type":"agent.message.appended","agentId":"main",
            "message":{"message":{"role":"user","content":"<environment_context>private"}}});
        assert!((get("kimi").unwrap().read)(&record).is_some());
        assert!(provider_event("kimi", &record).is_none());
    }
}
