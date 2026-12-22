//! One checked child per phase. The coordinator spools private bytes to an
//! unnamed file. Nothing from a transcript enters argv, logs or the renderer.
use super::*;
use std::process::{Command, Stdio};
use std::sync::mpsc;

pub(super) const READY: &[u8] = b"zerus-session-move-v1\n";
pub(super) const DATA: &[u8] = b"zerus-session-data-v1\n";
const MAX_WIRE: u64 = HISTORY + git::LIMIT + HEADER;

fn command(config: &Config, host: &str, machine: &str, step: &str) -> Result<Command> {
    let args = ["--expect-machine", machine, "swarm", "__session-move", step];
    if host.is_empty() {
        let mut cmd = Command::new(crate::self_exec::current().map_err(msg)?);
        cmd.args(args);
        return Ok(cmd);
    }
    if host.starts_with('-') || config.is_self(host) || !config.peers.iter().any(|s| s == host) {
        return Err("Select a configured, enabled computer".into());
    }
    let remote = crate::remote_shell::hgs(config, host, &args).map_err(msg)?;
    let mut cmd = crate::ssh_bytes::command(&remote).map_err(msg)?;
    cmd.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ConnectTimeout=8",
        "-o",
        "ServerAliveInterval=5",
        "-o",
        "ServerAliveCountMax=2",
    ])
    .args(crate::machines::ssh_options(config, host))
    .arg(host)
    .arg(remote);
    Ok(cmd)
}

fn exchange(
    mut input: impl Write,
    mut output: impl Read,
    header: Vec<u8>,
    payload: Option<File>,
    export: bool,
) -> Result<File> {
    let mut marker = [0; READY.len()];
    if output.read_exact(&mut marker).is_err() || marker != READY {
        return Err(
            "Check the computer identity and update hgs on both computers before moving a session"
                .into(),
        );
    }
    input.write_all(&header).map_err(msg)?;
    input.flush().map_err(msg)?;
    let mut result = tempfile::tempfile().map_err(msg)?;
    if let Some(mut file) = payload {
        // The receiving CLI has now checked the selected account and folder.
        // On refusal it returns the regular JSON error instead of this line.
        let mut bytes = vec![0; DATA.len()];
        output.read_exact(&mut bytes).map_err(msg)?;
        if bytes == DATA {
            io::copy(&mut file, &mut input).map_err(msg)?;
        } else {
            result.write_all(&bytes).map_err(msg)?;
        }
    }
    drop(input);
    let limit = if export { MAX_WIRE } else { HEADER };
    io::copy(&mut output.take(limit + 1), &mut result).map_err(msg)?;
    if result.stream_position().map_err(msg)? > limit {
        return Err("The session transfer exceeded its size limit".into());
    }
    result.rewind().map_err(msg)?;
    Ok(result)
}

pub(super) fn call(
    config: &Config,
    request: &Request,
    step: &'static str,
    plan: &Value,
    payload: Option<File>,
) -> Result<(Value, File)> {
    let (host, machine) = if matches!(step, "plan" | "export") {
        (&request.source, &request.source_machine)
    } else {
        (&request.destination, &request.destination_machine)
    };
    let mut cmd = command(config, host, machine, step)?;
    let mut header = serde_json::to_vec(&json!({"request":request,"plan":plan})).map_err(msg)?;
    header.push(b'\n');
    if header.len() > HEADER as usize {
        return Err("Session move request is too large".into());
    }
    cmd.stderr(Stdio::null());
    let mut child = crate::platform::spawn_ssh(
        crate::platform::own_process_group(&mut cmd),
        true,
        true,
        false,
    )
    .map_err(msg)?;
    let stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(exchange(stdin, stdout, header, payload, step == "export"));
    });
    let deadline = Instant::now()
        + Duration::from_secs(if matches!(step, "plan" | "check") {
            30
        } else {
            120
        });
    let mut status = None;
    let mut reply = None;
    while Instant::now() < deadline {
        if status.is_none() {
            match child.child.try_wait() {
                Ok(value) => status = value,
                Err(_) => break,
            }
        }
        if reply.is_none() {
            reply = rx.try_recv().ok();
        }
        if status.is_some() && reply.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if status.is_none() {
        crate::platform::kill_process_group(&mut child.child);
        let _ = child.child.wait();
    }
    let mut file =
        reply.ok_or("Session move timed out. Check both computers before trying again.")??;
    if !status.is_some_and(|s| s.success()) {
        return Err(
            "The session move did not report back. Check both computers before trying again."
                .into(),
        );
    }
    let mut reader = io::BufReader::new(&mut file);
    let response: Value = line(&mut reader)?;
    // Return the file positioned at the first payload byte, undoing read-ahead.
    let start = reader.stream_position().map_err(msg)?;
    file.seek(io::SeekFrom::Start(start)).map_err(msg)?;
    if let Some(error) = response["error"].as_str() {
        return Err(error.into());
    }
    if response["request_id"] != request.request_id || response["step"] != step {
        return Err("The session move returned an unexpected receipt".into());
    }
    Ok((response["value"].clone(), file))
}
