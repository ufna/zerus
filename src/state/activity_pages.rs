//! Owner-side journal reads. Only the host holds the database and verified
//! binding. A consumer receives typed public facts after the read transaction
//! closes. It cannot change the source, direction, position or allowance.
use super::*;
use crate::platform::FileIdentity;
use regex::Regex;
use rusqlite::{params, Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use zerus_content_search::{Message, Role};

mod legacy;
pub(super) mod summary;
#[cfg(test)]
mod tests;

pub(super) const PAGE_ROWS: usize = 512;
pub(super) const PAGE_BYTES: usize = 8 << 20;
const INDEX_ROW_BYTES: usize = 1 << 20;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ReadError {
    Paused,
    Revoked,
    Unavailable,
}

pub(super) type PageResult<T> = std::result::Result<T, ReadError>;

impl From<rusqlite::Error> for ReadError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked, OperationInterrupted};
        match error.sqlite_error_code() {
            Some(DatabaseBusy | DatabaseLocked | OperationInterrupted) => Self::Paused,
            _ => Self::Unavailable,
        }
    }
}

fn unavailable<T>(_: T) -> ReadError {
    ReadError::Unavailable
}

#[derive(Clone, Default)]
pub(super) struct Revocation(Arc<AtomicBool>);

impl Revocation {
    pub(super) fn revoke(&self) {
        self.0.store(true, Ordering::Release);
    }

    fn revoked(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub(super) enum Fact {
    /// Only interactive search needs the original event's run for navigation.
    Public(Message, Option<String>),
    Empty,
    Malformed,
    Oversize,
}

pub(super) enum Ack {
    Advance,
    Retry,
}

#[derive(Default)]
pub(super) struct Receipt {
    pub more: bool,
    pub gap: bool,
}

pub(super) struct Journal {
    db: Connection,
    file: FileIdentity,
    path: PathBuf,
    deadline: Option<Instant>,
    authorized: BTreeSet<[u8; 32]>,
    unindexed: Option<legacy::Keys>,
}

impl Journal {
    pub(super) fn indexed(
        state: &Path,
        deadline: Instant,
        files: &mut usize,
    ) -> PageResult<Option<Self>> {
        Self::open(state, Some(deadline), files)
    }

    fn open(
        state: &Path,
        deadline: Option<Instant>,
        files: &mut usize,
    ) -> PageResult<Option<Self>> {
        let path = crate::platform::canonical(state)
            .map_err(unavailable)?
            .join("events.sqlite3");
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => return Err(ReadError::Unavailable),
        };
        let (file, _) = FileIdentity::at(&path).map_err(unavailable)?;
        *files += 1;
        let mut db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        if let Some(deadline) = deadline {
            db.busy_timeout(
                Duration::from_millis(25).min(deadline.saturating_duration_since(Instant::now())),
            )?;
            db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
        } else {
            legacy::shared_wait(&mut db)?;
        }
        let reader = Self {
            db,
            file,
            path,
            deadline,
            authorized: BTreeSet::new(),
            unindexed: None,
        };
        reader.check()?;
        Ok(Some(reader))
    }

    pub(super) fn check(&self) -> PageResult<()> {
        #[cfg(unix)]
        crate::sqlite_file::bind(
            &self.db,
            crate::sqlite_file::Identity {
                device: self.file.device,
                inode: self.file.inode,
            },
        )
        .map_err(unavailable)?;
        let (now, _) = FileIdentity::at(&self.path).map_err(unavailable)?;
        if (now.device, now.inode) != (self.file.device, self.file.inode)
            || !std::fs::symlink_metadata(&self.path)
                .map_err(unavailable)?
                .is_file()
        {
            return Err(ReadError::Unavailable);
        }
        Ok(())
    }

    /// The owner also uses a read snapshot to authenticate a batch of indexed
    /// hits. No handle or SQL crosses the delivery callback.
    pub(super) fn snapshot(&self) -> PageResult<rusqlite::Transaction<'_>> {
        self.check()?;
        Ok(self.db.unchecked_transaction()?)
    }

