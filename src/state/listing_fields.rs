//! Pure listing transformations shared with the mobile payload accounting tests.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

pub(super) fn clipped(value: &Value, limit: usize) -> String {
    let Some(value) = value.as_str() else {
        return String::new();
    };
    static ANSI: OnceLock<regex::Regex> = OnceLock::new();
    let stripped = ANSI
        .get_or_init(|| regex::Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").unwrap())
        .replace_all(value, "");
    let mut characters = stripped
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || *c >= ' ');
    let mut result: String = characters.by_ref().take(limit).collect();
    if characters.next().is_some() {
        result.push('…');
    }
    result
}

/// The SHA-256 of `name`, the key of a legacy session's files.
pub(super) fn label_key(name: &str) -> String {
    format!("{:x}", Sha256::digest(name.as_bytes()))
}
