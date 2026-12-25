use super::{journal, string, text_parts, timestamp, Decoder, Message, Provider, Role, Value};
use regex::Regex;

pub(super) const DECODER: Decoder = Decoder {
    provider: Provider::CLAUDE,
    source: "claude_transcript",
    read,
};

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

fn read(event: &Value) -> Option<Message<'_>> {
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
