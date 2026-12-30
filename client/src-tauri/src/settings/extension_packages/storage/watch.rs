//! A separate CLI process can publish while the window retains focus.
//! Observe the single JSON path only. Readers still validate every snapshot.
use super::Packages;
use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, SystemTime};
use tauri::Emitter;

#[derive(Debug, PartialEq, Eq)]
struct FileStamp {
    #[cfg(unix)]
    identity: (u64, u64),
    modified: Option<SystemTime>,
    len: u64,
}

// Missing and unreadable paths are distinct, stable observations. Never
// follow a replacement symlink or open the file, lock or checkpoint.
type Stamp = Result<FileStamp, ErrorKind>;

fn sample(path: &Path) -> Stamp {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let meta = path.symlink_metadata().map_err(|error| error.kind())?;
    Ok(FileStamp {
        #[cfg(unix)]
        identity: (meta.dev(), meta.ino()),
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

#[derive(Default)]
struct Watch {
    last: Option<Stamp>,
    settling: bool,
}

impl Watch {
    fn invalidate(&mut self, stamp: Stamp) -> bool {
        if self.last.as_ref() != Some(&stamp) {
            self.last = Some(stamp);
            self.settling = true;
            return false;
        }
        // Include the first stable sample. A renderer may have read before
        // the first background stat and a writer could have won that race.
        std::mem::take(&mut self.settling)
    }
}

impl Packages {
    pub(crate) fn watch(&self, app: tauri::AppHandle) {
        let path = self.path.clone();
        let packages = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut watch = Watch::default();
            let mut refresh = false;
            loop {
                let file = path.clone();
                let Ok(stamp) = tauri::async_runtime::spawn_blocking(move || sample(&file)).await
                else {
                    return;
                };
                if watch.invalidate(stamp) {
                    refresh = true;
                    let _ = app.emit_to(crate::MAIN_WINDOW, "extension-packages-changed", ());
                }
                // Fence retained v4 databases on startup and package
                // changes. Retry lock contention off the UI thread.
                if refresh && !watch.settling {
                    let p = packages.clone();
                    match tauri::async_runtime::spawn_blocking(move || p.retire_planners()).await {
                        Ok(Ok(())) => refresh = false,
                        Ok(Err(super::Error::Busy)) => (),
                        _ => {
                            eprintln!("Could not retire all legacy extension plans. Check local storage before downgrading.");
                            refresh = false;
                        }
                    }
                }
                // The atomic rename precedes sealing the checkpoint and
                // releasing the writer lock. Coalesce successive commands.
                tokio::time::sleep(if watch.settling {
                    Duration::from_millis(200)
                } else {
                    Duration::from_secs(2)
                })
                .await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::extension_packages::tests::ProfileDir;

    #[test]
    fn startup_replacement_and_deletion_invalidate_once_after_stabilizing() {
        let dir = ProfileDir::new();
        let path = dir.path().join("packages.json");
        let mut watch = Watch::default();
        let mut changed = || watch.invalidate(sample(&path));
        assert!(!changed());
        assert!(changed());
        assert!(!changed());
        std::fs::write(&path, b"one").unwrap();
        assert!(!changed());
        std::fs::write(&path, b"second").unwrap();
        assert!(!changed());
        assert!(changed());
        assert!(!changed());
        #[cfg(unix)]
        {
            // Same mtime and length. Only the inode identifies publication.
            let next = dir.path().join("next");
            let modified = path.metadata().unwrap().modified().unwrap();
            std::fs::write(&next, b"third!").unwrap();
            std::fs::File::open(&next)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            std::fs::rename(next, &path).unwrap();
            assert!(!changed());
            assert!(changed());
            assert!(!changed());
        }
        std::fs::remove_file(&path).unwrap();
        assert!(!changed());
        assert!(changed());
        assert!(!changed());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
