//! Native entry point for a separately trusted local companion. The guest
//! never selects a program, paths, actions, or a review digest. Tool code
//! runs as the user, outside the provider sandbox and the session scheduler.
use super::*;
use protocol::{clean, Descriptor, Response, ReviewMode};

mod kit;
mod protocol;
mod receipt;
#[cfg(test)]
mod tests;
mod trust;
mod window;

static READERS: Semaphore = Semaphore::const_new(6);
const APPLY_SECONDS: u64 = 8100;
static WORKERS: Semaphore = Semaphore::const_new(3);

trait Interface {
    fn pick(&self, label: &str, folder: bool) -> Result<Option<PathBuf>>;
    fn approve(&self, title: &str, body: &str, accept: &str) -> Result<bool>;
    fn check(&self, root: &Path, req: &Value) -> Result<()>;
}

// Polls can hold a shared receipt lock briefly, and a concurrent fork can
// keep an open description until exec. Wait only for admission, never retry
// the effect. All callers run on the blocking pool.
fn exclusive(file: &fs::File, wait: Duration) -> Result<()> {
    let end = std::time::Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err("busy"),
            Err(_) => return Err("store"),
        }
    }
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str()
        .filter(|s| path.is_absolute() && clean(s, 4096))
        .ok_or("invalid")
}

// Resolve system directory aliases (including /var on macOS) once.
// Never resolve a selected symlink at the final component.
fn selected(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() || path.symlink_metadata().map_err(|_| "invalid")?.is_symlink() {
        return Err("invalid");
    }
    let real = path.canonicalize().map_err(|_| "invalid")?;
    path_text(&real)?;
    Ok(real)
}

fn validate_request(req: &Value) -> Result<&str> {
    let n = req.as_object().ok_or("invalid")?.len();
    if req["op"] != "tool"
        || !req["id"]
            .as_str()
            .is_some_and(crate::provider_views::valid_provider)
        || !req["generation"].as_str().is_some_and(|s| hex(s, 32))
        || !req["digest"].as_str().is_some_and(|s| hex(s, 64))
    {
        return Err("invalid");
    }
    let action = req["action"].as_str().ok_or("invalid")?;
    let kit = req["kit"].as_str().is_some_and(|s| hex(s, 64));
    match action {
        "info" | "connect" | "receipt" | "reset" if n == 5 => Ok(action),
        "disconnect" if n == 6 && kit => Ok(action),
        "run" if n == 8 && kit && req["operation"].is_string() && req["values"].is_object() => {
            Ok(action)
        }
        _ => Err("invalid"),
    }
}

fn active(list: &Value, req: &Value) -> Result<()> {
    if pin(list, req)? != req["digest"]
        || !list["providers"].as_array().is_some_and(|rows| {
            rows.iter().any(|r| {
                r["id"] == req["id"]
                    && r["generation"] == req["generation"]
                    && r["enabled"] == true
                    && r["session"]["phase"] == "active"
            })
        })
    {
        return Err("stale");
    }
    Ok(())
}

pub(super) async fn manage(app: AppHandle, request: Value) -> Result<Value> {
    let info = matches!(validate_request(&request)?, "info" | "receipt");
    let root = directory(&app);
    let permit = if info { &READERS } else { &WORKERS }
        .try_acquire()
        .map_err(|_| "busy")?;
    tokio::task::spawn_blocking(move || {
        let _hold = permit;
        let resolved = root.canonicalize().map_err(|_| "store")?;
        dispatch(&resolved, &request, &app)
    })
    .await
    .map_err(|_| if info { UNAVAILABLE } else { "unknown" })?
}