    pub(super) fn scope(&self, key: &str, record: &Value, prior: &Value) -> String {
        let identity = json!([
            1,
            key,
            self.file.device,
            self.file.inode,
            record["agent"],
            journal::journal_name(record),
            record["conversation_id"],
            prior
        ]);
        format!("{:x}", Sha256::digest(identity.to_string()))
    }

    pub(super) fn index_grant<'a>(
        &'a mut self,
        record: &'a Value,
        key: &'a str,
        cancel: &'a AtomicBool,
        seq: i64,
        scope: Option<&str>,
    ) -> PageResult<Grant<'a>> {
        if self.deadline.is_none()
            || seq < 0
            || search_index::record_target(record)
                .key()
                .map_err(unavailable)?
                != key
        {
            return Err(ReadError::Unavailable);
        }
        let prior = earlier(record)?;
        let stamp = self.scope(key, record, &prior);
        let replay = seq != 0 && scope != Some(&stamp);
        self.grant(
            record,
            prior,
            Purpose::Index { key, cancel },
            Some(if replay { 0 } else { seq }),
            stamp,
            replay,
        )
    }

    pub(super) fn search_grant<'a>(
        &'a mut self,
        record: &'a Value,
        pattern: &'a Regex,
    ) -> PageResult<Grant<'a>> {
        let prior = earlier(record)?;
        if self.deadline.is_some() || !self.authorized.contains(&legacy::scope(record, &prior)) {
            return Err(ReadError::Unavailable);
        }
        self.grant(
            record,
            prior,
            Purpose::Search(pattern),
            None,
            String::new(),
            false,
        )
    }

    fn grant<'a>(
        &'a mut self,
        record: &'a Value,
        prior: Value,
        purpose: Purpose<'a>,
        position: Option<i64>,
        scope: String,
        replay: bool,
    ) -> PageResult<Grant<'a>> {
        let deadline = self.deadline;
        let grant = Grant {
            reader: self,
            record,
            prior,
            purpose,
            revoke: Revocation::default(),
            position,
            expected: None,
            scope,
            replay,
            bytes: 0,
        };
        let token = grant.revocation();
        grant.reader.db.progress_handler(
            1000,
            Some(move || token.revoked() || deadline.is_some_and(|t| Instant::now() >= t)),
        )?;
        Ok(grant)
    }
}

enum Purpose<'a> {
    Index {
        key: &'a str,
        cancel: &'a AtomicBool,
    },
    Search(&'a Regex),
    Summary {
        through: Option<i64>,
        package: bool,
    },
}

/// A cursor stays inside this grant. Only the owner can resume an index or
/// summary checkpoint, after checking the stamp for that purpose and source.
pub(super) struct Grant<'a> {
    reader: &'a mut Journal,
    record: &'a Value,
    prior: Value,
    purpose: Purpose<'a>,
    revoke: Revocation,
    position: Option<i64>,
    expected: Option<i64>,
    scope: String,
    replay: bool,
    bytes: usize,
}

impl Drop for Grant<'_> {
    fn drop(&mut self) {
        self.revoke.revoke();
        let _ = self.reader.db.progress_handler(0, None::<fn() -> bool>);
    }
}

const SEEK: &str = "SELECT seq FROM events INDEXED BY events_session
    WHERE name=?1 AND conversation IS ?2 AND seq>?3 ORDER BY seq LIMIT ?4";
const PREVIOUS: &str = "SELECT seq FROM events INDEXED BY events_session
    WHERE name=?1 AND conversation IS ?2 AND seq<=?3 ORDER BY seq DESC LIMIT ?4";

// A summary can only receive fixed event categories. In particular it never
// constructs a search message, even while the database snapshot is open.
enum Delivery {
    Search(Fact),
    Summary(summary::Category),
    Excluded,
    Malformed,
    Oversize,
}

struct Page {
    start: Option<i64>,
    expected: Option<i64>,
    receipt: Receipt,
    rows: Vec<(i64, Delivery)>,
}

