//! The execution owner invokes its own CLI once for an admitted effect.
//! Neither a successful spawn nor an incomplete response permits another try.
use super::authority::Slot;
use super::*;
use crate::state::live_checkout::DirectoryId;
use std::os::fd::AsRawFd;
use std::sync::{atomic::AtomicBool, Arc};
use zerus_client_core::{run::run_owned, Invocation};

pub(super) fn check_worker(slot: &Slot, wanted: &Origin) -> bool {
    verified_worker(slot, wanted).is_some()
}

pub(super) fn verified_worker<'a>(
    slot: &Slot,
    wanted: &'a Origin,
) -> Option<provider_origin::VerifiedLaunch<'a>> {
    provider_origin::verified_launch(
        wanted,
        &slot.agent,
        &slot.folder,
        slot.account.as_deref(),
        slot.model.as_deref(),
        slot.effort.as_deref(),
        slot.server.as_ref(),
    )
}

enum Guard {
    Launch(DirectoryId, Option<String>),
    First(String),
    Idle,
}

fn invoke(
    args: Vec<String>,
    stdin: &[u8],
    guard: Guard,
    sender: Option<&Sender>,
) -> Result<Vec<u8>> {
    // This one-shot CLI must own the child wait throughout timeout cleanup.
    // SAFETY: a null action reads the current signal disposition.
    let mut policy: libc::sigaction = unsafe { std::mem::zeroed() };
    if unsafe { libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut policy) } != 0
        || policy.sa_sigaction == libc::SIG_IGN
        || policy.sa_flags & libc::SA_NOCLDWAIT != 0
    {
        return Err("unknown");
    }
    let installed = crate::self_exec::current().map_err(|_| "unknown")?;
    // Keep an installed path for durable session recipes. On Linux, execute
    // this running image even when an updater changes the directory entry.
    #[cfg(target_os = "linux")]
    let image = std::path::PathBuf::from("/proc/self/exe");
    #[cfg(target_os = "macos")]
    let image = installed.clone();
    let call = Invocation {
        args,
        stdin: Some(stdin.to_vec()),
        timeout: Duration::from_secs(24),
        request_id: None,
    };
    let lock = sender.map(|s| s.guard.clone());
    let resources = Arc::new(lock.clone());
    run_owned(
        &image,
        &call,
        &[],
        &AtomicBool::new(false),
        move |command, input| {
            // The desktop runner normally removes agent attribution. This
            // call is made by the original operator, with its normal guards.
            for key in ["HGS_SESSION", "HGS_SESSION_ID", "HGS_RUN_ID"] {
                if let Some(value) = std::env::var_os(key) {
                    command.env(key, value);
                }
            }
            command.env("HGS_EXECUTABLE", installed);
            match guard {
                Guard::Launch(directory, root) => {
                    directory.guard_launch(command)?;
                    if let Some(expected) = root {
                        command.env(crate::state::model_servers::EXPECT_ROOT, expected);
                    }
                }
                Guard::First(request) => {
                    command.env(crate::state::EXPECT_FIRST_INPUT, request);
                }
                Guard::Idle => {}
            }
            if let Some(lock) = lock {
                command.env(
                    crate::extension_tools::SENDER_CUSTODY,
                    lock.as_raw_fd().to_string(),
                );
                lock.inherit(command)?;
            }
            input.spawn(command)
        },
        resources,
    )
    .map_err(|_| "unknown")
}

pub(super) fn start(
    machine: &str,
    slot: &Slot,
    request: &str,
    directory: DirectoryId,
) -> Result<(String, String, String)> {
    crate::state::launch_identity::address::unused(request).map_err(|_| "unknown")?;
    let tag = format!("ext-{}", &request[..12]);
    let mut args = vec![
        "--expect-machine".into(),
        machine.into(),
        slot.agent.clone(),
        slot.folder.clone(),
        "--new".into(),
        "-n".into(),
        tag.clone(),
        "-d".into(),
        "--launch-id".into(),
        request.into(),
    ];
    if let Some(account) = &slot.account {
        args.extend(["--account".into(), account.clone()]);
    }
    if let Some(pin) = &slot.server {
        args.extend([
            "--model-server".into(),
            pin.name.clone(),
            "--model".into(),
            slot.model.clone().ok_or("slot")?,
        ]);
    } else if let Some(model) = &slot.model {
        args.push("--".into());
        args.extend(crate::providers::launch::model(model));
        if let Some(level) = &slot.effort {
            let codec = crate::providers::launch::get(&slot.agent).ok_or("slot")?;
            args.extend(codec.effort(level));
        }
    }
    let name = started(
        &invoke(
            args,
            &[],
            Guard::Launch(directory, slot.server.as_ref().map(|s| s.root.clone())),
            None,
        )?,
        &slot.agent,
        &tag,
    )?;
    let (session, run) = provider_origin::initial_launch(request, &name).ok_or("unknown")?;
    if !name.ends_with(&format!("/{tag}"))
        && zerus_client_core::creation::addressed_tag(&name, &session) != Some(tag.as_str())
    {
        return Err("unknown");
    }
    Ok((name, session, run))
}

