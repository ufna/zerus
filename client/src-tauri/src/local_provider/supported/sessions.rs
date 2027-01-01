//! Native approval for one session operator. The display bridge is not a
//! scheduler. Each tick is a separate, bounded exchange on a blocking worker.
use super::*;
use std::collections::BTreeSet;
use std::sync::Mutex;
use tauri::Manager;
use zerus_client_core::{ComputerId, MachineMeta};

mod targets;

const MAX_TARGETS: usize = 16;
const RESULT_TEXT_BYTES: u64 = 384;

// Only the inventory for the pinned program can request this disclosure.
// The renderer supplies neither the limit nor its acknowledgement.
fn result_notice(session: &Value) -> Result<Option<String>> {
    let Some(value) = session.get("resultTextBytes") else {
        return Ok(None);
    };
    if value.as_u64() != Some(RESULT_TEXT_BYTES) {
        return Err("invalid");
    }
    Ok(Some(render(&text!(
        "Agents can include a short note (up to %1 bytes) with a result. This provider can save these notes and forward them to other agents without asking again.",
        RESULT_TEXT_BYTES.to_string()
    ))))
}

pub(super) fn valid_selection(value: &Value) -> bool {
    targets::parse(value).is_ok()
}

fn live_peer(app: &AppHandle, alias: &str) -> Option<MachineMeta> {
    app.try_state::<crate::commands::AppState>()?
        .pump()
        .live_machine(&ComputerId::from(alias))
}

static RUNNING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn folder(path: PathBuf) -> Result<(Value, fs::File)> {
    let dir = path.to_str().ok_or("invalid")?;
    if !path.is_absolute() || dir.chars().any(|c| {
        c.is_control() || (c != ' ' && c.is_whitespace()) || matches!(c, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    }) || dir.len() > 4096 || path.canonicalize().map_err(|_| "invalid")?.as_os_str() != path.as_os_str() {
        return Err("invalid");
    }
    // Keep the selected object alive through owner admission. A new
    // directory at the same name cannot reuse its inode during review.
    let handle = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|_| "invalid")?;
    let info = handle.metadata().map_err(|_| "invalid")?;
    if path.canonicalize().map_err(|_| "invalid")?.as_os_str() != path.as_os_str() {
        return Err("invalid");
    }
    Ok((
        json!({"folder":dir, "device":info.dev().to_string(), "inode":info.ino().to_string()}),
        handle,
    ))
}

pub(super) fn review(
    app: &AppHandle,
    mut request: Value,
    digest: &str,
    session: &Value,
    remove: bool,
) -> Result<Option<(Value, Vec<fs::File>)>> {
    let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
    let id = request["id"].as_str().ok_or("invalid")?.to_owned();
    let mut held = Vec::new();
    let lookup = |alias: &str, session: &str| {
        app.try_state::<crate::commands::AppState>()?
            .pump()
            .row_for_session(alias, session)
    };
    let mut selection = None;
    let notice = if remove {
        None
    } else {
        result_notice(session)?
    };
    let (title, pages, accept) = if remove {
        if !matches!(session["phase"].as_str(), Some("ready" | "ended")) {
            return Err("stale");
        }
        (text!("Uninstall this session provider?"),
         vec![render(&text!("Zerus removes this program, its tool connection and the last tool action shown here. Check any unknown result first. Private session records, agent conversations and the original file stay on this computer."))],
         text!("Uninstall"))
    } else {
        if session["phase"] != "ready" {
            return Err("stale");
        }
        let count = session["targets"]
            .as_u64()
            .filter(|n| (1..=MAX_TARGETS as u64).contains(n))
            .ok_or("invalid")?;
        if let Some(raw) = request
            .as_object_mut()
            .and_then(|body| body.remove("targets"))
        {
            let mut plan = targets::parse(&raw)?;
            if plan.len() as u64 != count {
                return Err("invalid");
            }
            targets::verify(&plan, |alias| live_peer(app, alias))?;
            targets::bind(&mut plan, lookup, &mut held)?;
            selection = Some(plan);
        }
        let local = if selection
            .as_ref()
            .is_none_or(|plan| plan.iter().any(targets::Target::shared_local))
        {
            let prompt = if selection
                .as_ref()
                .is_some_and(|plan| plan.iter().any(|t| t.local() && !t.shared_local()))
            {
                text!("Choose the shared folder on this computer")
            } else if selection.is_some() {
                text!("Choose a working folder on this computer")
            } else {
                text!("Choose a working folder for new sessions")
            };
            let Some(file) = app
                .dialog()
                .file()
                .set_title(render(&prompt))
                .set_parent(&window)
                .blocking_pick_folder()
            else {
                return Ok(None);
            };
            let (scope, handle) = folder(file.into_path().map_err(|_| "invalid")?)?;
            held.push(handle);
            Some(scope)
        } else {
            None
        };
        let (scope, pages) = if let Some(plan) = &mut selection {
            let pick = |number: usize| {
                let prompt = text!("Choose a folder for session %1", number.to_string());
                app.dialog()
                    .file()
                    .set_title(render(&prompt))
                    .set_parent(&window)
                    .blocking_pick_folder()
                    .map(|file| file.into_path().map_err(|_| "invalid"))
                    .transpose()
            };
            if !targets::pick_individual(plan, pick, &mut held)? {
                return Ok(None);
            }
            targets::confirmed_scope(plan, local.as_ref(), notice.as_deref())?
        } else {
            let scope = local.ok_or("invalid")?;
            let line = render(&text!("New local Codex sessions"));
            let risk = render(&text!("This Python extension can start agents and send them instructions without asking again. Agents use your current defaults and normal account permissions. They can act outside this folder."));
            let limit = render(&text!("Access ends after 24 hours or 128 operations, including launches. End access in Extensions to stop new work. Existing agents keep running."));
            let message = format!(
                "{line} — {count}\n{}\n\n{risk}\n\n{limit}",
                scope["folder"].as_str().ok_or("invalid")?
            );
            (scope, vec![with_notice(message, notice.as_deref())])
        };
        request["scope"] = scope;
        (
            if selection
                .as_ref()
                .is_some_and(|p| p.iter().any(targets::Target::reusing))
            {
                text!("Allow this extension to use the selected sessions?")
            } else {
                text!("Allow this extension to use new sessions?")
            },
            pages,
            text!("Trust and enable"),
        )
    };
    // Keep every selected session visible. Only the last page can grant
    // access, and all identities are checked again after that decision.
    for (index, message) in pages.iter().enumerate() {
        let last = index + 1 == pages.len();
        let page = if pages.len() == 1 {
            String::new()
        } else {
            format!("  ({}/{})", index + 1, pages.len())
        };
        let confirmed = app
            .dialog()
            .message(format!("{id}{page}\n\n{message}\n\nSHA-256\n{digest}"))
            .title(render(&title))
            .parent(&window)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                if last {
                    render(&accept)
                } else {
                    render(&text!("Next"))
                },
                render(&text!("Cancel")),
            ))
            .blocking_show();
        if !confirmed || crate::main_window(app).is_none() {
            return Ok(None);
        }
    }
    if let Some(plan) = &mut selection {
        targets::verify(plan, |alias| live_peer(app, alias))?;
        targets::bind(plan, lookup, &mut Vec::new())?;
    }
    if notice.is_some() {
        request["resultTextBytes"] = json!(RESULT_TEXT_BYTES.to_string());
    }
    Ok(Some((request, held)))
}

