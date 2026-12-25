use super::{number, string, text_parts, Decoder, Message, Provider, Role, Value};

pub(super) const DECODER: Decoder = Decoder {
    provider: Provider::KIMI,
    source: "kimi_wire",
    read,
};

fn read(event: &Value) -> Option<Message<'_>> {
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