fn dispatch(root: &Path, req: &Value, ui: &impl Interface) -> Result<Value> {
    let action = validate_request(req)?;
    let cancelled = json!({"status":"cancelled"});
    let disconnected = json!({"status":"disconnected"});
    if action == "receipt" {
        return receipt::read(root, req);
    }
    // An ordinary page open with no companion is a single local lookup.
    if action == "info" {
        let Some(binding) = trust::load(root, req).map_err(|_| "damaged")? else {
            return Ok(disconnected);
        };
        ui.check(root, req)?;
        return Ok(binding.descriptor.panel(&binding.digest));
    }
    ui.check(root, req)?;
    let id = req["id"].as_str().ok_or("invalid")?;
    let program = req["digest"].as_str().ok_or("invalid")?;
    if action == "reset" {
        let path = trust::path(root, req);
        let before = path.symlink_metadata().map_err(|_| "stale")?;
        if !before.is_file()
            || before.uid() != unsafe { libc::geteuid() }
            || trust::load(root, req).is_ok()
        {
            return Err("stale");
        }
        let message=render(&text!("This removes the saved tool connection. Your provider and its data will stay on this computer."));
        if !ui.approve(
            &render(&text!("Forget the damaged connection?")),
            &format!("{id}\n\n{message}"),
            &render(&text!("Disconnect")),
        )? {
            return Ok(cancelled);
        }
        ui.check(root, req)?;
        let after = path.symlink_metadata().map_err(|_| "stale")?;
        if (before.dev(), before.ino()) != (after.dev(), after.ino())
            || trust::load(root, req).is_ok()
        {
            return Err("stale");
        }
        trust::forget(root, req)?;
        return Ok(disconnected);
    }
    if action == "connect" {
        let Some(list) = ui.pick(
            &render(&text!("Select SHA256SUMS in the extracted kit")),
            false,
        )?
        else {
            return Ok(cancelled);
        };
        let list = selected(&list)?;
        let staged = kit::stage(&list, None)?;
        let descriptor = Descriptor::parse(staged.descriptor.clone())?;
        let warning = render(&text!("The tool runs with your computer account permissions. It can read or change files and use the network. Only connect a kit from a source you trust. Zerus will remember this version for this installation."));
        let body = format!(
            "{id}\n\n{warning}\n\n{}\n\n{}\n{program}\n{}\n{}",
            path_text(&list)?,
            render(&text!("Provider version")),
            render(&text!("Tool version")),
            staged.digest
        );
        if !ui.approve(
            &render(&text!("Trust this local tool?")),
            &body,
            &render(&text!("Trust this version")),
        )? {
            return Ok(cancelled);
        }
        ui.check(root, req)?;
        trust::save(root, req, &list, &staged)?;
        // Removal can race publication of the remembered path. A stale
        // activation cannot be used even if interrupted before cleanup.
        if let Err(e) = ui.check(root, req) {
            if e == "stale" {
                let _ = trust::forget(root, req);
            }
            return Err(e);
        }
        return Ok(descriptor.panel(&staged.digest));
    }
    let binding = trust::load(root, req)?
        .filter(|b| req["kit"] == b.digest)
        .ok_or("stale")?;
    if action == "run" {
        binding.descriptor.action(req)?;
    }
    binding.hold(root, req)?;
    if action == "disconnect" {
        let msg=render(&text!("Saved provider data will stay on this computer. Disconnecting does not undo actions already started."));
        if !ui.approve(
            &render(&text!("Disconnect this tool?")),
            &format!("{id}\n\n{msg}\n\n{}", binding.digest),
            &render(&text!("Disconnect")),
        )? {
            return Ok(cancelled);
        }
        trust::forget(root, req)?;
        return Ok(disconnected);
    }

    let previous = receipt::previous(root, req)?;
    let stage = || {
        kit::stage(&binding.list, Some(&binding.digest)).map_err(|e| {
            if e == "stale" {
                "changed"
            } else {
                e
            }
        })
    };
    let staged = stage()?;
    let descriptor = Descriptor::parse(staged.descriptor.clone())?;
    let op = descriptor.action(req)?;
    let Some(values) = op.inputs(req["values"].clone(), ui)? else {
        return Ok(cancelled);
    };
    let mut args = json!({"version":1,"registry":path_text(root)?,"provider":id,
        "generation":req["generation"],"digest":program,"operation":op.id,"values":values,"expect":null});
    ui.check(root, req)?;
    let (digest, lines, mode) = match Execution::new(&staged, &args, None)?.preview()? {
        Response::Terminal(result) => return Ok(result),
        Response::Review {
            digest,
            lines,
            mode,
        } => (digest, lines, mode),
    };
    let mut body = format!(
        "{id}\n{} / {}\n\n{}\n\n{}\n{}",
        descriptor.label,
        op.label,
        lines.join("\n"),
        render(&text!("Tool version")),
        staged.digest
    );
    if let Some((_, last)) = &previous {
        if last["status"] == "unknown" {
            let same = last["scope"] == digest && last["operation"] == op.id;
            if same && (mode == ReviewMode::Ordinary || last["kit"] != req["kit"]) {
                return Ok(
                    json!({"status":"unknown","message": render(&text!("The earlier action may still have taken effect. Check its original result before trying again."))}),
                );
            }
            body.push_str("\n\n");
            if same && mode == ReviewMode::Unapplied {
                body.push_str(&render(&text!("The tool could not find a record of the previous attempt. Review the action again before continuing.")));
            } else {
                body.push_str(&render(&text!("The prior action has an unknown outcome. Check its result before you continue. This action will replace its record.")));
            }
        }
    }
    if !ui.approve(
        &render(&text!("Review tool action")),
        &body,
        &render(&text!("Apply this action")),
    )? {
        return Ok(cancelled);
    }
    // Read a fresh verified copy. No file left by preview code can become
    // part of execution. A replaced version needs a separate trust decision.
    let verified = stage()?;
    ui.check(root, req)?;
    args["expect"] = json!(digest);
    let record = receipt::Receipt::new(root, req);
    let execution = Execution::new(&verified, &args, Some(&record))?;
    record.reserve(root, req, &binding, &digest, &op.label, previous.as_ref())?;
    // Only the child writes terminal outcomes. Its durable record is
    // authoritative even if the webview or desktop exit before the reply.
    let _ = execution.run();
    record.result(root, req)
}

