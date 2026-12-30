//! Private version-one handoffs survive package changes and removal.
//! History and unknown observations are read-only. Only a verified original
//! result can move the corresponding unknown row to a terminal state.
use super::{Error, Record, Result};
use rusqlite::{params, Connection, OpenFlags, Row};
use std::path::Path;
use std::time::Duration;
use zerus_extension_contract::board::{MAX_REVISION, PAGE_SIZE};
#[cfg(any(feature = "bundled-workflows", test))]
use {super::Status, rusqlite::TransactionBehavior, zerus_extension_contract::board::uuid};

const FOLDER: &str = "extension-handoffs-v1";
const FILE: &str = "ledger.sqlite";

fn check(path: &Path, directory: bool) -> Result<()> {
    let m = path.symlink_metadata().map_err(|_| Error::Storage)?;
    if (directory && !m.is_dir()) || (!directory && (!m.is_file() || m.len() == 0)) {
        return Err(Error::Storage);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no arguments.
        if m.uid() != unsafe { libc::geteuid() }
            || m.mode() & 0o077 != 0
            || (!directory && m.nlink() != 1)
        {
            return Err(Error::Storage);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err(Error::Storage);
        }
        if directory {
            zerus_client_core::fsx::ensure_private_dir(path).map_err(|_| Error::Storage)?;
        }
    }
    Ok(())
}

fn open(dir: &Path, mode: OpenFlags) -> Result<Option<Connection>> {
    let folder = dir.join(FOLDER);
    match folder.symlink_metadata() {
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::Storage),
    }
    check(&folder, true)?;
    let path = folder.join(FILE);
    check(&path, false)?;
    let db = Connection::open_with_flags(
        path,
        mode | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::ZERO)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=EXTRA;")?;
    check_version(&db)?;
    Ok(Some(db))
}

fn check_version(db: &Connection) -> Result<()> {
    if db.query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))? != 1 {
        return Err(Error::Storage);
    }
    Ok(())
}

#[cfg(any(feature = "bundled-workflows", test))]
fn encode(record: &Record) -> Result<String> {
    if !record.valid() {
        return Err(Error::Invalid);
    }
    let json = serde_json::to_string(record).map_err(|_| Error::Storage)?;
    if json.len() > 16384 {
        return Err(Error::Limit);
    }
    Ok(json)
}

// Bound each record in SQLite before decoding it. Every index key must
// match the saved original, including the native request / project Task ID.
const SELECT: &str = "SELECT seq,
    CASE WHEN length(CAST(installation AS BLOB))=36 THEN installation END,
    CASE WHEN length(CAST(task AS BLOB)) BETWEEN 1 AND 64 THEN task END, attempt,
    CASE WHEN length(CAST(request AS BLOB))=36 THEN request END,
    CASE WHEN length(CAST(checksum AS BLOB))=64 THEN checksum END,
    CASE WHEN length(CAST(record AS BLOB)) BETWEEN 1 AND 16384 THEN record END FROM handoffs";

fn decode(row: &Row<'_>) -> Result<Record> {
    let text = |i: usize| row.get_ref(i)?.as_str().map_err(|_| Error::Storage);
    let json = text(6)?;
    let record: Record = serde_json::from_str(json).map_err(|_| Error::Storage)?;
    if !record.valid()
        || record.installation != text(1)?
        || record.source.task != text(2)?
        || record.source.attempt != row.get::<_, u32>(3)?
        || record.original.plan.request_id != text(4)?
        || super::super::storage::checksum(json.as_bytes()) != text(5)?
    {
        return Err(Error::Storage);
    }
    Ok(record)
}

/// The caller checks data_version around the export. Release the SQLite
/// cursor for every page before a potentially slow write to the destination.
pub(in super::super) fn export(db: &Connection, output: &mut impl std::io::Write) -> Result<usize> {
    check_version(db)?;
    let high: Option<i64> = db.query_row("SELECT max(seq) FROM handoffs", [], |r| r.get(0))?;
    let Some(high) = high else {
        return Ok(0);
    };
    let high = u64::try_from(high).map_err(|_| Error::Storage)?;
    if !(1..=MAX_REVISION).contains(&high) {
        return Err(Error::Storage);
    }
    let mut count = 0;
    let mut before = high + 1;
    loop {
        let (records, cursor) = page(db, before)?;
        for record in records {
            let mut item = record.public();
            item["kind"] = serde_json::json!("handoff");
            item["board"] =
                serde_json::json!(super::super::board::archive_id(&record.installation)?);
            serde_json::to_writer(&mut *output, &item).map_err(|_| Error::Storage)?;
            output.write_all(b"\n").map_err(|_| Error::Storage)?;
            count += 1;
        }
        let Some(next) = cursor else {
            return Ok(count);
        };
        before = next;
    }
}

