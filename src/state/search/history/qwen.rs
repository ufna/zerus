use super::{string, timestamp, Decoder, Message, Provider, Role, Value};

pub(super) const DECODER: Decoder = Decoder {
    provider: Provider::QWEN,
    source: "qwen_transcript",
    read,
};

// Qwen Code records the person's prompt (real_user) and the model's reply
// alongside thoughts, tool calls and the contents of referenced files.
fn read(event: &Value) -> Option<Message<'_>> {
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