fn started(output: &[u8], agent: &str, tag: &str) -> Result<String> {
    let mut names = std::str::from_utf8(output)
        .map_err(|_| "unknown")?
        .lines()
        .filter_map(|line| line.strip_prefix("hgs: started "));
    let name = names.next().ok_or("unknown")?;
    let actual = name.split('/').nth(2).ok_or("unknown")?;
    // A name collision can add a native session-ID suffix to the exact tag.
    if names.next().is_some()
        || !zerus_client_core::desktop::creation_launch::session_name(name)
        || name.split('/').next() != Some(agent)
        || !(actual == tag
            || actual
                .strip_prefix(tag)
                .and_then(|s| s.strip_prefix("--sid-"))
                .is_some_and(id))
    {
        return Err("unknown");
    }
    Ok(name.into())
}

pub(super) fn send(
    machine: &str,
    origin: &Origin,
    wire: &str,
    request: &str,
    sender: &Sender,
) -> Result<Value> {
    let args = vec![
        "--expect-machine".into(),
        machine.into(),
        "send".into(),
        origin.name.clone(),
        "--session-id".into(),
        origin.session_id.clone(),
        "--delivery-outcome-v2".into(),
        "--json".into(),
    ];
    let guard = if origin.conversation_id.is_empty() {
        Guard::First(request.into())
    } else {
        Guard::Idle
    };
    submitted(
        &invoke(args, wire.as_bytes(), guard, Some(sender))?,
        origin,
        wire,
        request,
    )
}

fn submitted(output: &[u8], origin: &Origin, wire: &str, request: &str) -> Result<Value> {
    let receipt: Value = decode(output).map_err(|_| "unknown")?;
    // Older receipts can carry a positive status alongside uncertainty.
    if (!receipt["delivery"].is_null() && receipt["delivery"] != "submitted")
        || (origin.conversation_id.is_empty() && receipt["first_message"] != true)
    {
        return Err("unknown");
    }
    let proof = json!({
        "name":origin.name, "request_id":request,
        "conversation_id":origin.conversation_id, "run_id":origin.run_id,
        "transport":"terminal", "status":"submitted", "digest":hash(wire)
    });
    if !proof
        .as_object()
        .unwrap()
        .iter()
        .all(|(k, v)| receipt.get(k) == Some(v))
    {
        return Err("unknown");
    }
    // Native receipts can include the operator's prompt and result ticket.
    Ok(proof)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_needs_one_matching_name_including_the_collision_case() {
        let name = "codex/example/ext-01010101-123";
        let addressed = format!("{name}--sid-{}", fresh());
        let check = |text: &str| started(text.as_bytes(), "codex", "ext-01010101-123");
        for expected in [name, &addressed] {
            let line = format!("hgs: started {expected}\n");
            assert_eq!(check(&line).unwrap(), expected);
            assert!(check(&line.repeat(2)).is_err());
        }
        for bad in [
            "claude/example/ext-01010101-123",
            "codex/other/name",
            "codex/x/ext-01010101-123--sid-fake",
        ] {
            assert!(check(&format!("hgs: started {bad}\n")).is_err());
        }
    }

    #[test]
    fn only_a_complete_matching_receipt_can_confirm_without_echoing_input() {
        let origin = Origin {
            name: "codex/example/worker".into(),
            machine_id: fresh(),
            run_id: fresh(),
            session_id: fresh(),
            launch_id: fresh(),
            conversation_id: fresh(),
            fingerprint: hash("example"),
        };
        let request = fresh();
        let wire = "private bytes\n";
        let receipt = json!({
            "name":origin.name, "run_id":origin.run_id, "conversation_id":origin.conversation_id,
            "request_id":request, "status":"submitted", "transport":"terminal",
            "digest":hash(wire), "submitted_text":wire
        });
        let check = |r: &Value| submitted(r.to_string().as_bytes(), &origin, wire, &request);
        let valid = check(&receipt).unwrap();
        assert!(valid.get("submitted_text").is_none());
        for key in valid.as_object().unwrap().keys() {
            let mut other = receipt.clone();
            other[key] = json!("other");
            assert!(check(&other).is_err());
        }
        let mut initial = receipt.clone();
        initial["conversation_id"] = json!("");
        let prior = Origin {
            conversation_id: String::new(),
            ..origin.clone()
        };
        let first = |r: &Value| submitted(r.to_string().as_bytes(), &prior, wire, &request);
        assert!(first(&initial).is_err());
        initial["first_message"] = json!(true);
        assert!(first(&initial).is_ok());
        assert!(check(&initial).is_err());
        let mut uncertain = receipt;
        uncertain["delivery"] = json!("uncertain");
        assert!(check(&uncertain).is_err());
    }
}