struct Execution {
    cmd: Invocation,
    _scratch: tempfile::TempDir,
    tmp: String,
}

impl Execution {
    fn new(kit: &kit::Kit, req: &Value, record: Option<&receipt::Receipt>) -> Result<Self> {
        let applying = record.is_some();
        let scratch = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .map_err(|_| "store")?;
        let tmp = scratch.path().canonicalize().map_err(|_| "store")?;
        let script = path_text(&kit.dir.path().join("tool.py"))?.to_owned();
        let cmd = Invocation {
            args: match record {
                Some(item) => item.args(script)?,
                None => vec!["-ISB".into(), script],
            },
            stdin: Some(serde_json::to_vec(req).map_err(|_| "invalid")?),
            timeout: Duration::from_secs(if applying { APPLY_SECONDS } else { 180 }),
            request_id: None,
        };
        Ok(Self {
            cmd,
            _scratch: scratch,
            tmp: path_text(&tmp)?.to_owned(),
        })
    }
    fn run(&self) -> Option<Exit> {
        let env = [
            ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
            ("LC_ALL", "en_US.UTF-8"),
            ("TMPDIR", self.tmp.as_str()),
        ];
        run_isolated_limited(Path::new(PYTHON), &self.cmd, &env, 32768).ok()
    }
    fn preview(&self) -> Result<Response> {
        let Some(Exit::Code {
            code: 0,
            stdout,
            stderr,
        }) = self.run()
        else {
            return Err(UNAVAILABLE);
        };
        if !stderr.is_empty() {
            return Err(UNAVAILABLE);
        }
        protocol::response(&stdout, false)
    }
}
