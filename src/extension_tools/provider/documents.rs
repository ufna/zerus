//! Documents stay in the ticket ledger. The terminal receives only instructions
//! and the ticket, and a worker can read an assignment only after admission.
use super::*;
use serde::Serialize;
use serde_json::value::RawValue;

pub(super) const MAX_BYTES: usize = 65_536;
// A caller may use a six-byte JSON escape for each input byte. The rest of
// the request retains its original limit, including on numeric-only tickets.
pub(super) const MAX_INPUT: usize = 4096 + 6 * MAX_BYTES;

pub(super) fn frame(bytes: &[u8]) -> Result<()> {
    if bytes.len() <= 4096 {
        return Ok(());
    }
    if bytes.len() > MAX_INPUT || !bytes.trim_ascii_start().starts_with(b"{") {
        return Err("input");
    }
    #[derive(Deserialize)]
    struct Envelope<'a> {
        #[serde(borrow)]
        document: &'a RawValue,
    }
    let envelope: Envelope<'_> = serde_json::from_slice(bytes).map_err(|_| "input")?;
    let value = envelope.document.get();
    if !value.starts_with('"') || bytes.len() - value.len() + 2 > 4096 {
        return Err("input");
    }
    Ok(())
}

// Keep in sync with provider_lab/channel.py's valid_document. A String has
// already passed UTF-8 validation. Neither direction normalizes whitespace.
fn valid(text: &str) -> bool {
    (1..=MAX_BYTES).contains(&text.len())
        && !text.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Document {
    text: String,
    sha256: String,
}

impl Document {
    fn new(text: String) -> Self {
        Self {
            sha256: hash(&text),
            text,
        }
    }

    fn intact(&self) -> bool {
        valid(&self.text) && self.sha256 == hash(&self.text)
    }

    pub(super) fn publish(self, reply: &mut Value) {
        reply["document"] = Value::String(self.text);
        reply["document_sha256"] = Value::String(self.sha256);
    }
}

// Preserve the two older encodings exactly. A document ticket always has
// a field unknown to the earlier strict note and numeric decoders, even
// after its worker chooses to return only a number.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    pub(super) origin: Origin,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    result_text_bytes: Option<usize>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    assignment: Option<Document>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    result_document_bytes: Option<usize>,
    pub(super) answer: Answer,
}

impl Binding {
    pub(super) fn pending(origin: Origin, r: &mut Request) -> Result<Self> {
        let binding = Self {
            origin,
            result_text_bytes: r.result_text_bytes,
            assignment: r.document.take().map(Document::new),
            result_document_bytes: r.result_document_bytes,
            answer: Answer::Pending,
        };
        binding.valid_options().then_some(binding).ok_or("input")
    }

    fn numeric(&self) -> bool {
        self.result_text_bytes.is_none()
            && self.assignment.is_none()
            && self.result_document_bytes.is_none()
    }

    fn valid_options(&self) -> bool {
        self.result_text_bytes
            .is_none_or(|limit| limit == RESULT_TEXT_BYTES)
            && self
                .result_document_bytes
                .is_none_or(|limit| limit == MAX_BYTES && self.result_text_bytes.is_none())
            && self.assignment.as_ref().is_none_or(Document::intact)
    }

    fn allows(&self, answer: &Answer) -> bool {
        match answer {
            Answer::Pending | Answer::Numeric => true,
            Answer::Text(text) => self.result_text_bytes.is_some() && printable(text),
            Answer::Document(doc) => self.result_document_bytes.is_some() && doc.intact(),
        }
    }

    pub(super) fn encode(&self) -> Result<String> {
        if self.numeric() {
            serde_json::to_string(&self.origin)
        } else {
            serde_json::to_string(self)
        }
        .map_err(|_| "store")
    }

