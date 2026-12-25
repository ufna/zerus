//! Compatibility for read-only search on old journals without events_session.
//! Build one bounded list of authorized keys for the command. No payloads,
//! schema writes, or per-session scans. Normal journals never enter this path.
use super::*;
use rusqlite::OptionalExtension;

pub(super) fn scope(record: &Value, prior: &Value) -> [u8; 32] {
    Sha256::digest(
        json!([
            record["name"],
            record["run_id"],
            record["conversation_id"],
            record["archive_id"],
            record["backend"],
            record["agent"],
            journal::journal_name(record),
            prior
        ])
        .to_string(),
    )
    .into()
}

type Range = (String, Option<String>);

#[derive(Default)]
pub(super) struct Keys {
    ranges: BTreeMap<Range, Vec<i64>>,
    pub(super) incomplete: bool,
}

impl Keys {
    fn load(db: &Connection, bindings: &[Value]) -> PageResult<Self> {
        let mut allowed = BTreeSet::new();
        for record in bindings {
            if record["backend"] == "dsh" {
                continue;
            }
            let Ok(prior) = earlier(record) else {
                continue;
            };
            let name = journal::journal_name(record);
            for id in std::iter::once(&record["conversation_id"])
                .chain(prior.as_array().into_iter().flatten())
            {
                allowed.insert((
                    name,
                    id.as_str().is_none(),
                    id.as_str().unwrap_or_default().to_owned(),
                ));
            }
        }
        let floor = db
            .query_row(
                "SELECT seq FROM events ORDER BY seq DESC LIMIT 1 OFFSET ?",
                [search::MAX_JOURNAL_ROWS],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let mut keys = Self {
            incomplete: floor.is_some(),
            ..Self::default()
        };
        let mut query = db.prepare(
            "SELECT seq,name,conversation FROM events NOT INDEXED
            WHERE seq>?1 AND (name,conversation IS NULL,COALESCE(conversation,'')) IN
                (SELECT value->>0,value->>1,value->>2 FROM json_each(?2))
            ORDER BY seq DESC LIMIT ?3",
        )?;
        let mut rows = query.query(params![
            floor.unwrap_or(i64::MIN),
            json!(allowed).to_string(),
            search::MAX_JOURNAL_ROWS
        ])?;
        while let Some(row) = rows.next()? {
            keys.ranges
                .entry((row.get(1)?, row.get(2)?))
                .or_default()
                .push(row.get(0)?);
        }
        Ok(keys)
    }

    pub(super) fn before(&self, name: &str, conversation: Option<&str>, bound: i64) -> &[i64] {
        let Some(keys) = self
            .ranges
            .get(&(name.to_owned(), conversation.map(str::to_owned)))
        else {
            return &[];
        };
        &keys[keys.partition_point(|seq| *seq > bound)..]
    }
}

impl Journal {
    pub(in crate::state) fn legacy(state: &Path, bindings: &[Value]) -> PageResult<Option<Self>> {
        let Some(mut reader) = Self::open(state, None, &mut 0)? else {
            return Ok(None);
        };
        for record in bindings {
            if record["backend"] != "dsh" {
                if let Ok(prior) = earlier(record) {
                    reader.authorized.insert(scope(record, &prior));
                }
            }
        }
        let tx = reader.snapshot()?;
        let indexed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema
            WHERE type='index' AND tbl_name='events' AND name='events_session')",
            [],
            |r| r.get(0),
        )?;
        let unindexed = if indexed {
            None
        } else {
            Some(Keys::load(&tx, bindings)?)
        };
        drop(tx);
        reader.unindexed = unindexed;
        reader.check()?;
        Ok(Some(reader))
    }
}

// SQLite resets its retry counter per statement. Share the original 300 ms
// wait across every session and every page of the fallback.
pub(super) fn shared_wait(db: &mut Connection) -> PageResult<()> {
    let mut deadline = None;
    db.busy_handler(Some(move |_| {
        let now = Instant::now();
        let until = *deadline.get_or_insert(now + Duration::from_millis(300));
        if now >= until {
            return false;
        }
        std::thread::sleep((until - now).min(Duration::from_millis(5)));
        true
    }))?;
    Ok(())
}
