//! Project a JSONL row onto text without ever decoding inline attachments.
//! A worker can stop in the middle of an image. Keep only offsets into the
//! verified file, never raw fragments of provider records or image bytes.
use regex::bytes::Regex;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::io::{BufRead, Read};
use std::ops::Range;

/// Enough for the full 20 MiB message allocation after base64 expansion,
/// JSON framing and whitespace. Readers keep separate limits on public text.
pub(crate) const MAX_WIRE: usize = 40 << 20;
const BLOCK: usize = 128 << 10;
const SEARCH_TEXT: usize = 2 << 20;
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

// Evidence readers must keep even text that literally quotes a data URI.
// Elide only a standalone provider data field, never identity or text keys.
static DATA_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?-u)"data"[ \t]{0,16}:[ \t]{0,16}"[A-Za-z0-9+/]{128}"#).unwrap()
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

/// Only presentation fields. Keep native delivery input, aliases, origin
/// and provider evidence byte-exact.
pub(super) fn clean_event(event: &mut serde_json::Value) {
    for key in ["detail", "message_text", "submitted_text", "report"] {
        if let Some(value) = event[key].as_str() {
            if let Cow::Owned(clean) = text(value) {
                event[key] = serde_json::Value::String(clean);
            }
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection {
    spans: Vec<Range<u64>>,
    inside: bool,
}

impl Projection {
    pub(in crate::state) fn size(&self) -> Option<usize> {
        self.size_for(SEARCH_TEXT)
    }

    pub(crate) fn size_for(&self, max: usize) -> Option<usize> {
        if self.spans.len() > MAX_SPANS {
            return None;
        }
        let mut size = 0u64;
        let mut previous = None;
        for span in &self.spans {
            if previous.is_some_and(|end| end > span.start) {
                return None;
            }
            if previous.is_some_and(|end| end < span.start) {
                size = size.checked_add(1)?;
            }
            size = size.checked_add(span.end.checked_sub(span.start)?)?;
            previous = Some(span.end);
        }
        (size <= max as u64).then_some(size as usize)
    }

    /// Return the number of raw bytes consumed. On a non-final block leave
    /// enough lookahead to recognize a split introducer or escaped slash.
    pub(in crate::state) fn push(
        &mut self,
        offset: u64,
        bytes: &[u8],
        last: bool,
    ) -> Option<usize> {
        self.advance(offset, bytes, last, SEARCH_TEXT, false)
    }

    fn advance(
        &mut self,
        offset: u64,
        bytes: &[u8],
        last: bool,
        max: usize,
        fields_only: bool,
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
                    self.size_for(max)?;
                    return Some(pos);
                }
                self.inside = false;
            }
            let found = if fields_only {
                DATA_FIELD.find_at(bytes, pos)
            } else {
                next_image(bytes, pos)
            }
            .filter(|m| m.start() < limit);
            let stop = match &found {
                Some(m) if bytes[m.start()] == b'"' => m.end() - if fields_only { 128 } else { 0 },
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
                self.size_for(max)?;
                return Some(stop);
            };
            pos = found.end();
            self.inside = true;
        }
    }

    /// Only start an incremental observation when this block really
    /// contains media. Plain oversized text remains a coverage gap.
    pub(crate) fn observe(
        &mut self,
        offset: u64,
        bytes: &[u8],
        last: bool,
        max: usize,
    ) -> Option<usize> {
        if self.spans.is_empty() && !self.inside && next_image(bytes, 0).is_none() {
            return None;
        }
        self.advance(offset, bytes, last, max, false)
    }

    pub(crate) fn spans(&self) -> &[Range<u64>] {
        &self.spans
    }
}

/// In-memory companion to the durable, offsets-only search cursor. Chunks
/// can end inside a field name, MIME prefix or escaped slash. Retain at most
/// one lookahead plus the caller's text budget. Never join adjacent words.
#[derive(Default)]
pub(crate) struct Row {
    projection: Projection,
    pending: Vec<u8>,
    body: Vec<u8>,
    consumed: usize,
    failed: bool,
}

impl Row {
    pub(crate) fn feed(&mut self, bytes: &[u8], last: bool, max: usize) {
        self.append(bytes, last, max, false)
    }

    pub(super) fn evidence(&mut self, bytes: &[u8], last: bool, max: usize) {
        self.append(bytes, last, max, true)
    }

    #[cfg(test)]
    pub(super) fn pending(&self) -> &[u8] {
        &self.pending
    }

