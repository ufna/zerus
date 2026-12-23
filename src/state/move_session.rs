//! A move continues a native conversation on a different computer. The old
//! binding stays Saved so even a lost SSH reply cannot destroy the source.
use super::*;
use crate::config::Config;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufRead, Seek, Write};
use std::time::{Duration, Instant};
use switch::transfer;
mod codex;
mod git;
mod transport;

const HISTORY: u64 = 256 << 20;
const HEADER: u64 = 65536;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    request_id: String,
    source: String,
    source_machine: String,
    destination: String,
    destination_machine: String,
    name: String,
    run_id: String,
    conversation_id: String,
    agent: String,
    source_account: String,
    account_id: String,
    auth_revision: String,
    folder: String,
    tag: String,
    changes: bool,
}

fn msg(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn limit() -> transfer::Budget {
    transfer::Budget::for_move(HISTORY)
}

fn line(input: &mut impl BufRead) -> Result<Value> {
    let mut bytes = Vec::new();
    input
        .take(HEADER)
        .read_until(b'\n', &mut bytes)
        .map_err(msg)?;
    if bytes.last() != Some(&b'\n') {
        return Err("Incomplete session move header".into());
    }
    serde_json::from_slice(&bytes).map_err(msg)
}

fn validate(req: &Request) -> Result<()> {
    for id in [
        &req.request_id,
        &req.source_machine,
        &req.destination_machine,
        &req.conversation_id,
    ] {
        if !uuid::Uuid::parse_str(id).is_ok_and(|v| !v.is_nil() && v.to_string() == *id) {
            return Err("Refresh the computer and conversation identities before moving".into());
        }
    }
    if !transfer::supported(&req.agent)
        || req.source_machine == req.destination_machine
        || req.source == req.destination
        || !req.name.starts_with(&format!("{}/", req.agent))
        || req
            .name
            .split('/')
            .any(|p| matches!(p, "" | "." | "..") || p.contains('\\'))
        || [
            &req.name,
            &req.run_id,
            &req.account_id,
            &req.auth_revision,
            &req.source_account,
            &req.folder,
            &req.tag,
        ]
        .iter()
        .any(|v| v.trim().is_empty() || v.chars().any(char::is_control))
    {
        return Err("Choose a different computer, its account and working folder".into());
    }
    if let Some(problem) = zerus_client_core::actions::tag_problem(&req.tag) {
        return Err(problem.into());
    }
    Ok(())
}

pub(crate) fn name_taken(name: &str) -> bool {
    storage::label_taken(name)
}

#[derive(Default)]
pub(crate) struct Incoming {
    pub parent: String,
    pub name: String,
    pub run: String,
    pub session: String,
}
impl Incoming {
    pub fn fork(&self, agent: &str, base: Vec<String>) -> Result<Vec<String>> {
        fork::fork_argv(
            &json!({"agent":agent,"conversation_id":self.parent,"base":base}),
            None,
        )
    }
    fn confirmed(&self, req: &Request) -> bool {
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            if let Ok(row) = storage::read_id(&self.session).or_else(|_| read(&self.name)) {
                if row["run_id"] == self.run
                    && row["session_id"] == self.session
                    && row["account_id"] == req.account_id
                    && row["fork_parent_id"] == self.parent
                    && row["agent"] == req.agent
                    && row["name"] == self.name
                    && string(&row, "error").is_empty()
                    && process_alive(&row)
                    && ((!string(&row, "conversation_id").is_empty()
                        && row["conversation_id"] != self.parent)
                        || resume_input::fork_ready(&row).is_ok())
                {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        false
    }
}

fn source(req: &Request) -> Result<(Value, bool)> {
    let row = read(&req.name)?;
    let account = match string(&row, "account_id") {
        "" => format!("native-{}", req.agent),
        id => id.into(),
    };
    if row["run_id"] != req.run_id
        || row["conversation_id"] != req.conversation_id
        || row["agent"] != req.agent
        || account != req.source_account
        || row["name"] != req.name
    {
        return Err("The source changed. Refresh before moving.".into());
    }
    let snapshot = live()?;
    let running = terminal_live(&snapshot, &row)?;
    if !running && process_alive(&row) {
        return Err("The source agent is still running".into());
    }
    fork::switch_preflight(&row, &snapshot, running, None, false)?;
    switch::archivable(&row, running)?;
    Ok((row, running))
}

fn filename(req: &Request, file: &str) -> Result<()> {
    let suffix = format!("{}.jsonl", req.conversation_id);
    if file.len() > 200
        || !file
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || !(file == suffix
            || (req.agent == "codex" && file.starts_with("rollout-") && file.ends_with(&suffix)))
    {
        return Err("The native history file does not match the selected conversation".into());
    }
    Ok(())
}

fn plan(req: &Request) -> Result<Value> {
    let (row, running) = source(req)?;
    let path = Path::new(string(&row, "transcript"));
    let file = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Native history is unavailable")?;
    filename(req, file)?;
    transfer::digest(path, &limit())?;
    let commit = if req.changes {
        git::head(Path::new(string(&row, "launch_dir")))?
    } else {
        String::new()
    };
    Ok(json!({"file":file,"commit":commit,"running":running}))
}

fn export(req: &Request, mut plan: Value) -> Result<(Value, Option<File>)> {
    let (row, running) = source(req)?;
    if plan["running"] != running {
        return Err("The source session changed during the move".into());
    }
    let cwd = Path::new(string(&row, "launch_dir"));
    let commit = string(&plan, "commit");
    let patches = if req.changes {
        git::changes(cwd, commit)?
    } else {
        Default::default()
    };
    let scope = session_action::Scope::for_record(&row);
    if running {
        lifecycle::pause_scoped_checked(
            std::slice::from_ref(&req.name),
            false,
            Some(&scope),
            |current| {
                fork::switch_preflight(current, &live()?, true, None, false)?;
                switch::archivable(current, true)
            },
        )?;
    }
    let saved = || -> Result<PathBuf> {
        let (current, active) = source(req)?;
        scope.check(&current)?;
        if active
            || row["launch_dir"] != current["launch_dir"]
            || row["transcript"] != current["transcript"]
        {
            return Err("The original session did not stay paused".into());
        }
        Ok(PathBuf::from(string(&current, "transcript")))
    };
    let path = saved()?;
    let file = string(&plan, "file");
    filename(req, file)?;
    if path.file_name().and_then(|s| s.to_str()) != Some(file) {
        return Err("Source history changed".into());
    }
    let mut payload = tempfile::tempfile().map_err(msg)?;
    let hash = transfer::read_regular(&path, &limit(), |chunk| {
        payload.write_all(chunk).map_err(msg)
    })?;
    let size = payload.stream_position().map_err(msg)?;
    if req.changes && patches != git::changes(cwd, commit)? {
        return Err("The working folder changed during the move".into());
    }
    if transfer::digest(&saved()?, &limit())? != hash || size == 0 {
        return Err("No stable conversation to move".into());
    }
    payload.write_all(&patches.0).map_err(msg)?;
    payload.write_all(&patches.1).map_err(msg)?;
    payload.rewind().map_err(msg)?;
    plan["sizes"] = json!([size, patches.0.len(), patches.1.len()]);
    plan["hash"] = json!(hash);
    plan["patches"] = json!([
        format!("{:x}", Sha256::digest(&patches.0)),
        format!("{:x}", Sha256::digest(&patches.1))
    ]);
    Ok((plan, Some(payload)))
}

fn destination(config: &Config, req: &Request, plan: &Value) -> Result<(PathBuf, PathBuf, Value)> {
    filename(req, string(plan, "file"))?;
    let accounts = crate::accounts::list(config).map_err(|e| e.message)?;
    let profile = accounts["profiles"].as_array().and_then(|profiles| {
        profiles.iter().find(|p| {
            p["id"] == req.account_id
                && p["provider"] == req.agent
                && p["installed"] == true
                && p["auth_revision"] == req.auth_revision
                && p["account_status"]["status"] != "signed_out"
        })
    });
    if profile.is_none() || !crate::accounts::enabled(&req.agent, &config.state) {
        return Err(
            "Refresh the destination accounts and select an available signed-in profile".into(),
        );
    }
    let (home, _) =
        crate::accounts::launch_home(config, &req.account_id, &req.agent).map_err(|e| e.message)?;
    let dir = PathBuf::from(config.expand_home(&req.folder));
    if !dir.is_absolute() || !dir.is_dir() {
        return Err("Select an existing absolute destination folder".into());
    }
    let dir = crate::platform::canonical(&dir).map_err(msg)?;
    let path = dir.to_str().ok_or("The folder path is not UTF-8")?;
    if req.changes {
        git::check(&dir, string(plan, "commit"))?;
    } else {
        let project = crate::cli::folder_name(path);
        let project = if project == "/" {
            "root".into()
        } else {
            crate::cli::sanitize(&project)
        };
        if name_taken(&format!("{}/{}/{}", req.agent, project, req.tag)) {
            return Err("Choose a different session name on the destination computer".into());
        }
    }
    let id = crate::platform::file_identity(&dir).ok_or("Cannot verify the destination folder")?;
    let identity = json!([path, id.device, id.inode]);
    if plan["identity"] != Value::Null && plan["identity"] != identity {
        return Err("The destination folder changed".into());
    }
    Ok((dir, home, identity))
}

fn import(config: &Config, req: &Request, plan: &Value, input: &mut impl Read) -> Result<Value> {
    if plan["identity"].is_null() {
        return Err("Missing destination check".into());
    }
    destination(config, req, plan)?;
    let [history, index, work]: [u64; 3] =
        serde_json::from_value(plan["sizes"].clone()).map_err(msg)?;
    if history == 0
        || history > HISTORY
        || index.saturating_add(work) > if req.changes { git::LIMIT } else { 0 }
    {
        return Err("Invalid session move sizes".into());
    }
    let mut staging = tempfile::Builder::new();
    staging.prefix("zerus-move-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staging.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let temp = staging.tempdir().map_err(msg)?;
    let file = temp.path().join(string(plan, "file"));
    let staged = temp.path().join("staged.patch");
    let changes = temp.path().join("work.patch");
    marker(transport::DATA)?;
    for (path, size) in [(&file, history), (&staged, index), (&changes, work)] {
        let mut out = File::create_new(path).map_err(msg)?;
        if io::copy(&mut input.take(size), &mut out).map_err(msg)? != size {
            return Err("Incomplete session move".into());
        }
    }
    if input.read(&mut [0]).map_err(msg)? != 0 || plan["hash"] != transfer::digest(&file, &limit())?
    {
        return Err("The transferred conversation failed verification".into());
    }
    for (i, patch) in [&staged, &changes].into_iter().enumerate() {
        let mut digest = Sha256::new();
        io::copy(&mut File::open(patch).map_err(msg)?, &mut digest).map_err(msg)?;
        if plan["patches"][i] != format!("{:x}", digest.finalize()) {
            return Err("The transferred Git changes failed verification".into());
        }
    }
    let (dir, home, _) = destination(config, req, plan)?;
    let journal = config.state.join("session-moves");
    std::fs::create_dir_all(&journal).map_err(msg)?;
    File::create_new(journal.join(&req.request_id))
        .map_err(|_| "Cannot reserve this move. Check the destination before trying again.")?
        .sync_all()
        .map_err(msg)?;
    let dir = if req.changes {
        git::checkout(&dir, string(plan, "commit"), &staged, &changes)?
    } else {
        dir
    };
    let path = dir.to_str().ok_or("The working folder path is not UTF-8")?;
    let file = if req.agent == "codex" {
        codex::relocate_copy(&file, path, &req.conversation_id)?
    } else {
        file
    };
    let target = json!({"agent":req.agent,"conversation_id":req.conversation_id,"launch_dir":path,"transcript":file});
    let prepared = match transfer::check_with(&target, &home, &limit())? {
        transfer::Admission::Ready(p) => p,
        transfer::Admission::Unavailable(reason) => return Err(reason.into()),
    };
    transfer::copy(&prepared)?;
    // Account files can rotate during checkout or a large history copy.
    destination(config, req, plan)?;
    let mut incoming = Incoming {
        parent: req.conversation_id.clone(),
        ..Default::default()
    };
    let args = [
        path.into(),
        "--new".into(),
        "--bare".into(),
        "-n".into(),
        req.tag.clone(),
        "--account".into(),
        req.account_id.clone(),
        "-d".into(),
    ];
    if crate::cli::launch(
        config,
        &req.agent,
        &args,
        "local",
        false,
        None,
        Some(&mut incoming),
    )
    .map_err(|e| e.message)?
        != 0
        || incoming.run.is_empty()
    {
        return Err(format!(
            "Launch not confirmed. Inspect {path} before trying again."
        ));
    }
    let confirmed = incoming.confirmed(req);
    Ok(
        json!({"request_id":req.request_id,"destination_machine":req.destination_machine,"name":incoming.name,"run_id":incoming.run,"session_id":incoming.session,"folder":path,"confirmed":confirmed}),
    )
}

fn marker(bytes: &[u8]) -> Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(bytes).and_then(|_| out.flush()).map_err(msg)
}

pub(crate) fn dispatch(config: &Config, args: &[String], guarded: bool) -> Result<i32> {
    if args == ["move-session", "--json"] && !guarded {
        let mut bytes = Vec::new();
        io::stdin()
            .take(HEADER + 1)
            .read_to_end(&mut bytes)
            .map_err(msg)?;
        if bytes.len() as u64 > HEADER {
            return Err("Session move request is too large".into());
        }
        let req: Request = serde_json::from_slice(&bytes).map_err(msg)?;
        validate(&req)?;
        let (plan, _) = transport::call(config, &req, "plan", &Value::Null, None)?;
        let (checked, _) = transport::call(config, &req, "check", &plan, None)?;
        let (manifest, data) = transport::call(config, &req, "export", &checked, None)
            .map_err(|e| format!("{e} Check the original session. It may now be saved."))?;
        let (result, _) =
            transport::call(config, &req, "import", &manifest, Some(data)).map_err(|e| {
                format!("{e} The original is saved. Check the destination before trying again.")
            })?;
        println!("{result}");
        return Ok(0);
    }
    let [cmd, step] = args else {
        return Err("Invalid session move".into());
    };
    if !guarded
        || cmd != "__session-move"
        || !matches!(step.as_str(), "plan" | "check" | "export" | "import")
    {
        return Err("Use hgs swarm move-session --json".into());
    }
    local_sessions()?;
    marker(transport::READY)?;
    let mut input = io::stdin().lock();
    let mut header = line(&mut input)?;
    let req: Request = serde_json::from_value(header["request"].take()).map_err(msg)?;
    let mut value = header["plan"].take();
    let result = (|| -> Result<(Value, Option<File>)> {
        validate(&req)?;
        let machine = if matches!(step.as_str(), "plan" | "export") {
            &req.source_machine
        } else {
            &req.destination_machine
        };
        if crate::swarm::local_node_id(config).map_err(msg)? != *machine {
            return Err("Computer identity changed".into());
        }
        if matches!(step.as_str(), "plan" | "export") {
            select_by_or(
                &req.name,
                &req.run_id,
                &req.conversation_id,
                "The selected source session changed",
            )?;
        }
        match step.as_str() {
            "plan" => Ok((plan(&req)?, None)),
            "check" => {
                if config
                    .state
                    .join("session-moves")
                    .join(&req.request_id)
                    .try_exists()
                    .map_err(msg)?
                {
                    return Err("Cannot reserve this move twice. Check the destination before trying again.".into());
                }
                let (_, _, identity) = destination(config, &req, &value)?;
                value["identity"] = identity;
                Ok((value, None))
            }
            "export" => export(&req, value),
            _ => Ok((import(config, &req, &value, &mut input)?, None)),
        }
    })();
    match result {
        Ok((value, payload)) => {
            println!(
                "{}",
                json!({"request_id":req.request_id,"step":step,"value":value})
            );
            if let Some(mut file) = payload {
                io::copy(&mut file, &mut io::stdout().lock()).map_err(msg)?;
            }
        }
        Err(e) => println!("{}", json!({"error":e})),
    }
    Ok(0)
}
