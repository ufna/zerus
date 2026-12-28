//! Native locators share the owner's verified connection. No locator
//! transaction or cursor can span a canonical write or a scan step.
use super::*;

impl Store {
    /// Only the writer uses these three facts together. Check the scope and
    /// epoch once inside the same read transaction as both indexed lookups.
    /// Reservation still validates the current revision in its own transaction.
    pub(crate) fn native_write_base(
        &mut self,
        src: &Source,
    ) -> Result<(Option<Snapshot>, bool, String)> {
        let tx = self.db.unchecked_transaction()?;
        let epoch = self.stamp()?.epoch;
        self.work.source_reads += 1;
        let current = self.read_snapshot(src)?;
        let pending = self.read_pending(src)?.is_some();
        tx.commit()?;
        Ok((current, pending, epoch))
    }

    fn locations<T>(&self, action: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        ensure!(
            self.db.is_autocommit(),
            "Process locator inside a transaction"
        );
        // Preserve the locator's fail-fast behavior even under contention.
        self.db.busy_timeout(Duration::ZERO)?;
        let result = action(&self.db);
        self.db.busy_timeout(STORE_WAIT)?;
        result
    }

    pub(crate) fn init_native_locations(&self) -> Result<()> {
        self.locations(|db| {
            db.execute_batch("PRAGMA max_page_count=131072;")?;
            db.execute_batch("CREATE TABLE IF NOT EXISTS process_native_locations(source TEXT PRIMARY KEY,location TEXT NOT NULL);")?;
            Ok(())
        })
    }

    pub(crate) fn note_native_location(&self, source: &Source, location: &str) -> Result<()> {
        ensure!(
            location.len() <= 256 && !location.contains(['\n', '\r', '\\']),
            "Invalid source locator"
        );
        let key = source.encoded()?;
        self.locations(|db| {
            let old: Option<String> = db.query_row(
                "SELECT CASE WHEN length(CAST(location AS BLOB))<=256 THEN location ELSE NULL END
                 FROM process_native_locations INDEXED BY sqlite_autoindex_process_native_locations_1
                 WHERE source=?1", [&key], |r| r.get(0)
            ).optional()?;
            if old.as_deref() != Some(location) {
                db.execute(
                    "INSERT INTO process_native_locations VALUES(?1,?2)
                            ON CONFLICT(source) DO UPDATE SET location=excluded.location",
                    params![key, location],
                )?;
            }
            Ok(())
        })
    }

    pub(crate) fn native_locations_after(
        &self,
        after: &str,
    ) -> Result<Vec<(String, Option<String>)>> {
        self.locations(|db| {
            let mut query = db.prepare(
                "SELECT substr(source,1,513),
                        CASE WHEN length(CAST(location AS BLOB))<=256 THEN location ELSE NULL END
                 FROM process_native_locations INDEXED BY sqlite_autoindex_process_native_locations_1
                 WHERE source>?1 ORDER BY source LIMIT 128"
            )?;
            let input = query.query_map([after], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?;
            let mut rows = Vec::new();
            let mut bytes = 0;
            for row in input {
                let row = row?;
                let size = row.0.len() + row.1.as_ref().map_or(0, String::len);
                if bytes + size > PAGE_BYTES {
                    break;
                }
                bytes += size;
                rows.push(row);
            }
            Ok(rows)
        })
    }
}
