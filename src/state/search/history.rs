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

#[cfg(test)]
mod tests;