fn with_notice(message: String, notice: Option<&str>) -> String {
    match notice {
        Some(text) => format!("{text}\n\n{message}"),
        None => message,
    }
}

#[test]
fn notes_are_opt_in_by_exact_native_limit_only() {
    assert_eq!(result_notice(&json!({"targets": 3})), Ok(None));
    for bad in [
        json!("384"),
        json!(null),
        json!(false),
        json!(0),
        json!(384.0),
        json!(385),
    ] {
        assert_eq!(
            result_notice(&json!({"resultTextBytes": bad})),
            Err("invalid")
        );
    }
    let notice = result_notice(&json!({"resultTextBytes":384}))
        .unwrap()
        .unwrap();
    assert!(notice.contains("384") && !notice.contains("%1"));
    assert_eq!(with_notice("Folder".into(), None), "Folder");
    assert_eq!(
        with_notice("Folder".into(), Some(&notice)),
        format!("{notice}\n\nFolder")
    );
}

#[test]
fn selected_directory_identity_survives_replacement() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("selected");
    fs::create_dir(&path).unwrap();
    let (scope, handle) = folder(path.clone()).unwrap();
    fs::remove_dir(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(scope["inode"], handle.metadata().unwrap().ino().to_string());
    assert_ne!(scope["inode"], path.metadata().unwrap().ino().to_string());
    let alias = temp.path().join("alias");
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    assert!(folder(alias).is_err());
}

struct Guard(String);
impl Drop for Guard {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

pub(super) fn supervise(root: &Path, list: &Value) {
    let Some(rows) = list["providers"].as_array() else {
        return;
    };
    for row in rows.iter().take(4) {
        if row["session"]["phase"] != "active" || row["enabled"] != true {
            continue;
        }
        let Some(pin) = row["generation"].as_str().filter(|s| hex(s, 32)) else {
            continue;
        };
        if !RUNNING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(pin.to_owned())
        {
            continue;
        }
        let guard = Guard(pin.to_owned());
        let tick = json!({"op":"tick","id":row["id"],"generation":pin});
        let root = root.to_path_buf();
        tauri::async_runtime::spawn(async move {
            let _guard = guard;
            let mut delay = 1;
            loop {
                // Yield to control and display requests. Never share their
                // semaphore with owner IO. The operator rechecks the grant
                // at reservation and again at the actual owner admission.
                let path = root.clone();
                let request = tick.clone();
                let outcome = tokio::task::spawn_blocking(move || exchange(&path, &request)).await;
                delay = match outcome {
                    Ok(Err("stale")) => break,
                    Ok(Ok(reply)) if reply["idle"] == false => 2,
                    Ok(Ok(_)) => 8,
                    _ => (delay * 2).min(60),
                };
                tokio::time::sleep(Duration::from_secs(delay)).await;
            }
        });
    }
}
