//! A forwarded parent is only a display hint. The issuing hgs must still hold
//! its one-use voucher when a configured peer calls back over authenticated SSH.
//! No command arguments, identities or prompts are saved here.
use crate::state::{parent_link, string};
use crate::swarm::remote_project::RemoteProject;
use crate::{config::Config, machines, platform};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};
use uuid::Uuid;

fn peer(config: &Config, host: &str) -> bool {
    !config.peers_from_environment
        && !config.is_self(host)
        && config.peers.iter().any(|name| name == host)
        && !host.starts_with('-')
        && !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn digest(target: &str, agent: &str, args: &[String], parent: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(json!([target, agent, args, parent]).to_string())
    )
}

pub(crate) struct Voucher {
    lock: File,
    path: std::path::PathBuf,
}

impl Drop for Voucher {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn save(root: &Path, id: &Uuid, hash: &str) -> Option<Voucher> {
    let dir = root.join("child-launch-proofs");
    platform::private_dir(&dir).ok()?;
    if !platform::verify_private(&dir, platform::Private::Directory).ok()? {
        return None;
    }
    let path = dir.join(id.to_string());
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .ok()?;
    let mut voucher = Voucher { lock: file, path };
    voucher.lock.try_lock().ok()?;
    voucher.lock.write_all(hash.as_bytes()).ok()?;
    Some(voucher)
}

/// Only called on the proven local caller branch, before the SSH child starts.
pub(crate) fn issue(
    config: &Config,
    target: &str,
    agent: &str,
    args: &[String],
    link: &mut String,
) -> Option<Voucher> {
    if !peer(config, target)
        || !matches!(agent, "codex" | "claude" | "kimi")
        || !args.iter().any(|a| a == "--new")
        || !args.iter().any(|a| a == "-d")
        || args
            .iter()
            .any(|a| matches!(a.as_str(), "--dry-run" | "--parent" | "--parent-link"))
    {
        return None;
    }
    let mut parent = parent_link::forwarded_link(link).ok()?;
    if !complete(&parent) {
        return None;
    }
    parent["source"] = json!("forwarded");
    let id = Uuid::new_v4();
    let voucher = save(&config.state, &id, &digest(target, agent, args, &parent))?;
    parent["source"] = json!("launch");
    parent["startup"] = json!(id.to_string());
    let encoded: String = parent
        .to_string()
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect();
    if encoded.len() > 8192 {
        return None;
    }
    *link = encoded;
    Some(voucher)
}

pub(crate) fn redeem(root: &Path, id: &str, hash: &str) -> Option<()> {
    let id = Uuid::parse_str(id).ok()?;
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let path = root.join("child-launch-proofs").join(id.to_string());
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .ok()?;
    if !platform::verify_private_file(&file).ok()?
        || file.metadata().ok()?.modified().ok()?.elapsed().ok()? > Duration::from_secs(60)
        || !matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
    {
        return None;
    }
    let mut saved = String::new();
    file.take(65).read_to_string(&mut saved).ok()?;
    if saved != hash {
        return None;
    }
    // Concurrent redeemers must win the same unlink before claiming success.
    std::fs::remove_file(path).ok()
}

fn complete(parent: &Value) -> bool {
    parent_link::valid(parent)
        && ["session_id", "run_id", "conversation_id"]
            .iter()
            .all(|k| !string(parent, k).is_empty())
}

pub(super) fn verified(config: &Config, agent: &str, args: &[String], parent: &Value) -> bool {
    if !complete(parent) || parent_link::claimed_launch() {
        return false;
    }
    if parent["source"] == "launch" {
        return parent_link::caller_is_parent(&json!({"parent":parent}));
    }
    let host = string(parent, "host");
    if parent["source"] != "forwarded" || !peer(config, host) {
        return false;
    }
    let Some(id) = parent_link::STARTUP.get() else {
        return false;
    };
    let Some(at) = args
        .iter()
        .take_while(|a| a.as_str() != "--")
        .position(|a| a == "--parent-link")
    else {
        return false;
    };
    if at + 1 >= args.len() {
        return false;
    }
    let mut original = args.to_vec();
    original.drain(at..at + 2);
    let hash = digest(config.host(), agent, &original, parent);
    check_peer(config, host, id, &hash)
}

fn check_peer(config: &Config, host: &str, id: &Uuid, hash: &str) -> bool {
    let mut ssh = platform::ssh();
    ssh.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=2",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ClearAllForwardings=yes",
        "-T",
    ])
    .args(machines::ssh_options(config, host))
    .arg(host)
    .arg(format!(
        "~/.local/bin/hgs __state child-launch-proof-v1 {id} {hash}"
    ));
    matches!(platform::run_bounded(&mut ssh,[128,1024],Instant::now()+Duration::from_secs(3),&||false),
        Ok((status,out,_)) if status.success() && out == b"verified\n")
}