pub(in super::super) fn witness_exists(
    db: &Connection,
    request: &str,
    installation: &str,
    task: &str,
    attempt: u32,
) -> Result<bool> {
    check_version(db)?;
    match lookup(db, request) {
        Ok(record) => Ok(record.installation == installation
            && record.source.task == task
            && record.source.attempt == attempt),
        Err(Error::Conflict) => Ok(false),
        Err(error) => Err(error),
    }
}

fn lookup(db: &Connection, request: &str) -> Result<Record> {
    let mut stmt = db.prepare_cached(&format!("{SELECT} WHERE request=?"))?;
    let mut rows = stmt.query([request])?;
    let record = decode(rows.next()?.ok_or(Error::Conflict)?)?;
    if rows.next()?.is_some() {
        return Err(Error::Storage);
    }
    Ok(record)
}

#[cfg(any(feature = "bundled-workflows", test))]
pub(super) fn get(dir: &Path, request: &str) -> Result<Record> {
    if !uuid(request) {
        return Err(Error::Invalid);
    }
    lookup(
        &open(dir, OpenFlags::SQLITE_OPEN_READ_ONLY)?.ok_or(Error::Conflict)?,
        request,
    )
}

#[cfg(any(feature = "bundled-workflows", test))]
pub(super) fn reconcile(dir: &Path, record: &Record, status: Status) -> Result<Record> {
    if record.status != Status::Unknown || !record.valid() {
        return Err(Error::Invalid);
    }
    let request = &record.original.plan.request_id;
    if status == Status::Unknown {
        let current = get(dir, request)?;
        let mut expected = record.clone();
        expected.status = current.status;
        return if current == expected {
            Ok(current)
        } else {
            Err(Error::Conflict)
        };
    }
    let mut db = open(dir, OpenFlags::SQLITE_OPEN_READ_WRITE)?.ok_or(Error::Storage)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = lookup(&tx, request)?;
    let mut next = record.clone();
    next.status = status;
    if current == next {
        return Ok(current);
    }
    if current != *record {
        return Err(Error::Conflict);
    }
    let payload = encode(&next)?;
    if tx.execute(
        "UPDATE handoffs SET record=?,checksum=? WHERE request=?",
        params![
            payload,
            super::super::storage::checksum(payload.as_bytes()),
            request
        ],
    )? != 1
    {
        return Err(Error::Storage);
    }
    tx.commit()?;
    Ok(next)
}

pub(super) fn list(dir: &Path, before: Option<u64>) -> Result<(Vec<Record>, Option<u64>)> {
    if before.is_some_and(|n| !(1..=MAX_REVISION).contains(&n)) {
        return Err(Error::Invalid);
    }
    let Some(db) = open(dir, OpenFlags::SQLITE_OPEN_READ_ONLY)? else {
        return Ok((vec![], None));
    };
    page(&db, before.unwrap_or(MAX_REVISION + 1))
}

fn page(db: &Connection, before: u64) -> Result<(Vec<Record>, Option<u64>)> {
    let mut stmt = db.prepare(&format!("{SELECT} WHERE seq<? ORDER BY seq DESC LIMIT ?"))?;
    let mut rows = stmt.query(params![before as i64, (PAGE_SIZE + 1) as i64])?;
    let mut records = Vec::new();
    let mut cursor = None;
    while let Some(row) = rows.next()? {
        if records.len() == PAGE_SIZE {
            return Ok((records, cursor));
        }
        records.push(decode(row)?);
        let seq: i64 = row.get(0)?;
        if !(1..=MAX_REVISION as i64).contains(&seq) {
            return Err(Error::Storage);
        }
        cursor = Some(seq as u64);
    }
    Ok((records, None))
}

