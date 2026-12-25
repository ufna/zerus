use super::{string, timestamp, Decoder, Message, Provider, Role, Value};

pub(super) const DECODER: Decoder = Decoder {
    provider: Provider::AGY,
    source: "agy_transcript",
    read,
};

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

fn read(event: &Value) -> Option<Message<'_>> {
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
