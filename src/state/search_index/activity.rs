//! Owner-side Activity pages for background consumers. The caller has already
//! verified the exact binding. Only public messages and typed gap markers cross
//! the read boundary. The read transaction ends before any consumer runs.
use super::*;
use crate::platform::FileIdentity;
use std::collections::BTreeSet;

#[derive(Debug)]
pub(super) enum ReadError {
    Paused,
    Unavailable,
}

type PageResult<T> = std::result::Result<T, ReadError>;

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

enum Fact {
    Public(Message),
    Empty,
    Malformed,
    Oversize,
}

struct Page {
    scope: String,
    after: i64,
    gap: bool,
    rows: Vec<(i64, Fact)>,
    more: bool,
}

struct Journal {
    db: Connection,
    file: FileIdentity,
    path: PathBuf,
}

impl Journal {
    fn open(state: &Path, budget: &Budget, progress: &mut Progress) -> PageResult<Option<Self>> {
        let path = crate::platform::canonical(state)
            .map_err(unavailable)?
            .join("events.sqlite3");
        let file = match FileIdentity::at(&path) {
            Ok((file, metadata)) if metadata.is_file() => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => return Err(ReadError::Unavailable),
        };
        progress.files += 1;
        let mut db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        let deadline = budget.deadline;
        db.busy_timeout(
            Duration::from_millis(25).min(deadline.saturating_duration_since(Instant::now())),
        )?;
        db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
        let reader = Self { db, file, path };
        reader.check()?;
        reader.db.execute_batch("BEGIN")?;
        Ok(Some(reader))
    }

    fn check(&self) -> PageResult<()> {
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
        if (now.device, now.inode) != (self.file.device, self.file.inode) {
            return Err(ReadError::Unavailable);
        }
        Ok(())
    }

