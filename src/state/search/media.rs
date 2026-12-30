//! Project a JSONL row onto text without ever decoding inline attachments.
//! A worker can stop in the middle of an image. Keep only offsets into the
//! verified file, never raw fragments of provider records or image bytes.
use regex::bytes::Regex;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

const OVERLAP: usize = 512;
const MAX_SPANS: usize = 256;

// Match the introducer only. Consume the payload linearly, including JSON's
// escaped slash. Never consume a quote, delimiter, or JSON escape for text.
const INTRO: &str = concat!(
    r"(?-u)(?i:data:[a-z0-9.+-]{1,48}\\?/[a-z0-9.+-]{1,80}(?:;[a-z0-9=._-]{1,64})?;base64,)",
    r"|iVBORw0KGgo|/9j/[A-Za-z0-9+/]{8}|R0lGOD[lh]|UklGR[A-Za-z0-9+/]{6}XRUJQ",
    r#"|"(?:data_base64|image_base64|base64)"[ \t]{0,16}:[ \t]{0,16}""#,
);
static START: LazyLock<Regex> = LazyLock::new(|| Regex::new(INTRO).unwrap());

// Some providers put bare base64 in an image block instead of a data URI.
// Restrict these names to JSON rows. Plain user text can discuss "data".
static ROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
    r#"{INTRO}|"(?:data|image_data|image_url|bytesBase64Encoded|images)"[ \t]{{0,16}}:[ \t]{{0,16}}(?:\[[ \t]{{0,16}})?""#
)).unwrap()
});

fn next_image(bytes: &[u8], mut pos: usize) -> Option<regex::bytes::Match<'_>> {
    while let Some(found) = ROW.find_at(bytes, pos) {
        pos = found.end();
        if bytes[found.start()] != b'"'
            || START.is_match(found.as_bytes())
            || payload(&bytes[pos..bytes.len().min(pos + 256)]) >= 128
        {
            return Some(found);
        }
    }
    None
}

fn payload(bytes: &[u8]) -> usize {
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' | b'=' | b'_' | b'-' => i += 1,
            b'\\' if bytes.get(i + 1) == Some(&b'/') => i += 2,
            _ => break,
        }
    }
    i
}

/// The same projection also protects journal entries, snapshots and legacy
/// results that contain a data URI embedded in otherwise public text.
pub(in crate::state) fn text(input: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut pos = 0;
    while let Some(found) = START.find_at(input.as_bytes(), pos) {
        let start = if input.as_bytes()[found.start()] == b'"' {
            found.end()
        } else {
            found.start()
        };
        out.push_str(&input[pos..start]);
        if start != found.end() {
            out.push(' ');
        }
        pos = found.end() + payload(&input.as_bytes()[found.end()..]);
    }
    if pos == 0 {
        return Cow::Borrowed(input);
    }
    out.push_str(&input[pos..]);
    Cow::Owned(out)
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::state) struct Projection {
    spans: Vec<Range<u64>>,
    inside: bool,
}

impl Projection {
    pub(in crate::state) fn size(&self) -> Option<usize> {
        if self.spans.len() > MAX_SPANS {
            return None;
        }
        let mut size = 0u64;
        let mut previous = None;
        for span in &self.spans {
            if previous.is_some_and(|end| end < span.start) {
                size = size.checked_add(1)?;
            }
            size = size.checked_add(span.end.checked_sub(span.start)?)?;
            previous = Some(span.end);
        }
        (size <= super::MAX_LINE_BYTES as u64).then_some(size as usize)
    }

    /// Return the number of raw bytes consumed. On a non-final block leave
    /// enough lookahead to recognize a split introducer or escaped slash.
    pub(in crate::state) fn push(
        &mut self,
        offset: u64,
        bytes: &[u8],
        last: bool,
    ) -> Option<usize> {
        let limit = if last {
            bytes.len()
        } else {
            bytes.len().saturating_sub(OVERLAP)
        };
        let mut pos = 0;
        loop {
            if self.inside {
                pos += payload(&bytes[pos..]);
                if pos == bytes.len() || (!last && pos + 1 == bytes.len() && bytes[pos] == b'\\') {
                    self.size()?;
                    return Some(pos);
                }
                self.inside = false;
            }
            let found = next_image(bytes, pos).filter(|m| m.start() < limit);
            let stop = match &found {
                Some(m) if bytes[m.start()] == b'"' => m.end(),
                Some(m) => m.start(),
                None => limit.max(pos),
            };
            if pos < stop {
                if self.spans.len() == MAX_SPANS {
                    return None;
                }
                self.spans.push(offset + pos as u64..offset + stop as u64);
            }
            let Some(found) = found else {
                self.size()?;
                return Some(stop);
            };
            pos = found.end();
            self.inside = true;
        }
    }

    pub(in crate::state) fn spans(&self) -> &[Range<u64>] {
        &self.spans
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_media_does_not_consume_adjacent_text_or_code() {
        for data in [
            "data:image/png;base64,privateBytes==",
            "Data:IMAGE/JPEG;base64,/9j/privateBytes==",
            r"data:image\/png;base64,private\/Bytes==",
            "iVBORw0KGgoprivateBytes",
            r#"{"data_base64":"privateBytes"}"#,
        ] {
            let input = format!("текст ({data}) more");
            let result = text(&input);
            assert!(result.starts_with("текст (") && result.ends_with(") more"));
            assert!(!result.contains("private"));
            assert_eq!(text(&result), result);
        }
        let plain = r#"id 1234567890 {"data":"abc"} https://example.org/a.png"#;
        assert_eq!(text(plain), plain);
    }

    #[test]
    fn split_markers_escaped_slashes_and_raw_image_fields_preserve_json() {
        for header in [
            r#""url":"data:image/png;base64,"#,
            r#""data":""#,
            r#""images":[""#,
        ] {
            for at in [0, 3, 10, 170] {
                let prefix = format!(r#"{{"left":"{}","#, "t".repeat(1024 - at));
                let suffix = if header.starts_with("\"images") {
                    "\"]"
                } else {
                    "\""
                };
                let input = format!(
                    r#"{prefix}{header}{}{suffix},"right":"end"}}"#,
                    r"aa\/".repeat(1700)
                );
                let mut projection = Projection::default();
                let mut pos = 0;
                while pos < input.len() {
                    let end = (pos + 1024).min(input.len());
                    let read = projection
                        .push(pos as u64, &input.as_bytes()[pos..end], end == input.len())
                        .unwrap();
                    assert!(read > 0);
                    pos += read;
                }
                let joined = projection
                    .spans()
                    .iter()
                    .map(|r| &input[r.start as usize..r.end as usize])
                    .collect::<String>();
                let value: serde_json::Value = serde_json::from_str(&joined).unwrap();
                assert_eq!(value["right"], "end");
                assert_eq!(value["left"].as_str().unwrap().len(), 1024 - at);
                assert!(!joined.contains("aa"));
            }
        }
    }
}
