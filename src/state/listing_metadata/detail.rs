//! Only the resident worker schedules conversions. A scan, page read or
//! display diagnostic in a CLI/GUI process has no migration side effects.
use super::*;
use std::sync::mpsc::{sync_channel, SyncSender};

type Hint = (String, String);
thread_local! {
    static SENDER:std::cell::OnceCell<SyncSender<Hint>>=const {std::cell::OnceCell::new()};
}

pub(super) fn schedule(key: &Key, stamp: &str) {
    if key.0.contains('/') && !key.0.starts_with("sessions/") {
        return;
    }
    SENDER.with(|slot| {
        if let Some(tx) = slot.get() {
            // Reconciliation revisits a saturated queue on its next lap.
            let _ = tx.try_send((key.0.clone(), stamp.to_owned()));
        }
    });
}

pub(super) fn start(root: &Path, executable: &Path, binary: Option<crate::platform::FileIdentity>) {
    let (tx, rx) = sync_channel::<Hint>(16);
    let path = root.to_path_buf();
    let executable = executable.to_path_buf();
    let spawn = std::thread::Builder::new()
        .name("session-detail".into())
        .spawn(move || {
            let current = || {
                enabled(&path)
                    && crate::platform::canonical(storage::root()).ok().as_ref() == Some(&path)
                    && crate::platform::FileIdentity::at(&executable)
                        .ok()
                        .map(|v| v.0)
                        == binary
            };
            let mut recent = std::collections::VecDeque::new();
            for hint in rx {
                if !current() {
                    break;
                }
                if recent
                    .iter()
                    .any(|(key, until)| key == &hint && Instant::now() < *until)
                {
                    continue;
                }
                let _ = session_detail::migration::migrate(&hint.0, current);
                if recent.len() == 64 {
                    recent.pop_front();
                }
                recent.push_back((hint, Instant::now() + Duration::from_secs(60)));
            }
        });
    if spawn.is_ok() {
        SENDER.with(|slot| {
            let _ = slot.set(tx);
        });
    }
}
