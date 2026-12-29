//! Host adapter for durable Activity receipts and batched proof before publication.
use super::*;
use activity_pages::{earlier, Ack, Fact, Journal, PageResult, ReadError};
use std::collections::BTreeSet;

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
        let Some(mut reader) = Journal::indexed(state, budget.deadline, &mut progress.files)?
        else {
            if cursor.seq != 0 {
                return Err(ReadError::Unavailable);
            }
            return Ok(true);
        };
        // Keep v1's strict cursor JSON intact. An old writer, a different
        // journal file or a changed conversation set requires bounded replay.
        let saved: Option<String> = self
            .index
            .connection()
            .query_row(
                "SELECT scope FROM activity_heads WHERE source=?1 AND seq=?2",
                params![key, cursor.seq],
                |row| row.get(0),
            )
            .optional()?;
        let mut grant = reader.index_grant(record, key, cancel, cursor.seq, saved.as_deref())?;
        let mut malformed = 0;
        let mut oversized = 0;
        let outcome = grant.dispatch(
            budget.records - progress.records,
            budget.bytes - progress.bytes,
            |fact| {
                if progress.records >= budget.records {
                    return Ok(Ack::Retry);
                }
                match fact {
                    Fact::Public(message, _) => {
                        if self
                            .deliver(key, message, budget, progress, cancel)
                            .map_err(|_| ReadError::Unavailable)?
                            == Flow::Stop
                        {
                            return Ok(Ack::Retry);
                        }
                    }
                    other => {
                        malformed += usize::from(matches!(other, Fact::Malformed));
                        oversized += usize::from(matches!(other, Fact::Oversize));
                        progress.records += 1;
                    }
                }
                Ok(Ack::Advance)
            },
        );
        progress.bytes += grant.bytes_read();
        let page = outcome?;
        let (seq, scope, replay) = grant.checkpoint();
        if replay {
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
        if malformed + oversized > 0 {
            cursor.incomplete = true;
            progress.errors.push(format!(
                "Activity gap ({malformed} malformed, {oversized} oversized)"
            ));
        }
        self.step_open().map_err(|_| ReadError::Unavailable)?;
        if cursor.seq != seq || replay {
            self.index.connection().execute(
                "INSERT INTO activity_heads(source,seq,scope) VALUES(?,?,?) ON CONFLICT(source)
                 DO UPDATE SET seq=excluded.seq,scope=excluded.scope",
                params![key, seq, scope],
            )?;
        }
        cursor.seq = seq;
        Ok(!page.more)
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
        context: Option<&mut [Value]>,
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
        let Some(reader) = Journal::indexed(state, budget.deadline, &mut progress.files)? else {
            return Ok(proof);
        };
        let snapshot = reader.snapshot()?;
        let (_, newest) = watch_source::journal_bounds(&snapshot)?;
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
        let mut select = snapshot.prepare("SELECT json_extract(r.value,'$[0]'),octet_length(e.payload),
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
            let bytes = row
                .get_ref(2)?
                .as_blob()
                .map_err(|_| ReadError::Unavailable)?;
            let record = verified[&candidate.key].as_ref().unwrap();
            if let Fact::Public(message, _) = activity_pages::indexed_fact(
                record,
                &candidate.key,
                candidate.seq as i64,
                bytes,
                cancel,
            ) {
                if candidate.confirms(message) {
                    proof.accepted.insert(candidate.slot);
                }
            }
        }
        if let Some(results) = context {
            let mut reads = search::context::Reads {
                bytes: budget.bytes.saturating_sub(progress.bytes),
                records: budget.records.saturating_sub(progress.records),
                deadline: budget.deadline,
            };
            for candidate in candidates {
                if !reads.available() || cancel.load(Ordering::Relaxed) { break; }
                if proof.accepted.contains(&candidate.slot) {
                    let hit = &mut results[candidate.slot];
                    let record = verified[&candidate.key].as_ref().unwrap();
                    if let Ok(window) = reads.journal(&snapshot, record, hit) {
                        window.attach(hit);
                    }
                }
            }
            progress.bytes = budget.bytes - reads.bytes;
            progress.records = budget.records - reads.records;
        }
        reader.check()?;
        Ok(proof)
    }
}