#[cfg(test)]
pub(super) mod fixture {
    use super::*;
    use std::fs;
    const SCHEMA: &str = "
CREATE TABLE handoffs(
    seq INTEGER PRIMARY KEY CHECK(seq BETWEEN 1 AND 9007199254740991),
    installation TEXT NOT NULL, task TEXT NOT NULL, attempt INTEGER NOT NULL,
    request TEXT UNIQUE NOT NULL, record TEXT NOT NULL, checksum TEXT NOT NULL,
    UNIQUE(installation, task, attempt)
) STRICT;
PRAGMA user_version=1;";

    pub(in super::super) fn home() -> super::super::super::tests::ProfileDir {
        super::super::super::tests::ProfileDir::new()
    }

    // Only the test fixture can create or insert a historical row.
    pub(in super::super) fn insert(dir: &Path, record: &Record) -> Result<()> {
        let payload = encode(record)?;
        let folder = dir.join(FOLDER);
        if !folder.exists() {
            let mut options = fs::OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
                fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
                options.mode(0o600);
            }
            #[cfg(windows)]
            zerus_client_core::fsx::ensure_private_dir(&folder).unwrap();
            let path = folder.join(FILE);
            options.create_new(true).write(true).open(&path).unwrap();
            Connection::open(path)?.execute_batch(SCHEMA)?;
        }
        let db = open(dir, OpenFlags::SQLITE_OPEN_READ_WRITE)?.ok_or(Error::Storage)?;
        db.execute(
            "INSERT INTO handoffs(installation,task,attempt,request,record,checksum)
             VALUES(?,?,?,?,?,?)",
            params![
                record.installation,
                record.source.task,
                record.source.attempt,
                record.original.plan.request_id,
                payload,
                super::super::super::storage::checksum(payload.as_bytes())
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_record;
    use super::fixture::{home, insert};
    use super::*;
    use ::uuid::Uuid;
    use std::fs;

    fn rebind(mut row: Record) -> Record {
        row.original.plan = row
            .source
            .draft(&row.title, &Uuid::new_v4().to_string())
            .plan(3)
            .unwrap();
        row.original.intent.plan = row.original.plan.reference().unwrap();
        assert!(row.valid());
        row
    }

    #[test]
    fn original_receipt_survives_reopen_and_conflicting_checks() {
        let home = home();
        let dir = home.path();
        let row = test_record();
        let request = &row.original.plan.request_id;
        assert_eq!(list(dir, None).unwrap(), (vec![], None));
        assert_eq!(get(dir, request), Err(Error::Conflict));
        assert!(!dir.join(FOLDER).exists());
        insert(dir, &row).unwrap();
        assert_eq!(get(dir, request).unwrap(), row);
        let saved = reconcile(dir, &row, Status::Queued).unwrap();
        assert_eq!(saved.status, Status::Queued);
        assert_eq!(reconcile(dir, &row, Status::Queued).unwrap(), saved);
        assert_eq!(reconcile(dir, &row, Status::Unknown).unwrap(), saved);
        assert_eq!(reconcile(dir, &row, Status::Created), Err(Error::Conflict));
        assert_eq!(reconcile(dir, &saved, Status::Unknown), Err(Error::Invalid));
        assert_eq!(get(dir, request).unwrap(), saved);
    }

    #[test]
    fn failure_to_commit_a_result_preserves_the_original_as_unknown() {
        let home = home();
        let dir = home.path();
        let row = test_record();
        insert(dir, &row).unwrap();
        let db = open(dir, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .unwrap()
            .unwrap();
        db.execute_batch(
            "CREATE TRIGGER blocked AFTER UPDATE ON handoffs
            BEGIN SELECT RAISE(ABORT,'failed settlement'); END;",
        )
        .unwrap();
        assert_eq!(reconcile(dir, &row, Status::Queued), Err(Error::Storage));
        assert_eq!(get(dir, &row.original.plan.request_id).unwrap(), row);
        db.execute_batch("DROP TRIGGER blocked").unwrap();
        reconcile(dir, &row, Status::Queued).unwrap();
    }

    #[test]
    fn terminal_results_are_bound_to_the_exact_saved_original() {
        let home = home();
        let dir = home.path();
        for status in [Status::Created, Status::Refused] {
            let mut row = test_record();
            row.source.task = format!("t{}", usize::from(status == Status::Created));
            let row = rebind(row);
            insert(dir, &row).unwrap();
            let mut other = row.clone();
            other.original.intent.facts = "f".repeat(64);
            assert!(other.valid());
            assert_eq!(reconcile(dir, &other, status), Err(Error::Conflict));
            reconcile(dir, &row, status).unwrap();
            assert_eq!(
                get(dir, &row.original.plan.request_id).unwrap().status,
                status
            );
        }
    }

    #[test]
    fn rows_added_by_an_older_client_cannot_shift_a_page_in_progress() {
        let home = home();
        let dir = home.path();
        let add = |i| {
            let mut row = test_record();
            row.source.task = format!("item-{i}");
            insert(dir, &rebind(row)).unwrap();
        };
        for i in 0..=PAGE_SIZE {
            add(i);
        }
        let (page, next) = list(dir, None).unwrap();
        assert_eq!(page.len(), PAGE_SIZE);
        assert_eq!(page[0].source.task, format!("item-{PAGE_SIZE}"));
        assert!(next.is_some());
        add(PAGE_SIZE + 1);
        let (end, next) = list(dir, next).unwrap();
        assert_eq!(end.len(), 1);
        assert_eq!(end[0].source.task, "item-0");
        assert_eq!(next, None);
        assert_eq!(list(dir, Some(0)), Err(Error::Invalid));
        assert_eq!(list(dir, Some(MAX_REVISION + 1)), Err(Error::Invalid));
    }

    #[test]
    fn export_releases_each_page_before_writing_and_keeps_the_original_ceiling() {
        struct Sink<'a> {
            dir: &'a Path,
            added: bool,
        }
        impl std::io::Write for Sink<'_> {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                if !self.added {
                    insert(self.dir, &test_record()).unwrap();
                    self.added = true;
                }
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let home = home();
        let dir = home.path();
        for _ in 0..=PAGE_SIZE {
            insert(dir, &test_record()).unwrap();
        }
        let db = open(dir, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .unwrap();
        let mut output = Sink { dir, added: false };
        assert_eq!(export(&db, &mut output).unwrap(), PAGE_SIZE + 1);
        assert!(output.added);
        assert_eq!(export(&db, &mut output).unwrap(), PAGE_SIZE + 2);
    }

    #[test]
    fn corrupt_or_lost_entries_cannot_be_reinitialized_during_recovery() {
        let home = home();
        let dir = home.path();
        let mut row = test_record();
        row.original.plan.team = Uuid::new_v4().to_string();
        assert_eq!(insert(dir, &row), Err(Error::Invalid));
        assert!(!dir.join(FOLDER).exists());
        let row = test_record();
        insert(dir, &row).unwrap();
        let db = open(dir, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .unwrap()
            .unwrap();
        db.execute("UPDATE handoffs SET checksum='damaged'", [])
            .unwrap();
        assert_eq!(list(dir, None), Err(Error::Storage));
        assert_eq!(reconcile(dir, &row, Status::Queued), Err(Error::Storage));
        db.execute("UPDATE handoffs SET record=hex(zeroblob(9000))", [])
            .unwrap();
        assert_eq!(get(dir, &row.original.plan.request_id), Err(Error::Storage));
        drop(db);
        fs::remove_file(dir.join(FOLDER).join(FILE)).unwrap();
        assert_eq!(list(dir, None), Err(Error::Storage));
        assert_eq!(get(dir, &row.original.plan.request_id), Err(Error::Storage));
        assert!(!dir.join(FOLDER).join(FILE).exists());
    }

    #[cfg(unix)]
    #[test]
    fn private_single_link_file_and_real_directory_are_required() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let home = home();
        let dir = home.path();
        let folder = dir.join(FOLDER);
        let file = folder.join(FILE);
        let row = test_record();
        insert(dir, &row).unwrap();
        let link = dir.join("other");
        fs::hard_link(&file, &link).unwrap();
        assert_eq!(list(dir, None), Err(Error::Storage));
        fs::remove_file(&link).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(list(dir, None), Err(Error::Storage));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(&folder, &link).unwrap();
        symlink(&link, &folder).unwrap();
        assert_eq!(list(dir, None), Err(Error::Storage));
    }
}
