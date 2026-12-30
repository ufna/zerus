//! Native-only export. Never open the package writer, finish a checkpoint,
//! migrate a board or ask a team to refresh a receipt while making a copy.
use super::{background, board, handoff, Error, Packages, Result};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::json;
use std::fs;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::Mutex;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

static EXPORT: Mutex<()> = Mutex::new(());

#[derive(Default, Debug, Serialize)]
pub struct Summary {
    boards: usize,
    events: usize,
    handoffs: usize,
}

#[tauri::command]
pub async fn extension_planner_export(
    app: AppHandle,
    window: tauri::Webview,
    identity: State<'_, crate::identity::Identity>,
    packages: State<'_, Packages>,
) -> Result<Option<Summary>> {
    if window.label() != crate::MAIN_WINDOW
        || !identity.is_switch()
        || crate::actions::blocked()
        || std::env::var_os("ZERUS_CLIENT_REPLAY").is_some_and(|s| !s.is_empty())
    {
        return Err(Error::Permissions);
    }
    let packages = packages.inner().clone();
    let parent = crate::main_window(&app);
    background(move || {
        let _guard = EXPORT.try_lock().map_err(|_| Error::Busy)?;
        let mut dialog = app
            .dialog()
            .file()
            .set_file_name("zerus-planner-history.jsonl")
            .add_filter("JSON Lines", &["jsonl"]);
        if let Some(window) = &parent {
            dialog = dialog.set_parent(window);
        }
        let Some(file) = dialog.blocking_save_file() else {
            return Ok(None);
        };
        save(&packages, &file.into_path().map_err(|_| Error::Storage)?).map(Some)
    })
    .await
}

fn private(path: &Path, directory: bool) -> Result<bool> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if directory && e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(Error::Storage),
    };
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(Error::Storage);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no arguments.
        if meta.uid() != unsafe { libc::geteuid() }
            || meta.mode() & 0o077 != 0
            || (!directory && meta.nlink() != 1)
        {
            return Err(Error::Storage);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err(Error::Storage);
        }
    }
    Ok(true)
}

fn reader(path: &Path) -> Result<Connection> {
    private(path, false)?;
    // These stores use rollback journals. Refuse WAL databases before
    // SQLite can create a shared-memory file beside the original.
    let mut header = [0; 20];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .map_err(|_| Error::Storage)?;
    if header[18..] != [1, 1] {
        return Err(Error::Storage);
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(std::time::Duration::ZERO)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    Ok(db)
}

fn version(db: &Connection) -> Result<i64> {
    Ok(db.query_row("PRAGMA data_version", [], |r| r.get(0))?)
}

pub(super) fn save(packages: &Packages, path: &Path) -> Result<Summary> {
    if !path.is_absolute() || path.extension().is_none_or(|s| s != "jsonl") {
        return Err(Error::Invalid);
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::Invalid)?)
        .map_err(|_| Error::Storage)?;
    let mut output = BufWriter::new(file.as_file_mut());
    let summary = stream(packages, &mut output)?;
    output.flush().map_err(|_| Error::Storage)?;
    drop(output);
    file.as_file().sync_all().map_err(|_| Error::Storage)?;
    file.persist_noclobber(path).map_err(|_| Error::Storage)?;
    Ok(summary)
}

fn stream(packages: &Packages, output: &mut impl Write) -> Result<Summary> {
    let root = packages.live_directory()?;
    writeln!(
        output,
        "{}",
        json!({"kind":"zerus-planner-history","schema":1})
    )
    .map_err(|_| Error::Storage)?;
    let mut summary = Summary::default();
    let (digest, mut inventory) = packages.archive_inventory()?;
    let folder = root.join("extension-handoffs-v1");
    let ledger = if private(&folder, true)? {
        Some(reader(&folder.join("ledger.sqlite"))?)
    } else {
        None
    };
    let original = ledger.as_ref().map(version).transpose()?;
    let boards = root.join("extension-boards-v1");
    if private(&boards, true)? {
        // Stream retained installations too, even after package removal.
        // Never hold the package lock or accumulate a directory in memory.
        for entry in fs::read_dir(boards).map_err(|_| Error::Storage)? {
            let path = entry.map_err(|_| Error::Storage)?.path();
            if path.extension().is_none_or(|s| s != "sqlite") {
                continue;
            }
            let key = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| board::uuid(s))
                .ok_or(Error::Storage)?;
            let id = inventory.remove(key);
            let db = reader(&path)?;
            let initial = version(&db)?;
            if let Some(count) = board::export(&db, ledger.as_ref(), key, id.as_deref(), output)? {
                summary.boards += 1;
                summary.events += count;
            }
            if initial != version(&db)? {
                return Err(Error::Busy);
            }
        }
    }
    if !inventory.is_empty() {
        return Err(Error::Storage);
    }
    if let Some(db) = &ledger {
        summary.handoffs = handoff::export(db, output)?;
    }
    if ledger.as_ref().map(version).transpose()? != original
        || private(&folder, true)? != ledger.is_some()
        || packages.archive_inventory()?.0 != digest
    {
        return Err(Error::Busy);
    }
    writeln!(output, "{}", json!({"kind":"summary","counts":summary}))
        .map_err(|_| Error::Storage)?;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    struct DuringExport {
        database: Connection,
        changed: bool,
    }

    impl Write for DuringExport {
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if !self.changed && data.windows(6).any(|s| s == b"\"plan\"") {
                self.changed = true;
                // This needs a writer lock. Holding a read cursor through
                // output would refuse it and delay normal work on the board.
                self.database
                    .execute(
                        "UPDATE team_state SET package_revision=NULL,sponsor=NULL",
                        [],
                    )
                    .unwrap();
            }
            Ok(data.len())
        }
    }

    #[test]
    fn concurrent_disarm_can_commit_and_invalidates_the_read() {
        let home = super::super::tests::ProfileDir::new();
        let root = home.path();
        let packages = Packages::new(root, false);
        let id = uuid::Uuid::new_v4().to_string();
        board::provision(root, &id).unwrap();
        let path = root
            .join("extension-boards-v1")
            .join(format!("{id}.sqlite"));
        let db = Connection::open(path).unwrap();
        db.busy_timeout(std::time::Duration::ZERO).unwrap();
        db.execute_batch("CREATE TABLE team_state(singleton INTEGER, plan TEXT, package_revision INTEGER, sponsor TEXT);
            INSERT INTO team_state VALUES(1,'{\"tasks\":[],\"members\":[]}',4,'owner');
            CREATE TABLE team_events(revision INTEGER PRIMARY KEY);
            PRAGMA user_version=4;").unwrap();
        let mut writer = DuringExport {
            database: db,
            changed: false,
        };
        let result = stream(&packages, &mut writer);
        assert!(writer.changed, "export did not reach the plan ({result:?})");
        assert_eq!(result.unwrap_err(), Error::Busy);
    }
}
