use super::{number, string, text_parts, timestamp, Decoder, Message, Provider, Role, Value};

pub(super) const DECODER: Decoder = Decoder {
    provider: Provider::CODEX,
    source: "codex_transcript",
    read,
};

fn read(event: &Value) -> Option<Message<'_>> {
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