// Distinct one-use vouchers. Neither code path can spend the other one's
// voucher: a project digest includes its purpose and all placement metadata.
fn project_digest(agent: &str, args: &[String], project: &RemoteProject) -> String {
    format!(
        "{:x}",
        Sha256::digest(json!(["child-project-v1", agent, args, project]).to_string())
    )
}

/// Called only on the process-proven forwarding branch. Older peers keep
/// exactly the original link and startup capability negotiation.
pub(crate) fn issue_project(
    config: &Config,
    target: &str,
    expected: Option<&str>,
    agent: &str,
    args: &[String],
    link: &str,
) -> Option<(Voucher, String)> {
    if !peer(config, target)
        || agent == "fork"
        || args.iter().take_while(|a| a.as_str() != "--").any(|a| {
            matches!(
                a.as_str(),
                "--dry-run" | "--parent" | "--parent-link" | "--resume" | "--fresh"
            )
        })
    {
        return None;
    }
    let mut wire = parent_link::forwarded_link(link).ok()?;
    if !complete(&wire) {
        return None;
    }
    let mut parent = wire.clone();
    parent.as_object_mut()?.remove("startup");
    let project = RemoteProject::capture(config, target, expected, parent)?;
    let id = Uuid::new_v4();
    let voucher = save(&config.state, &id, &project_digest(agent, args, &project))?;
    wire["placement"] = json!([id.to_string(), project]);
    let encode = |v: &Value| {
        v.to_string()
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let full = encode(&wire);
    if full.len() > 8192 {
        return None;
    }
    let select = if wire.as_object_mut()?.remove("startup").is_some() {
        let plain = encode(&wire);
        format!(
            r#"if printf '%s\n' "$caps" | grep -qEx '[[:space:]]*child-startup-trust-v1[[:space:]]*'; then set -- --parent-link {full}; else set -- --parent-link {plain}; fi;"#
        )
    } else {
        format!("set -- --parent-link {full};")
    };
    Some((
        voucher,
        format!(
            r#"if printf '%s\n' "$caps" | grep -qEx '[[:space:]]*child-project-v1[[:space:]]*'; then {select} fi;"#
        ),
    ))
}

/// No authority comes from the forwarded label or project. The issuer must
/// still be running, on the configured Swarm computer named by the link.
pub(crate) fn verify_project(
    config: &Config,
    agent: &str,
    args: &[String],
) -> Option<RemoteProject> {
    let at = args
        .iter()
        .take_while(|a| a.as_str() != "--")
        .position(|a| a == "--parent-link")?;
    let mut parent = parent_link::forwarded_link(args.get(at + 1)?).ok()?;
    let fields = parent.as_object_mut()?;
    let (id, project): (String, RemoteProject) =
        serde_json::from_value(fields.remove("placement")?).ok()?;
    let id = Uuid::parse_str(&id).ok()?;
    fields.remove("startup");
    parent["source"] = json!("forwarded");
    if !complete(&parent) || parent_link::claimed_launch() || !project.matches(&parent) {
        return None;
    }
    let host = project.callback_peer(config)?;
    if !peer(config, &host) {
        return None;
    }
    let mut original = args.to_vec();
    original.drain(at..at + 2);
    let hash = project_digest(agent, &original, &project);
    check_peer(config, &host, &id, &hash).then_some(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_live_exact_voucher_can_be_redeemed_once() {
        let tmp = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        let hash = digest(
            "target",
            "codex",
            &["--new".into()],
            &json!({"run_id":"run"}),
        );
        let voucher = save(tmp.path(), &id, &hash).unwrap();
        let check = |key: &str| redeem(tmp.path(), &id.to_string(), key);
        assert!(check(&"b".repeat(64)).is_none());
        assert_eq!(check(&hash), Some(()));
        assert!(check(&hash).is_none());
        drop(voucher);
        let voucher = save(tmp.path(), &id, &hash).unwrap();
        voucher.lock.unlock().unwrap();
        assert!(check(&hash).is_none());
        drop(voucher);
        assert!(check(&hash).is_none());
    }
}