    pub(super) fn decode(raw: &str, confirmed: bool) -> Result<Self> {
        if let Ok(origin) = serde_json::from_str::<Origin>(raw) {
            return Ok(Self {
                origin,
                result_text_bytes: None,
                assignment: None,
                result_document_bytes: None,
                answer: if confirmed {
                    Answer::Numeric
                } else {
                    Answer::Pending
                },
            });
        }
        let b: Self = serde_json::from_str(raw).map_err(|_| "store")?;
        if b.numeric()
            || !b.valid_options()
            || !b.allows(&b.answer)
            || matches!(b.answer, Answer::Pending) == confirmed
        {
            return Err("store");
        }
        Ok(b)
    }

    pub(super) fn same_registration(&self, other: &Self) -> bool {
        self.origin.same_worker(&other.origin)
            && self.result_text_bytes == other.result_text_bytes
            && self.assignment == other.assignment
            && self.result_document_bytes == other.result_document_bytes
    }

    pub(super) fn registered(&self, ticket: &str) -> Value {
        let mut reply = json!({"ticket":ticket});
        if let Some(bytes) = self.result_text_bytes {
            reply["result_text_bytes"] = json!(bytes);
        }
        if let Some(doc) = &self.assignment {
            reply["document_sha256"] = json!(doc.sha256);
        }
        if let Some(bytes) = self.result_document_bytes {
            reply["result_document_bytes"] = json!(bytes);
        }
        reply
    }

    pub(super) fn reply(
        &self,
        ticket: &str,
        text: Option<String>,
        document: Option<String>,
    ) -> Result<Answer> {
        if text
            .as_ref()
            .or(document.as_ref())
            .is_some_and(|s| s.to_ascii_lowercase().contains(ticket))
        {
            return Err("result");
        }
        let answer = match (text, document) {
            (None, None) => Answer::Numeric,
            (Some(text), None) => Answer::Text(text),
            (None, Some(text)) => Answer::Document(Document::new(text)),
            (Some(_), Some(_)) => return Err("result"),
        };
        self.allows(&answer).then_some(answer).ok_or("result")
    }
}

pub(super) fn assignment(
    state: &Path,
    machine: &str,
    bytes: &[u8],
    caller: impl FnOnce() -> Option<Origin>,
) -> Result<Value> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Query {
        ticket: String,
    }
    if bytes.len() > 4096 || !bytes.trim_ascii_start().starts_with(b"{") {
        return Err("input");
    }
    let q: Query = decode(bytes)?;
    if !id(&q.ticket) {
        return Err("assignment");
    }
    let worker = caller().ok_or("assignment")?;
    let mut db = open_inbox(state, false, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = db.transaction().map_err(|_| "busy")?;
    // Admission may still be publishing the native receipt. An inbox-only
    // grant, a refusal, or a terminal ticket can never authorize a read.
    let (raw, launch, expires): (String, String, i64) = tx
        .query_row(
            "SELECT r.binding,r.launch,s.expires FROM requests r
         JOIN scopes s USING(grant_id)
         JOIN delegations d ON d.grant_id=s.grant_id AND d.owner_id=s.owner
         JOIN admissions a ON a.grant_id=r.grant_id AND a.request=r.request AND a.input=r.digest AND a.root=d.root
         WHERE r.ticket=? AND s.owner=? AND s.revoked=0 AND d.retired=0
         AND r.value IS NULL AND r.late IS NULL AND r.abandoned=0
         AND a.operation='send' AND a.admitted>0
         AND (a.outcome IS NULL OR json_extract(a.outcome,'$.status')='submitted')",
            params![q.ticket, machine],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| "assignment")?;
    let binding = Binding::decode(&raw, false)?;
    if launch != binding.origin.launch_id || now()? >= expires {
        return Err("assignment");
    }
    let doc = binding.assignment.ok_or("assignment")?;
    verify_worker(&tx, machine, &q.ticket, &binding.origin, &worker, false)
        .map_err(|_| "assignment")?;
    if now()? >= expires {
        return Err("assignment");
    }
    let mut reply = json!({});
    doc.publish(&mut reply);
    Ok(reply)
}
