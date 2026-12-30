//! Public transcript decoders. The host chooses the bound transcript, limits
//! the read and passes a single parsed event. Decoders have no paths, session
//! handles or indexing operations.
use super::{journal, number, string, timestamp};
use crate::providers::Provider;
use serde_json::Value;
use std::borrow::Cow;

mod agy;
mod claude;
mod codex;
mod hermes;
mod kimi;
mod qwen;
mod shape;

pub(in crate::state) fn transcript_row(agent: &str, line: &[u8]) -> serde_json::Result<Option<Value>> {
    if agent == "codex" && !shape::relevant(line)? {
        return Ok(None);
    }
    serde_json::from_slice(line).map(Some)
}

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
    agy::DECODER,
    kimi::DECODER,
    claude::DECODER,
    hermes::DECODER,
    codex::DECODER,
    qwen::DECODER,
];

pub(super) fn get(agent: &str) -> Option<&'static Decoder> {
    BUILTINS.iter().find(|entry| entry.provider.matches(agent))
}

pub(in crate::state) fn registered() -> impl Iterator<Item = Provider> {
    BUILTINS.iter().map(|entry| entry.provider)
}

// Only explicit public image labels. URLs, paths, provider IDs and binary
// source fields must never become searchable by serializing a content part.
fn image_name(part: &Value) -> Option<&str> {
    if !matches!(string(part, "type"), "image" | "input_image" | "image_url" | "Image" | "LocalImage" | "local_image") {
        return None;
    }
    ["filename", "file_name", "name", "path"].into_iter()
        .filter_map(|field| part[field].as_str())
        .filter(|s| s.len() <= 4096 && !s.contains("://") && !s.to_ascii_lowercase().starts_with("data:"))
        .filter_map(|s| s.rsplit(['/', '\\']).next())
        .find(|s| !s.is_empty() && s.len() <= 255 && !s.chars().any(char::is_control))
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
                // A leading image must not mask a system prompt prefix.
                .chain(parts.iter().filter_map(image_name))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
