//! A local tool needs separate native consent to supervise new sessions.
//! Display requests never select a program, grant or working directory.
use serde_json::{json, Value};
use tauri::AppHandle;

type Result<T> = std::result::Result<T, &'static str>;

#[tauri::command]
pub async fn local_provider(app: AppHandle, request: Value) -> Result<Value> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if !replay() {
        return supported::manage(app, request).await;
    }
    let _ = app;
    if request == json!({"op":"list"}) {
        Ok(json!({"available":false,"reason":"platform","providers":[]}))
    } else {
        Err("unavailable")
    }
}

pub(super) async fn display(app: &AppHandle, request: Value) -> Result<Value> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if !replay() {
        return supported::display(app, request).await;
    }
    let _ = app;
    if request == json!({"op":"list"}) {
        Ok(json!({"providers":[]}))
    } else {
        Err("unavailable")
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn replay() -> bool {
    std::env::var_os("ZERUS_CLIENT_REPLAY").is_some_and(|s| !s.is_empty())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod supported {
    use super::*;
    use crate::native_text::render;
    use std::fs;
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::time::Duration;
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    use tokio::sync::Semaphore;
    use zerus_client_core::{
        actions::{Exit, Invocation},
        run::run_isolated_limited,
        text,
    };

    // Serialize the short local exchanges, never an open picker or confirmation.
    static EXCHANGE: Semaphore = Semaphore::const_new(1);
    static ENROLL: Semaphore = Semaphore::const_new(1);
    static REVOKE: Semaphore = Semaphore::const_new(4);
    static DIALOG: Semaphore = Semaphore::const_new(1);
    const UNAVAILABLE: &str = "unavailable";
    // The picker bounds the file before reading. The embedded installer
    // enforces the smaller display-only limit after validating the header.
    const MAX_SOURCE: u64 = 512 * 1024;
    const PYTHON: &str = "/usr/bin/python3";

    mod sessions;
    mod tools;

    fn directory(app: &AppHandle) -> PathBuf {
        crate::data_dir(app).join("local-providers-v1")
    }

    fn program_available() -> bool {
        #[cfg(target_os = "macos")]
        if !Path::new("/Applications/Xcode.app/Contents/Developer/usr/bin/python3").is_file()
            && !Path::new("/Library/Developer/CommandLineTools/usr/bin/python3").is_file()
        {
            // Avoid an operating system developer tools install prompt.
            return false;
        }
        Path::new(PYTHON).is_file()
    }

    // Keep this payload independent of the source SDK, simulation and
    // example programs. Guest bytes only enter through a reviewed installation.
    fn stage_operator(root: &Path) -> Result<()> {
        let package = root.join("provider_lab");
        fs::create_dir(&package).map_err(|_| "store")?;
        fs::write(package.join("__init__.py"), []).map_err(|_| "store")?;
        macro_rules! stage {
            ($($file:literal),+) => {
                $(fs::write(package.join($file),
                    include_bytes!(concat!("../../../scripts/extensions/provider_lab/",$file))
                ).map_err(|_| "store")?;)+
            }
        }
        stage!("channel.py", "protocol.py", "desktop.py", "views.py");
        stage!(
            "checkpoint.py",
            "session_desktop.py",
            "session_events.py",
            "session_host.py",
            "session_renewal.py",
            "session_update.py",
            "session_views.py"
        );
        #[cfg(target_os = "macos")]
        stage!("mac_worker.py");
        Ok(())
    }

    // Only the embedded operator is on this import path. It reads a single
    // request from stdin and stages the selected program in a separate worker.
    fn exchange(root: &Path, request: &Value) -> Result<Value> {
        exchange_with(root, request, &zerus_client_core::default_hgs())
    }

    fn exchange_with(root: &Path, request: &Value, owner: &Path) -> Result<Value> {
        if !program_available() {
            return Err(UNAVAILABLE);
        }
        let kit = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .map_err(|_| "store")?;
        let tmp = kit.path().to_str().ok_or("store")?;
        stage_operator(kit.path())?;
        let args = vec![
            "-ISB".into(),
            "-c".into(),
            "import sys; sys.path.insert(0,sys.argv.pop(1)); from provider_lab.session_desktop import main; main()".into(),
            tmp.into(),
            root.to_str().ok_or("store")?.to_owned(),
            owner.to_str().ok_or(UNAVAILABLE)?.to_owned(),
        ];
        let owner_call = matches!(
            request["op"].as_str(),
            Some("enable" | "renew" | "disable" | "tick")
        );
        let invocation = Invocation {
            args,
            stdin: Some(serde_json::to_vec(request).map_err(|_| "invalid")?),
            timeout: Duration::from_secs(if owner_call { 95 } else { 23 }),
            request_id: None,
        };
        let mut environment = vec![("TMPDIR", tmp)];
        // The trusted owner CLI needs its real profile and a persistent temp
        // location. Guest processes always start with a cleared environment.
        let parent;
        if owner_call {
            parent = std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                .filter(|(k, _)| owner_variable(k))
                .collect::<Vec<_>>();
            environment = parent
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
        }
        let response = run_isolated_limited(Path::new(PYTHON), &invocation, &environment, 131_072);
        result(request, response.ok())
    }

    fn owner_variable(name: &str) -> bool {
        name.starts_with("HGS_")
            || name.starts_with("XDG_")
            || name.starts_with("LC_")
            || matches!(
                name,
                "HOME"
                    | "PATH"
                    | "USER"
                    | "LOGNAME"
                    | "SHELL"
                    | "LANG"
                    | "TERM"
                    | "DISPLAY"
                    | "WAYLAND_DISPLAY"
                    | "DBUS_SESSION_BUS_ADDRESS"
                    | "TMPDIR"
                    | "CODEX_HOME"
                    | "TMUX_TMPDIR"
                    | "SSH_AUTH_SOCK"
            )
    }

    fn interrupted(request: &Value) -> &'static str {
        match request["op"].as_str() {
            Some("add" | "enable" | "renew" | "disable" | "remove") => "unknown",
            _ => UNAVAILABLE,
        }
    }

    fn result(request: &Value, response: Option<Exit>) -> Result<Value> {
        let missing = interrupted(request);
        let Some(Exit::Code {
            code: 0,
            stdout,
            stderr,
        }) = response
        else {
            return Err(missing);
        };
        if !stderr.is_empty() {
            return Err(missing);
        }
        let mut reply: Value = serde_json::from_slice(&stdout).map_err(|_| missing)?;
        if reply.as_object().is_none_or(|fields| fields.len() != 1) {
            return Err(missing);
        }
        if let Some(ok) = reply.get_mut("ok") {
            return Ok(ok.take());
        }
        Err(match reply["error"].as_str() {
            Some("busy") => "busy",
            Some("invalid") => "invalid",
            Some("stale") => "stale",
            Some("limit") => "limit",
            Some("duplicate") => "duplicate",
            Some("store") => "store",
            Some("unavailable") => UNAVAILABLE,
            Some("destination") => "destination",
            Some("settings_unsupported") => "settings_unsupported",
            _ => missing,
        })
    }

    async fn call(root: &Path, request: Value) -> Result<Value> {
        // A slow SSH route must not occupy the display lane or prevent
        // revocation of a different installation. The registry serializes
        // admissions before releasing its lock for owner I/O.
        let lane = match request["op"].as_str() {
            Some("enable" | "renew") => &ENROLL,
            Some("disable") => &REVOKE,
            _ => &EXCHANGE,
        };
        let permit = tokio::time::timeout(Duration::from_secs(12), lane.acquire())
            .await
            .map_err(|_| "busy")?
            .map_err(|_| "busy")?;
        let path = root.to_owned();
        let missing = interrupted(&request);
        tokio::task::spawn_blocking(move || {
            let _guard = permit;
            if (request == json!({"op":"list"})
                || request == json!({"op":"display","request":{"op":"list"}}))
                && !path.try_exists().map_err(|_| "store")?
            {
                return Ok(json!({"providers":[]}));
            }
            exchange(&path, &request)
        })
        .await
        .map_err(|_| missing)?
    }

    fn display_request(mut request: Value) -> Value {
        // Only negotiate this on the bundled operator. An external display
        // socket can still implement the original strict groups request.
        if request["op"] == "groups" {
            request["notices"] = json!("1");
        }
        json!({"op":"display", "request":request})
    }

    pub(super) async fn display(app: &AppHandle, request: Value) -> Result<Value> {
        call(&directory(app), display_request(request)).await
    }

    fn read(path: &Path) -> Result<String> {
        if !path.is_absolute() || path.extension().is_none_or(|s| s != "py") {
            return Err("invalid");
        }
        let before = path.symlink_metadata().map_err(|_| "invalid")?;
        if !before.is_file() || before.len() > MAX_SOURCE {
            return Err("invalid");
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)
            .map_err(|_| "invalid")?;
        let metadata = file.metadata().map_err(|_| "invalid")?;
        if !metadata.is_file()
            || metadata.len() > MAX_SOURCE
            || (before.dev(), before.ino()) != (metadata.dev(), metadata.ino())
        {
            return Err("invalid");
        }
        let mut source = String::new();
        file.take(MAX_SOURCE + 1)
            .read_to_string(&mut source)
            .map_err(|_| "invalid")?;
        if source.len() as u64 != metadata.len() {
            return Err("invalid");
        }
        Ok(source)
    }

    fn pick(app: &AppHandle) -> Result<Option<String>> {
        let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
        let file = app
            .dialog()
            .file()
            .set_title(render(&text!("Choose a local extension")))
            .add_filter("Python", &["py"])
            .set_parent(&window)
            .blocking_pick_file();
        file.map(|file| read(&file.into_path().map_err(|_| "invalid")?))
            .transpose()
    }

    fn confirm(app: &AppHandle, remove: bool, id: &str, digest: &str) -> Result<bool> {
        let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
        let (title, body, accept) = if remove {
            (text!("Remove this local extension?"),
             text!("Zerus will erase its saved data on this computer. The original Python file will stay in place."),
             text!("Remove"))
        } else {
            (text!("Trust and enable this extension?"),
             text!("Zerus has not verified the publisher. Only enable Python code you trust. Zerus will run a test view now and run the code when you use the extension. It can save your input in its own storage. It has no access to conversations or the network."),
             text!("Trust and enable"))
        };
        // Never put guest-controlled display text in a native trust prompt.
        let accepted = app
            .dialog()
            .message(format!("{id}\n\n{}\n\nSHA-256\n{digest}", render(&body)))
            .title(render(&title))
            .parent(&window)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                render(&accept),
                render(&text!("Cancel")),
            ))
            .blocking_show();
        Ok(accepted && crate::main_window(app).is_some())
    }

    fn hex(s: &str, len: usize) -> bool {
        s.len() == len
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }

    fn validate(req: &Value) -> Result<&str> {
        let fields = req.as_object().ok_or("invalid")?;
        let op = req["op"].as_str().ok_or("invalid")?;
        match op {
            "add" | "list" if fields.len() == 1 => Ok(op),
            "enable" | "renew" | "disable" | "remove"
                if (fields.len() == 3
                    || (op == "enable"
                        && fields.len() == 4
                        && fields.get("targets").is_some_and(sessions::valid_selection)))
                    && req["id"]
                        .as_str()
                        .is_some_and(crate::provider_views::valid_provider)
                    && req["generation"].as_str().is_some_and(|s| hex(s, 32)) =>
            {
                Ok(op)
            }
            _ => Err("invalid"),
        }
    }

    fn pinned_row<'a>(list: &'a Value, req: &Value) -> Result<(&'a Value, &'a str)> {
        let mut rows = list["providers"]
            .as_array()
            .ok_or("store")?
            .iter()
            .filter(|row| row["id"] == req["id"]);
        let row = rows.next().ok_or("stale")?;
        if rows.next().is_some() || row["generation"] != req["generation"] {
            return Err("stale");
        }
        let digest = row["digest"]
            .as_str()
            .filter(|s| hex(s, 64))
            .ok_or("store")?;
        Ok((row, digest))
    }

    fn pin<'a>(list: &'a Value, req: &Value) -> Result<&'a str> {
        Ok(pinned_row(list, req)?.1)
    }

    async fn reason(root: &Path) -> Option<&'static str> {
        if std::env::var_os("ZERUS_PROVIDER_V1_SOCKET").is_some() {
            return Some("operator");
        }
        if call(root, json!({"op":"probe"})).await != Ok(Value::Bool(true)) {
            return Some("runtime");
        }
        None
    }

    pub(super) async fn manage(app: AppHandle, mut request: Value) -> Result<Value> {
        if request["op"] == "tool" {
            return tools::manage(app, request).await;
        }
        let op = validate(&request)?.to_owned();
        let _dialog = match op.as_str() {
            "add" | "enable" | "renew" | "remove" => {
                Some(DIALOG.try_acquire().map_err(|_| "busy")?)
            }
            _ => None,
        };
        let root = directory(&app);
        let mut unavailable = if op == "disable" {
            None
        } else {
            reason(&root).await
        };
        if unavailable.is_some() && matches!(op.as_str(), "add" | "enable" | "renew") {
            return Err(UNAVAILABLE);
        }
        // A missing interpreter cannot prove an existing inventory is empty.
        // The empty-installation fast path in call() also works without Python.
        let mut list = if op == "disable" {
            Value::Null
        } else {
            call(&root, json!({"op":"list"})).await?
        };
        let change = match op.as_str() {
            "list" => None,
            "add" => tokio::task::spawn_blocking(move || pick(&app))
                .await
                .map_err(|_| UNAVAILABLE)??
                .map(|source| (json!({"op":"add", "source":source}), Vec::<fs::File>::new())),
            "disable" => Some((request, Vec::new())),
            _ => {
                let (row, digest) = pinned_row(&list, &request)?;
                let digest = digest.to_owned();
                let id = request["id"].as_str().ok_or("invalid")?.to_owned();
                let remove = op == "remove";
                if !remove {
                    request["digest"] = json!(digest);
                }
                let session = row.get("session").cloned();
                if op == "renew" {
                    sessions::check_renewable(row)?;
                }
                if request.get("targets").is_some() && session.is_none() {
                    return Err("invalid");
                }
                tokio::task::spawn_blocking(move || {
                    if let Some(session) = session.as_ref() {
                        return sessions::review(&app, request, &digest, session, remove);
                    }
                    Ok(confirm(&app, remove, &id, &digest)?.then_some((request, Vec::new())))
                })
                .await
                .map_err(|_| UNAVAILABLE)??
            }
        };
        if let Some((change, _directory)) = change {
            list = call(&root, change).await?;
        } else if op != "list" {
            list = call(&root, json!({"op":"list"})).await?;
        }
        if op == "disable" {
            unavailable = reason(&root).await;
        }
        if unavailable.is_none() {
            sessions::supervise(&root, &list);
        }
        list["available"] = json!(unavailable.is_none());
        if let Some(reason) = unavailable {
            list["reason"] = json!(reason);
        }
        Ok(list)
    }

    #[cfg(test)]
    mod tests;
}