impl Grant<'_> {
    /// Each grant gets a distinct one-way handle. Dropping its owner also
    /// revokes it, so an old handle cannot stop a later page's new grant.
    pub(super) fn revocation(&self) -> Revocation {
        self.revoke.clone()
    }

    pub(super) fn checkpoint(&self) -> (i64, &str, bool) {
        (self.position.unwrap_or_default(), &self.scope, self.replay)
    }

    pub(super) fn bytes_read(&self) -> usize {
        self.bytes
    }

    fn active(&self) -> PageResult<()> {
        if self.revoke.revoked() {
            return Err(ReadError::Revoked);
        }
        if self.reader.deadline.is_some_and(|t| Instant::now() >= t)
            || matches!(self.purpose, Purpose::Index {cancel, ..} if cancel.load(Ordering::Relaxed))
        {
            return Err(ReadError::Paused);
        }
        Ok(())
    }

    /// Charge bytes during projection, including partial reads. A row is
    /// acknowledged only after the consumer returns and the grant is current.
    pub(super) fn dispatch(
        &mut self,
        records: usize,
        bytes: usize,
        mut consume: impl FnMut(Fact) -> PageResult<Ack>,
    ) -> PageResult<Receipt> {
        self.dispatch_rows(records, bytes, |row| match row {
            Delivery::Search(fact) => consume(fact),
            Delivery::Summary(_) | Delivery::Excluded => Err(ReadError::Unavailable),
            Delivery::Malformed => consume(Fact::Malformed),
            Delivery::Oversize => consume(Fact::Oversize),
        })
    }

    fn dispatch_summary(
        &mut self,
        records: usize,
        bytes: usize,
        mut consume: impl FnMut(summary::Observation) -> Ack,
    ) -> PageResult<Receipt> {
        use summary::Observation;
        if !matches!(self.purpose, Purpose::Summary { .. }) {
            return Err(ReadError::Unavailable);
        }
        self.dispatch_rows(records, bytes, |row| {
            Ok(consume(match row {
                Delivery::Summary(kind) => Observation::Event(kind),
                Delivery::Excluded => Observation::Excluded,
                Delivery::Malformed => Observation::Malformed,
                Delivery::Oversize => Observation::Oversize,
                Delivery::Search(_) => return Err(ReadError::Unavailable),
            }))
        })
    }

    fn dispatch_rows(
        &mut self,
        records: usize,
        bytes: usize,
        mut consume: impl FnMut(Delivery) -> PageResult<Ack>,
    ) -> PageResult<Receipt> {
        self.active()?;
        let limit = records.min(PAGE_ROWS);
        let bytes = bytes.min(PAGE_BYTES);
        if limit == 0 || bytes == 0 {
            return Err(ReadError::Paused);
        }
        let page = self.read(limit, bytes);
        if self.revoke.revoked() {
            return Err(ReadError::Revoked);
        }
        let Page {
            start,
            mut expected,
            mut receipt,
            rows,
        } = page?;
        self.active()?;
        self.reader.check()?;
        self.position = start;
        for (seq, fact) in rows {
            match self.active() {
                Ok(()) => (),
                Err(ReadError::Paused) => {
                    receipt.more = true;
                    expected = Some(seq);
                    break;
                }
                Err(error) => return Err(error),
            }
            let ack = consume(fact)?;
            if self.revoke.revoked() {
                return Err(ReadError::Revoked);
            }
            if matches!(ack, Ack::Retry) {
                receipt.more = true;
                expected = Some(seq);
                break;
            }
            self.position = Some(seq);
        }
        self.expected = expected;
        Ok(receipt)
    }

    fn read(&mut self, limit: usize, bytes: usize) -> PageResult<Page> {
        let tx = self.reader.snapshot()?;
        let (oldest, newest) = watch_source::journal_bounds(&tx)?;
        let reverse = matches!(self.purpose, Purpose::Search(_));
        let mut start = self.position;
        let mut receipt = Receipt::default();
        let through = match &mut self.purpose {
            Purpose::Summary { through, .. } => {
                let upper = *through.get_or_insert(newest);
                receipt.gap = upper > newest;
                upper
            }
            _ => i64::MAX,
        };
        if let Some(seq) = start {
            if reverse {
                // Appends do not move the upper boundary of a backwards read.
                receipt.gap = seq > newest || seq < oldest;
            } else {
                receipt.gap |= seq > 0 && (seq > newest || seq.saturating_add(1) < oldest);
                if seq > newest {
                    start = Some(0);
                }
            }
        }
        let bound = if reverse {
            start.map_or(i64::MAX, |seq| seq.saturating_sub(1))
        } else {
            start.unwrap_or(0)
        };
        let name = journal::journal_name(self.record);
        let mut keys = BTreeSet::new();
        let mut expected = None;
        // Merge at most a page of keys over the exact /clear ranges. Sorting
        // full payloads over the disjunction would read an entire timeline.
        let mut seek = if self.reader.unindexed.is_none() {
            Some(tx.prepare(if reverse { PREVIOUS } else { SEEK })?)
        } else {
            None
        };
        for id in std::iter::once(&self.record["conversation_id"])
            .chain(self.prior.as_array().into_iter().flatten())
        {
            self.active()?;
            let mut add = |seq| {
                keys.insert(seq);
                if keys.len() > limit {
                    let extra = if reverse {
                        keys.pop_first()
                    } else {
                        keys.pop_last()
                    };
                    if let Some(extra) = extra {
                        if expected
                            .is_none_or(|old| if reverse { extra > old } else { extra < old })
                        {
                            expected = Some(extra);
                        }
                    }
                    receipt.more = true;
                }
            };
            if let Some(seek) = &mut seek {
                let mut rows = seek.query(params![name, id.as_str(), bound, limit + 1])?;
                while let Some(row) = rows.next()? {
                    let seq = row.get::<_, i64>(0)?;
                    if seq > through {
                        break;
                    }
                    add(seq);
                }
            } else if let Some(legacy) = &self.reader.unindexed {
                receipt.gap |= legacy.incomplete;
                for &seq in legacy
                    .before(name, id.as_str(), bound)
                    .iter()
                    .take(limit + 1)
                {
                    add(seq);
                }
            }
        }
        // Retention can remove exactly the unconsumed prefix while keeping
        // the cursor itself. Remember the next authorized key, never its body.
        let first = if reverse { keys.last() } else { keys.first() };
        receipt.gap |= self.expected.is_some_and(|next| first != Some(&next));
        let mut facts = Vec::new();
        if !keys.is_empty() {
            let row_bytes = if reverse {
                search::MAX_LINE_BYTES
            } else {
                INDEX_ROW_BYTES
            };
            let order = if reverse { "DESC" } else { "ASC" };
            let mut statement = tx.prepare(&format!("SELECT seq,octet_length(payload),
                CASE WHEN octet_length(payload)<=?5 THEN CAST(payload AS BLOB) END
                FROM events NOT INDEXED WHERE seq IN (SELECT value FROM json_each(?4)) AND {} ORDER BY seq {order}",journal::TIMELINE))?;
            let mut rows = statement.query(params![
                name,
                self.record["conversation_id"].as_str(),
                self.prior.to_string(),
                json!(keys).to_string(),
                row_bytes.min(bytes)
            ])?;
            let mut left = bytes;
            let mut exhausted_bytes = false;
            while let Some(row) = rows.next()? {
                self.active()?;
                let seq = row.get(0)?;
                let delivery = match row.get::<_, Option<usize>>(1)? {
                    None => Delivery::Malformed,
                    Some(n) if n > row_bytes => Delivery::Oversize,
                    Some(n) if n > left => {
                        expected = Some(seq);
                        exhausted_bytes = true;
                        receipt.more = true;
                        break;
                    }
                    Some(n) => {
                        left -= n;
                        self.bytes += n;
                        let bytes = row.get_ref(2)?.as_blob().map_err(unavailable)?;
                        if matches!(self.purpose, Purpose::Summary { package: true, .. }) {
                            summary::classify_package(bytes)
                        } else if matches!(self.purpose, Purpose::Summary { .. }) {
                            summary::classify(bytes)
                        } else {
                            Delivery::Search(project(self.record, &self.purpose, seq, bytes))
                        }
                    }
                };
                facts.push((seq, delivery));
            }
            // Only a legacy census can outlive its key snapshot.
            if facts.len() < keys.len() && !exhausted_bytes {
                receipt.gap = true;
                receipt.more = false;
                expected = None;
            }
        }
        Ok(Page {
            start,
            expected,
            receipt,
            rows: facts,
        })
    }
}

pub(super) fn earlier(record: &Value) -> PageResult<Value> {
    if record["cleared_conversations"]
        .as_array()
        .is_some_and(|ids| ids.len() > clear_context::CLEARED_CONVERSATIONS)
    {
        return Err(ReadError::Unavailable);
    }
    let prior = clear_context::earlier_conversations(record);
    let name = journal::journal_name(record);
    if name.is_empty()
        || name.len() > 512
        || record["conversation_id"]
            .as_str()
            .is_some_and(|id| id.len() > 256)
        || prior
            .as_array()
            .into_iter()
            .flatten()
            .any(|id| id.as_str().is_none_or(|s| s.len() > 256))
    {
        return Err(ReadError::Unavailable);
    }
    Ok(prior)
}

fn project(record: &Value, purpose: &Purpose<'_>, seq: i64, bytes: &[u8]) -> Fact {
    let Ok(mut event @ Value::Object(_)) = serde_json::from_slice(bytes) else {
        return Fact::Malformed;
    };
    journal::mark_system_prompt(record, &mut event, "");
    let role = search::journal_role(&event);
    event["seq"] = json!(seq);
    event["source"] = json!("journal");
    // Attachment receipts carry public names alongside private references.
    // Append names before matching so the fresh and indexed paths agree.
    if role == "user" {
        let mut detail = None;
        for file in event["attachments"].as_array().into_iter().flatten().take(attachments::MAX_ATTACHMENTS) {
            let Some(name) = file["name"].as_str() else { continue; };
            if name.is_empty() || name.len() > 255 || name.contains(['/', '\\', ':'])
                || name.chars().any(char::is_control) { continue; }
            let text = detail.get_or_insert_with(|| string(&event, "detail").to_owned());
            if !text.is_empty() { text.push('\n'); }
            text.push_str(name);
        }
        if let Some(text) = detail { event["detail"] = json!(text); }
    }
    match purpose {
        Purpose::Summary { .. } => Fact::Malformed,
        Purpose::Index { key, .. } => match message(key, event, role) {
            Some(message) if message.validate_metadata().is_ok() => Fact::Public(message, None),
            Some(_) => Fact::Malformed,
            None => Fact::Empty,
        },
        Purpose::Search(pattern) => {
            let Some(id) = search::journal_hit_id(record, &mut event, pattern) else {
                return Fact::Empty;
            };
            let run = event["run_id"].as_str().map(str::to_owned);
            let at = event["at"]
                .as_f64()
                .filter(|n| n.is_finite())
                .unwrap_or_default();
            event["message_id"] = json!(id);
            let Some(mut item) = message("", event, role) else {
                return Fact::Empty;
            };
            item.at = at;
            Fact::Public(item, run)
        }
    }
}

pub(super) fn indexed_fact(
    record: &Value,
    key: &str,
    seq: i64,
    bytes: &[u8],
    cancel: &AtomicBool,
) -> Fact {
    project(record, &Purpose::Index { key, cancel }, seq, bytes)
}

pub(super) fn message(key: &str, event: Value, role: &str) -> Option<Message> {
    let text = search::media::text(string(&event, "detail"));
    if text.trim().is_empty() {
        return None;
    }
    let id = if string(&event, "message_id").is_empty() {
        format!("indexed-{:x}", Sha256::digest(format!("{key}:{event}")))
    } else {
        string(&event, "message_id").to_owned()
    };
    // Only these typed public fields reach the persistent copy. IDs and
    // fingerprints describe the original, never an individual window.
    Some(Message {
        id,
        at: event["at"]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .unwrap_or(0.0),
        role: match role {
            "user" => Role::User,
            "assistant" => Role::Assistant,
            "tool" => Role::Tool,
            _ => Role::Event,
        },
        kind: string(&event, "type").to_owned(),
        source: string(&event, "source").to_owned(),
        seq: event["seq"].as_u64().unwrap_or(0),
        text: text.into_owned(),
    })
}
