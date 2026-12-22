//! Immutable pages. The binding publishes the head only after the pages
//! commit. A failed publication cannot expose a half-written batch, even
//! when the next writer commits on top of the original head.
use super::*;
use rusqlite::{params, Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::time::Duration;

const PAGE: usize = 64 << 10;
const ROWS: usize = 64;
const FRAGMENT: usize = 8 << 10;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn owner(record: &Value) -> String {
    digest(
        json!([
            "session-detail-v1",
            record["session_id"],
            record["conversation_id"]
        ])
        .to_string()
        .as_bytes(),
    )
}

fn valid(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

struct Database {
    db: Connection,
    directory: Directory,
    #[cfg(unix)]
    identity: crate::sqlite_file::Identity,
}

impl Database {
    fn open(owner: &str, write: bool) -> anyhow::Result<Self> {
        let directory = directory(write).map_err(anyhow::Error::msg)?;
        let path = directory.path.join(format!("{owner}.sqlite3"));
        #[cfg(unix)]
        let identity = {
            if write {
                crate::sqlite_file::create(&path)?;
            }
            crate::sqlite_file::private(&path)?
        };
        #[cfg(windows)]
        {
            if write && !path.try_exists()? {
                crate::platform::private_open(
                    std::fs::OpenOptions::new().create_new(true).write(true),
                )
                .open(&path)?;
            }
            directory
                .read_private(path.file_name().unwrap().to_str().unwrap())
                .map_err(anyhow::Error::msg)?;
        }
        let flags = if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        let db = Connection::open_with_flags(&path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        let result = Self {
            db,
            directory,
            #[cfg(unix)]
            identity,
        };
        result.verify(owner)?;
        result.db.busy_timeout(Duration::from_millis(150))?;
        if write {
            result.db.execute_batch("PRAGMA synchronous=FULL;
                CREATE TABLE IF NOT EXISTS pages (id TEXT PRIMARY KEY, body BLOB NOT NULL) WITHOUT ROWID;
                BEGIN IMMEDIATE;")?;
        }
        Ok(result)
    }

    fn verify(&self, _owner: &str) -> anyhow::Result<()> {
        self.directory.verify().map_err(anyhow::Error::msg)?;
        #[cfg(unix)]
        crate::sqlite_file::bind_private(
            &self.db,
            &self.directory.path.join(format!("{_owner}.sqlite3")),
            self.identity,
        )?;
        Ok(())
    }

    fn fetch(&self, id: &str, owner: &str) -> anyhow::Result<Value> {
        anyhow::ensure!(valid(id), "Invalid session detail cursor");
        let body: Vec<u8> = self.db.query_row(
            "SELECT substr(body,1,?2) FROM pages WHERE id=?1",
            params![id, PAGE + 1],
            |row| row.get(0),
        )?;
        anyhow::ensure!(
            body.len() <= PAGE && digest(&body) == id,
            "Session detail checksum mismatch"
        );
        let data: Value = serde_json::from_slice(&body)?;
        anyhow::ensure!(
            data["owner"] == owner && data["rows"].is_array(),
            "Session detail identity mismatch"
        );
        Ok(data)
    }
}

pub(super) struct Pages {
    owner: String,
    head: String,
    db: Option<Database>,
    rows: Vec<Value>,
    bytes: usize,
}

impl Pages {
    pub fn new(record: &Value) -> Self {
        Self {
            owner: owner(record),
            head: string(record, "detail_head").to_owned(),
            db: None,
            rows: Vec::new(),
            bytes: 0,
        }
    }

    pub fn push(&mut self, kind: &str, id: &str, value: &Value) -> anyhow::Result<()> {
        #[derive(serde::Serialize)]
        struct Row<'a> {
            kind: &'a str,
            id: &'a str,
            value: &'a Value,
        }
        let text = serde_json::to_string(&Row { kind, id, value })?;
        if text.len() <= PAGE / 2 {
            return self.entry(serde_json::from_str(&text)?, text.len());
        }
        // Split serialized UTF-8 rather than trimming an unusually large
        // output or child. The newest page must contain the first fragment.
        let key = digest(text.as_bytes());
        let mut end = text.len();
        while end > 0 {
            let mut start = end.saturating_sub(FRAGMENT);
            while !text.is_char_boundary(start) {
                start += 1;
            }
            let piece = json!({"fragment":&text[start..end],"sha256":key,"offset":start,"bytes":text.len()});
            let size = piece.to_string().len();
            self.entry(piece, size)?;
            end = start;
        }
        Ok(())
    }

    fn entry(&mut self, row: Value, bytes: usize) -> anyhow::Result<()> {
        if self.rows.len() == ROWS || self.bytes + bytes + 512 > PAGE {
            self.flush()?;
        }
        self.rows.push(row);
        self.bytes += bytes + 1;
        Ok(())
    }

    fn writer(&mut self) -> anyhow::Result<&Database> {
        if self.db.is_none() {
            let db = Database::open(&self.owner, true)?;
            if !self.head.is_empty() {
                db.fetch(&self.head, &self.owner)?;
            }
            self.db = Some(db);
        }
        Ok(self.db.as_ref().unwrap())
    }

    // Duplicate cold IDs must fail migration even after their first row
    // has left the live window. SQLite can spill this index to disk.
    #[cfg(unix)]
    pub(super) fn begin_roster(&mut self) -> anyhow::Result<()> {
        self.writer()?.db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS seen (id TEXT PRIMARY KEY) WITHOUT ROWID; DELETE FROM seen;")?;
        Ok(())
    }

    #[cfg(unix)]
    pub(super) fn unique(&mut self, id: &str) -> anyhow::Result<()> {
        self.writer()?
            .db
            .prepare_cached("INSERT INTO seen(id) VALUES(?1)")?
            .execute([id])?;
        Ok(())
    }

    fn flush(&mut self) -> anyhow::Result<()> {
        if self.rows.is_empty() {
            return Ok(());
        }
        self.rows.reverse();
        let body =
            serde_json::to_vec(&json!({"owner":self.owner,"next":self.head,"rows":self.rows}))?;
        anyhow::ensure!(body.len() <= PAGE, "Invalid session detail page size");
        let id = digest(&body);
        let owner = self.owner.clone();
        let db = self.writer()?;
        db.db.execute(
            "INSERT OR IGNORE INTO pages(id,body) VALUES(?1,?2)",
            params![id, body],
        )?;
        db.fetch(&id, &owner)?;
        self.head = id;
        self.bytes = 0;
        self.rows.clear();
        Ok(())
    }

    pub fn finish(mut self, record: &mut Value) -> anyhow::Result<()> {
        self.flush()?;
        if let Some(db) = self.db {
            anyhow::ensure!(
                owner(record) == self.owner,
                "Session changed while storing detail"
            );
            db.verify(&self.owner)?;
            db.db.execute_batch("COMMIT")?;
            db.verify(&self.owner)?;
            if !self.head.is_empty() {
                record["detail_head"] = json!(self.head);
            }
        }
        Ok(())
    }
}

pub(super) fn page(record: &Value, cursor: Option<&str>) -> anyhow::Result<Value> {
    let owner = owner(record);
    let head = string(record, "detail_head");
    let mut result = json!({"name":record["name"],"session_id":record["session_id"],
        "conversation_id":record["conversation_id"],"run_id":record["run_id"],"rows":[],"next":null});
    let backup = string(record, "detail_backup_sha256");
    if valid(backup) {
        result["original_sha256"] = json!(backup);
    }
    if head.is_empty() && cursor.is_none() {
        return Ok(result);
    }
    anyhow::ensure!(valid(head), "Session detail is unavailable");
    let db = Database::open(&owner, false)?;
    let mut data = db.fetch(cursor.unwrap_or(head), &owner)?;
    db.verify(&owner)?;
    result["rows"] = data["rows"].take();
    if !string(&data, "next").is_empty() {
        result["next"] = data["next"].take();
    }
    Ok(result)
}