    fn append(&mut self, bytes: &[u8], last: bool, max: usize, fields_only: bool) {
        if self.failed {
            return;
        }
        // An EOF probe can be empty after an exact block without LF.
        let flush = (bytes.is_empty() && last && !self.pending.is_empty()).then_some(bytes);
        for (i, chunk) in bytes.chunks(BLOCK).chain(flush).enumerate() {
            if self.consumed + self.pending.len() + chunk.len() > MAX_WIRE {
                self.failed = true;
                return;
            }
            self.pending.extend_from_slice(chunk);
            let final_block = last && (i + 1) * BLOCK >= bytes.len();
            if !final_block && self.pending.len() < BLOCK {
                continue;
            }
            let from = self.projection.spans.len();
            let Some(n) = self.projection.advance(
                self.consumed as u64,
                &self.pending,
                final_block,
                max,
                fields_only,
            ) else {
                self.failed = true;
                return;
            };
            for j in from..self.projection.spans.len() {
                let r = &self.projection.spans[j];
                if j > 0 && self.projection.spans[j - 1].end < r.start {
                    self.body.push(b' ');
                }
                self.body.extend_from_slice(
                    &self.pending[r.start as usize - self.consumed..r.end as usize - self.consumed],
                );
            }
            self.consumed += n;
            self.pending.drain(..n);
        }
    }

    pub(crate) fn finish(self) -> Option<(Vec<u8>, Vec<Range<u64>>)> {
        if self.failed || !self.pending.is_empty() {
            return None;
        }
        let mut spans: Vec<Range<u64>> = Vec::new();
        for r in self.projection.spans {
            if let Some(last) = spans.last_mut().filter(|last| last.end == r.start) {
                last.end = r.end;
            } else {
                spans.push(r);
            }
        }
        Some((self.body, spans))
    }
}

/// Locate the beginning of a split JSONL record without reading an
/// unbounded prefix. A page may only claim records that end inside it.
pub(super) fn line_start(
    file: &mut std::fs::File,
    mut pos: u64,
    min: u64,
    check: impl Fn() -> std::io::Result<()>,
) -> std::io::Result<Option<u64>> {
    use std::io::{Seek, SeekFrom};
    let mut buffer = Vec::new();
    while pos > min {
        check()?;
        let from = min.max(pos.saturating_sub(BLOCK as u64));
        file.seek(SeekFrom::Start(from))?;
        buffer.resize((pos - from) as usize, 0);
        file.read_exact(&mut buffer)?;
        if let Some(i) = buffer.iter().rposition(|b| *b == b'\n') {
            return Ok(Some(from + i as u64 + 1));
        }
        pos = from;
    }
    Ok((pos == 0).then_some(0))
}

/// Read at most one physical record. The caller advances by the wire length,
/// even on rejection. No raw image data is saved at a partial boundary.
pub(crate) struct Record {
    pub wire: usize,
    pub complete: bool,
    pub body: Option<Vec<u8>>,
    pub spans: Vec<Range<u64>>,
}

pub(crate) fn read_row(
    reader: &mut impl BufRead,
    max: usize,
    limit: usize,
) -> std::io::Result<Record> {
    read_with(reader, max, limit, false)
}

pub(super) fn read_with(
    reader: &mut impl BufRead,
    max: usize,
    limit: usize,
    fields_only: bool,
) -> std::io::Result<Record> {
    let limit = limit.min(MAX_WIRE);
    let mut buffer = Vec::new();
    let mut row = Row::default();
    let mut wire = 0;
    let mut complete = false;
    while wire < limit {
        buffer.clear();
        let size = BLOCK.min(limit - wire);
        let n = reader
            .by_ref()
            .take(size as u64)
            .read_until(b'\n', &mut buffer)?;
        wire += n;
        complete = buffer.ends_with(b"\n");
        let done = complete || n < size || wire == limit;
        if wire == n && done && n <= max {
            return Ok(Record {
                wire,
                complete,
                body: Some(buffer),
                spans: vec![],
            });
        }
        row.append(&buffer, done, max, fields_only);
        if done {
            break;
        }
    }
    let (body, spans) = match row.finish() {
        Some((body, spans)) => (Some(body), spans),
        None => (None, vec![]),
    };
    Ok(Record {
        wire,
        complete,
        body,
        spans,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_block_at_eof_keeps_partial_text_without_claiming_lf() {
        let bytes = vec![b'x'; BLOCK];
        let row = read_row(&mut &bytes[..], BLOCK, MAX_WIRE).unwrap();
        assert_eq!(row.body.as_deref(), Some(bytes.as_slice()));
        assert!(!row.complete);
    }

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
