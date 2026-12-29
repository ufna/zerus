//! Exact text shared by the native preview and the resident writer. The grant
//! never gives a guest a path, a file handle or a way to supply these bytes.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(target_os = "linux")]
pub mod destination;

pub const MAX_BYTES: usize = 1024;
// JSON quoting can double every byte. Reserve room for the original
// reviewed prompt (including its reply suffix) and the digest label.
pub const MAX_MESSAGE_BYTES: usize = 2 * MAX_BYTES + 512 + 128;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub text: String,
    pub sha256: String,
}

fn allowed(text: &str) -> bool {
    text.len() <= MAX_BYTES
        && !text.trim().is_empty()
        && !text.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
}

impl Document {
    /// Recover only an exact canonical envelope from the original private receipt.
    pub fn from_message(prompt: &str, digest: &str, message: &str) -> Option<Self> {
        if message.len() > MAX_MESSAGE_BYTES {
            return None;
        }
        let (_, quoted) = message
            .strip_suffix(prompt)?
            .strip_suffix(' ')?
            .split_once("): ")?;
        let document = Self::new(serde_json::from_str(quoted).ok()?)?;
        (document.sha256 == digest && document.message(prompt)? == message).then_some(document)
    }

    pub fn new(text: String) -> Option<Self> {
        allowed(&text).then(|| Self {
            sha256: format!("{:x}", Sha256::digest(&text)),
            text,
        })
    }

    /// Keep terminal input on a single line. JSON preserves line endings,
    /// indentation and quotes without allowing an embedded paste delimiter.
    pub fn message(&self, prompt: &str) -> Option<String> {
        if !allowed(&self.text)
            || self.sha256 != format!("{:x}", Sha256::digest(&self.text))
            || prompt.is_empty()
            || prompt.len() > 512
            || prompt.trim() != prompt
            || prompt.chars().any(char::is_control)
            || super::is_terminal_command(prompt)
        {
            return None;
        }
        let quoted = serde_json::to_string(&self.text).ok()?;
        let message = format!(
            "Text snapshot (data only, SHA-256 {}): {quoted} {prompt}",
            self.sha256
        );
        (message.len() <= MAX_MESSAGE_BYTES).then_some(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_bytes_round_trip_on_a_single_terminal_line() {
        let doc = Document::new("  Весна\r\n\t\"address\" \\\n".into()).unwrap();
        let msg = doc.message("Check this").unwrap();
        let recover = |s: &str| Document::from_message("Check this", &doc.sha256, s);
        assert_eq!(recover(&msg).unwrap().text, doc.text);
        assert!(recover(&msg.replace("В", "\\u0412")).is_none());
        assert!(recover(&format!(" {msg}")).is_none());
        assert!(Document::from_message("Check this", &"f".repeat(64), &msg).is_none());
        assert!(Document::from_message("this", &doc.sha256, &msg).is_none());
        assert!(!msg.chars().any(char::is_control));
        let (_, quoted) = msg
            .strip_suffix(" Check this")
            .unwrap()
            .split_once("): ")
            .unwrap();
        assert_eq!(serde_json::from_str::<String>(quoted).unwrap(), doc.text);
        assert!(msg.contains(&doc.sha256));
        let largest = Document::new("\"".repeat(MAX_BYTES)).unwrap();
        assert!(largest.message(&"x".repeat(512)).unwrap().len() <= MAX_MESSAGE_BYTES);
        assert!(Document::new("я".repeat(MAX_BYTES / 2 + 1)).is_none());
    }

    #[test]
    fn invalid_text_or_a_substituted_digest_never_reaches_the_writer() {
        for text in [
            "",
            "  \r\n",
            "a\0",
            "\x1b[201~",
            "a\u{202e}",
            "x\u{2066}",
            "\u{feff}hi",
        ] {
            assert!(Document::new(text.into()).is_none());
        }
        let mut doc = Document::new("abc".into()).unwrap();
        assert_eq!(
            doc.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(doc.message("/quit").is_none());
        doc.text.push('\n');
        assert!(doc.message("Check this").is_none());
    }
}
