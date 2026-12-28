//! Group previews edit the bot's own copy of an outgoing Zerus prompt.
//! Never send a new progress message as a fallback. Telegram's silent sends
//! can still cause desktop banners.
use super::*;

pub(super) fn prompt(chat: Address, sent: &Value, mut body: Value) -> Option<Prompt> {
    if chat.private() || verify_message(chat, sent).is_err() {
        return None;
    }
    let message = sent["message_id"].as_i64().filter(|id| *id > 0)?;
    let fields = body.as_object_mut()?;
    fields.remove("message_thread_id");
    fields.insert("chat_id".into(), json!(chat.group()));
    fields.insert("message_id".into(), json!(message));
    if !body["text"].is_string()
        && !body["rich_message"]["markdown"].is_string()
        && !body["caption"].is_string()
    {
        return None;
    }
    Some(Prompt {
        chat,
        message,
        original: body,
    })
}

fn append(body: &mut Value, text: &str) -> std::result::Result<(), PostFailure> {
    // Preserve the original markdown verbatim. Only append bounded public text.
    let text = format::unlink(text, None);
    if let Some(markdown) = body["rich_message"]["markdown"].as_str() {
        let available = 32768usize.saturating_sub(markdown.encode_utf16().count() + 7);
        if available < 32 {
            return Err(PostFailure::Rejected(REJECTED, 0));
        }
        let preview = prefix(&text, available.min(4096));
        body["rich_message"]["markdown"] = json!(format!("{markdown}\n\n---\n\n{preview}"));
        return Ok(());
    }
    let (field, entities, limit) = if body["caption"].is_string() {
        ("caption", "caption_entities", 1024usize)
    } else {
        ("text", "entities", 4096usize)
    };
    let original = body[field]
        .as_str()
        .ok_or(PostFailure::Rejected(REJECTED, 0))?;
    let offset = original.encode_utf16().count() + 2;
    let room = limit.saturating_sub(offset);
    if room < 32 {
        return Err(PostFailure::Rejected(REJECTED, 0));
    }
    let snippet = prefix(&text, room - 1);
    let more = if snippet.len() < text.len() {
        "…"
    } else {
        ""
    };
    let rendered = format::render(
        Part {
            link: None,
            text: snippet,
            heading: true,
            update: true,
        },
        room - 1,
        Attempt::Original,
    )?;
    body[field] = json!(format!("{original}\n\n{}{more}", rendered.text));
    let mut spans = body[entities].as_array().cloned().unwrap_or_default();
    for mut span in rendered.entities {
        span.offset += offset;
        spans.push(json!(span));
    }
    body[entities] = json!(spans);
    Ok(())
}

impl Telegram {
    pub(super) fn edit_preview(
        &self,
        prompt: &Prompt,
        preview: Option<&str>,
    ) -> std::result::Result<(), PostFailure> {
        if prompt.chat.private()
            || prompt.original["message_id"] != prompt.message
            || prompt.original["chat_id"] != prompt.chat.group()
        {
            return Err(PostFailure::Rejected(REJECTED, 0));
        }
        let mut body = prompt.original.clone();
        let method = if body["caption"].is_string() {
            "editMessageCaption"
        } else {
            "editMessageText"
        };
        if let Some(text) = preview {
            append(&mut body, text)?;
        }
        let sent = self.request_bytes(
            method,
            "application/json",
            body.to_string().as_bytes(),
            Duration::from_secs(2),
        )?;
        if sent == true {
            return Ok(());
        }
        verify_message(prompt.chat, &sent)?;
        if sent["message_id"] != prompt.message {
            return Err(PostFailure::Unknown(UNAVAILABLE));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_fit_utf16_limits_and_cannot_retarget_a_different_thread() {
        let target = Address::Topic {
            group: -7,
            thread: 45,
        };
        let other = json!({"chat":{"id":-7},"message_thread_id":46,"message_id":22});
        assert!(prompt(target, &other, json!({"text":"test"})).is_none());
        let long = format!("💭 Progress\n{}", "🦀".repeat(3000));
        for (field, limit) in [("text", 4096), ("caption", 1024)] {
            let mut body = json!({field:"👤 You\nOriginal"});
            assert!(append(&mut body, &long).is_ok());
            let text = body[field].as_str().unwrap();
            assert!(text.starts_with("👤 You\nOriginal\n\n💭 Progress"));
            assert!(text.ends_with('…') && text.encode_utf16().count() <= limit);
            let mut full = json!({field:"x".repeat(limit)});
            let original = full.clone();
            assert!(append(&mut full, &long).is_err());
            assert_eq!(full, original);
        }
    }
}