    fn scope(&self, key: &str, record: &Value, prior: &Value) -> String {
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

    #[allow(clippy::too_many_arguments)]
    fn page(
        &self,
        record: &Value,
        key: &str,
        prior: &Value,
        after: i64,
        budget: &Budget,
        progress: &mut Progress,
        cancel: &AtomicBool,
    ) -> PageResult<Page> {
        let (oldest, newest) = watch_source::journal_bounds(&self.db)?;
        let mut page = Page {
            scope: self.scope(key, record, prior),
            after: if after > newest { 0 } else { after },
            gap: after > 0 && (after > newest || after.saturating_add(1) < oldest),
            rows: Vec::new(),
            more: false,
        };
        // One ordered seek per conversation, including those preserved by
        // /clear. Merge only keys. A LIMIT over the whole disjunction can
        // otherwise sort a session's entire history, including its payloads.
        let limit = budget.records - progress.records;
        let mut keys = BTreeSet::new();
        let mut seek = self.db.prepare(SEEK)?;
        for conversation in std::iter::once(&record["conversation_id"])
            .chain(prior.as_array().into_iter().flatten())
        {
            if cancel.load(Ordering::Relaxed) || Instant::now() >= budget.deadline {
                page.more = true;
                return Ok(page);
            }
            let mut rows = seek.query(params![
                journal::journal_name(record),
                conversation.as_str(),
                page.after,
                limit + 1
            ])?;
            while let Some(row) = rows.next()? {
                let seq: i64 = row.get(0)?;
                keys.insert(seq);
                if keys.len() > limit {
                    keys.pop_last();
                    page.more = true;
                }
            }
        }
        if keys.is_empty() {
            return Ok(page);
        }
        let mut statement = self.db.prepare(
            "SELECT seq,octet_length(payload),
            CASE WHEN octet_length(payload)<=?2 THEN CAST(payload AS BLOB) END
            FROM events WHERE seq IN (SELECT value FROM json_each(?1)) ORDER BY seq",
        )?;
        let mut rows = statement.query(params![
            json!(keys).to_string(),
            RECORD_BYTES.min(budget.bytes.saturating_sub(progress.bytes))
        ])?;
        while progress.can_read(budget, cancel) {
            let Some(row) = rows.next()? else {
                break;
            };
            let seq: i64 = row.get(0)?;
            let size: Option<usize> = row.get(1)?;
            let fact = match size {
                None => Fact::Malformed,
                Some(n) if n > RECORD_BYTES => Fact::Oversize,
                Some(n) if n > budget.bytes - progress.bytes => break,
                Some(n) => {
                    progress.bytes += n;
                    let bytes = row.get_ref(2)?.as_blob().map_err(unavailable)?;
                    project(record, key, seq, bytes)
                }
            };
            page.rows.push((seq, fact));
        }
        page.more |= page.rows.len() < keys.len();
        self.check()?;
        Ok(page)
    }
}

const SEEK: &str = "SELECT seq FROM events INDEXED BY events_session
    WHERE name=?1 AND conversation IS ?2 AND seq>?3 ORDER BY seq LIMIT ?4";

fn earlier(record: &Value) -> PageResult<Value> {
    if record["cleared_conversations"]
        .as_array()
        .is_some_and(|ids| ids.len() > clear_context::CLEARED_CONVERSATIONS)
    {
        return Err(ReadError::Unavailable);
    }
    let prior = clear_context::earlier_conversations(record);
    if journal::journal_name(record).len() > 512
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

fn project(record: &Value, key: &str, seq: i64, bytes: &[u8]) -> Fact {
    let Ok(mut event @ Value::Object(_)) = serde_json::from_slice(bytes) else {
        return Fact::Malformed;
    };
    journal::mark_system_prompt(record, &mut event, "");
    let role = search::journal_role(&event);
    event["seq"] = json!(seq);
    event["source"] = json!("journal");
    match Store::message(key, event, role) {
        Some(message) if message.validate_metadata().is_ok() => Fact::Public(message),
        Some(_) => Fact::Malformed,
        None => Fact::Empty,
    }
}

impl Store {
    pub(super) fn journal(
        &mut self,
        record: &Value,
        key: &str,
        cursor: &mut Cursor,
        budget: &Budget,
        progress: &mut Progress,
        cancel: &AtomicBool,
    ) -> PageResult<bool> {
        if !progress.available(budget, cancel) {
            return Ok(false);
        }
        let state = self.directory.parent().ok_or(ReadError::Unavailable)?;
        let Some(reader) = Journal::open(state, budget, progress)? else {
            if cursor.seq != 0 {
                return Err(ReadError::Unavailable);
            }
            return Ok(true);
        };
        let prior = earlier(record)?;
        let scope = reader.scope(key, record, &prior);
        // Keep v1's strict cursor JSON intact. An old writer, a different
        // journal file or a changed conversation set requires bounded replay.
        let current = cursor.seq == 0 || self.index.connection().query_row(
            "SELECT EXISTS(SELECT 1 FROM activity_heads WHERE source=?1 AND seq=?2 AND scope=?3)",
            params![key,cursor.seq,scope],|row| row.get::<_,bool>(0))?;
        let page = reader.page(
            record,
            key,
            &prior,
            if current { cursor.seq } else { 0 },
            budget,
            progress,
            cancel,
        )?;
        drop(reader);
        if !current {
            progress
                .errors
                .push("Activity checkpoint changed; replaying retained rows".into());
        }
        if page.gap {
            cursor.incomplete = true;
            progress
                .errors
                .push("Activity journal no longer covers the saved position".into());
        }
        let mut seq = page.after;
        let mut complete = !page.more;
        let mut malformed = 0;
        let mut oversized = 0;
        for (next, fact) in page.rows {
            if cancel.load(Ordering::Relaxed)
                || Instant::now() >= budget.deadline
                || progress.records >= budget.records
            {
                complete = false;
                break;
            }
            match fact {
                Fact::Public(message) => {
                    if self
                        .deliver(key, message, budget, progress, cancel)
                        .map_err(unavailable)?
                        == Flow::Stop
                    {
                        complete = false;
                        break;
                    }
                }
                other => {
                    malformed += usize::from(matches!(other, Fact::Malformed));
                    oversized += usize::from(matches!(other, Fact::Oversize));
                    progress.records += 1;
                }
            }
            seq = next;
        }
        if malformed + oversized > 0 {
            cursor.incomplete = true;
            progress.errors.push(format!(
                "Activity gap ({malformed} malformed, {oversized} oversized)"
            ));
        }
        self.step_open().map_err(unavailable)?;
        if cursor.seq != seq || !current {
            self.index.connection().execute(
                "INSERT OR REPLACE INTO activity_heads(source,seq,scope) VALUES(?,?,?)",
                params![key, seq, page.scope],
            )?;
        }
        cursor.seq = seq;
        Ok(complete)
    }
}

/// Only journal-derived candidate slots need a second proof. Keep digests
/// instead of full rows, and verify all slots with one bounded read per page.
pub(super) struct Candidate {
    pub slot: usize,
    pub key: String,
    pub before: Option<String>,
    seq: u64,
    digest: [u8; 32],
    part: Option<(usize, usize)>,
}

fn digest(message: &Message) -> [u8; 32] {
    Sha256::digest(serde_json::to_vec(message).expect("serializable public fields")).into()
}

impl Candidate {
    pub(super) fn new(
        slot: usize,
        key: String,
        before: &Option<String>,
        hit: &zerus_content_search::Hit,
    ) -> Option<Self> {
        (hit.message.source == "journal").then(|| Self {
            slot,
            key,
            before: before.clone(),
            seq: hit.message.seq,
            digest: digest(&hit.message),
            part: hit.part.as_ref().map(|p| (p.offset, p.total)),
        })
    }

    fn confirms(&self, mut message: Message) -> bool {
        if let Some((offset, total)) = self.part {
            if message.text.len() != total {
                return false;
            }
            let Ok((end, _)) = zerus_content_search::consumer::part_window(&message.text, offset)
            else {
                return false;
            };
            message.text = message.text[offset..end].to_owned();
        }
        digest(&message) == self.digest
    }
}

#[derive(Default)]
pub(super) struct Proof {
    pub accepted: BTreeSet<usize>,
    pub paused: Option<usize>,
    pub replay: BTreeSet<String>,
}

impl Store {
    pub(super) fn prove_activity(
        &self,
        candidates: &[Candidate],
        verified: &std::collections::BTreeMap<String, Option<Value>>,
        budget: &Budget,
        progress: &mut Progress,
        cancel: &AtomicBool,
    ) -> PageResult<Proof> {
        let mut proof = Proof::default();
        if candidates.is_empty() {
            return Ok(proof);
        }
        if !progress.available(budget, cancel) {
            // A row that cannot fit even on a fresh page must not return
            // the same cursor forever. Report unavailable and advance.
            if candidates[0].slot > 0
                || cancel.load(Ordering::Relaxed)
                || Instant::now() >= budget.deadline
            {
                proof.paused = Some(candidates[0].slot);
            }
            return Ok(proof);
        }
        let state = self.directory.parent().ok_or(ReadError::Unavailable)?;
        let Some(reader) = Journal::open(state, budget, progress)? else {
            return Ok(proof);
        };
        let (_, newest) = watch_source::journal_bounds(&reader.db)?;
        let mut input = Vec::new();
        for (i, candidate) in candidates.iter().enumerate() {
            let Some(Some(record)) = verified.get(&candidate.key) else {
                continue;
            };
            let Ok(prior) = earlier(record) else {
                continue;
            };
            let stamp = reader.scope(&candidate.key, record, &prior);
            input.push(json!([i, candidate.key, candidate.seq, stamp]));
        }
        // Verify the exact owner and admitted sequence before requesting any
        // text. A stale v1 cursor, old file, rename or changed clear history
        // cannot grant access to rows in a different timeline.
        let mut owners = self
            .index
            .connection()
            .prepare(
                "SELECT json_extract(r.value,'$[0]'),h.seq
            FROM json_each(?1) r CROSS JOIN sources s ON s.id=json_extract(r.value,'$[1]') AND s.active=1
            LEFT JOIN input_cursors c ON c.source=s.id
            LEFT JOIN activity_heads h ON h.source=c.source AND h.scope=json_extract(r.value,'$[3]')
              AND h.seq=json_extract(c.cursor,'$.seq')",
            )?;
        let mut owned = owners.query([json!(input).to_string()])?;
        let mut rows = Vec::new();
        while let Some(row) = owned.next()? {
            let i: usize = row.get(0)?;
            let candidate = &candidates[i];
            let Some(seq) = row.get::<_, Option<u64>>(1)? else {
                proof.replay.insert(candidate.key.clone());
                continue;
            };
            if seq > newest as u64 {
                proof.replay.insert(candidate.key.clone());
                continue;
            }
            if seq < candidate.seq {
                continue;
            }
            let record = verified[&candidate.key].as_ref().unwrap();
            let Ok(prior) = earlier(record) else {
                continue;
            };
            rows.push(json!([
                i,
                candidate.seq,
                journal::journal_name(record),
                record["conversation_id"],
                prior
            ]));
        }
        // Keyset slots are in query order. Each lookup goes directly to the
        // journal primary key. Never load the body of an unrelated row.
        let mut select = reader.db.prepare("SELECT json_extract(r.value,'$[0]'),octet_length(e.payload),
            CASE WHEN octet_length(e.payload)<=?2 THEN CAST(e.payload AS BLOB) END
            FROM json_each(?1) r CROSS JOIN events e WHERE e.seq=json_extract(r.value,'$[1]')
            AND e.name=json_extract(r.value,'$[2]') AND (e.conversation IS json_extract(r.value,'$[3]')
            OR e.conversation IN (SELECT value FROM json_each(r.value,'$[4]')))")?;
        let mut checked = select.query(params![
            json!(rows).to_string(),
            RECORD_BYTES.min(budget.bytes.saturating_sub(progress.bytes))
        ])?;
        while let Some(row) = checked.next()? {
            let i: usize = row.get(0)?;
            let candidate = &candidates[i];
            let Ok(size) = row.get::<_, usize>(1) else {
                continue;
            };
            if size > RECORD_BYTES || size > budget.bytes {
                continue;
            }
            if !progress.can_read(budget, cancel) || size > budget.bytes - progress.bytes {
                if candidate.slot == 0
                    && !cancel.load(Ordering::Relaxed)
                    && Instant::now() < budget.deadline
                {
                    continue;
                }
                proof.paused = Some(candidate.slot);
                break;
            }
            progress.bytes += size;
            progress.records += 1;
            let bytes = row.get_ref(2)?.as_blob().map_err(unavailable)?;
            let record = verified[&candidate.key].as_ref().unwrap();
            if let Fact::Public(message) =
                project(record, &candidate.key, candidate.seq as i64, bytes)
            {
                if candidate.confirms(message) {
                    proof.accepted.insert(candidate.slot);
                }
            }
        }
        reader.check()?;
        Ok(proof)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::StatementStatus;

    #[test]
    fn one_activity_page_seeks_only_the_requested_range_in_a_busy_fleet() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
            CREATE INDEX events_session ON events(name,conversation,seq);
            WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<50000)
            INSERT INTO events SELECT i,'session-'||(i%10000),'conversation-'||(i%10000),'{}' FROM n;").unwrap();
        let mut statement = db.prepare(SEEK).unwrap();
        let seqs = statement
            .query_map(params!["session-19", "conversation-19", 15000, 2], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(seqs, [20019, 30019]);
        assert_eq!(statement.get_status(StatementStatus::FullscanStep), 0);
        assert_eq!(statement.get_status(StatementStatus::Sort), 0);
        assert!(statement.get_status(StatementStatus::VmStep) < 100);
    }
}
