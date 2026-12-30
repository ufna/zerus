//! A narrow SSH operation, never a remote desktop IPC proxy. The sending
//! machine proves a live person turn and signs one reviewed action. The
//! receiving profile supplies the trust anchor independently of that call.
use crate::{config::Config, state::repositories::directory::Directory};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
#[cfg(any(windows, test))]
use serde_json::json;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;

#[cfg(windows)]
mod native;
#[cfg(any(windows, test))]
mod receiver;
#[cfg(windows)]
pub(in crate::desktop) use receiver::background_worker;
#[cfg(unix)]
mod sender;
#[cfg(test)]
mod tests;

const DOMAIN: &[u8] = b"Zerus Windows setup v1\n";
const TTL_MS: i64 = 60_000;
const STORE: &str = "windows-setup-v1";
const USAGE: &str = "usage: hgs @HOST desktop windows-setup review ACTION --machine UUID --json | apply ACTION --machine UUID --review SHA256 --json (repair-folders, install-service, install-notifications, start-service, enable-background)";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    RepairFolders,
    InstallService,
    InstallNotifications,
    StartService,
    EnableBackground,
}
impl Action {
    fn parse(name: &str) -> Result<Self> {
        match name {
            "repair-folders" => Ok(Self::RepairFolders),
            "install-service" => Ok(Self::InstallService),
            "install-notifications" => Ok(Self::InstallNotifications),
            "start-service" => Ok(Self::StartService),
            "enable-background" => Ok(Self::EnableBackground),
            _ => bail!(USAGE),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Controller {
    source: String,
    target: String,
    public_key: String,
    // Omission preserves both the old wire bytes and the old authority.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    allow_start_service: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    allow_background: bool,
}

impl Controller {
    fn allows(&self, action: Action) -> bool {
        match action {
            Action::StartService => self.allow_start_service,
            Action::EnableBackground => self.allow_background,
            Action::RepairFolders | Action::InstallService | Action::InstallNotifications => true,
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Claim {
    source: String,
    target: String,
    action: Action,
    review: String,
    // Preserve the request for correlation, and bind the complete source
    // session, run, conversation and mark without forwarding any user text.
    request: String,
    identity_sha256: String,
    issued_ms: i64,
    expires_ms: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    claim: Claim,
    signature: String,
}

fn uuid(text: &str) -> bool {
    uuid::Uuid::parse_str(text).is_ok_and(|v| !v.is_nil() && v.to_string() == text)
}
fn digest(value: &impl Serialize) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(value)?)))
}

fn hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn started_instance(detail: &Value, scope: &Value) -> bool {
    detail["instance"]
        .as_str()
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok_and(|instance| !instance.is_nil()))
        && detail["epoch"].as_str().is_some_and(uuid)
        && detail["generation"].is_u64()
        && detail["session"]
            .as_u64()
            .is_some_and(|id| (1..=i32::MAX as u64).contains(&id))
        && detail["session"] == scope["start"]["session"]
}

// A settled mode choice describes the selected task. Writer ownership can
// still be activating. Report it only from this exact service and grant.
#[cfg(any(windows, test))]
fn observed_mode<'a>(status: &'a Value, scope: &Value, detail: &Value) -> Result<&'a Value> {
    let life = &status["lifecycle"];
    let owner = &status["desktop_ownership"];
    let active = status["ownership"] == "background_service" && status["writers_enabled"] == true;
    ensure!(
        life["configuration"] == scope["configuration"]
            && life["ipc_ready"] == true
            && life["mode"] == "background"
            && life["epoch"] == detail["service_epoch"]
            && life["generation"] == detail["service_generation"]
            && life["effective_mode"] == if active { "background" } else { "passive" }
            && owner["configuration"] == scope["configuration"]
            && owner["journal"] == scope["background"]["journal"]
            && owner["owner_epoch"] == scope["background"]["owner_epoch"]
            && owner["state"] == "service"
            && owner["identity_current"] == true
            && owner["rearm_required"] == false,
        "Windows background state changed. Inspect the original mode-result and current status."
    );
    Ok(&life["effective_mode"])
}

/// A mode change is confirmed only by its durable exact original-ID choice
/// tied to the same Service Grant and the freshly running background epoch.
fn settled_choice(detail: &Value, request: &str, scope: &Value) -> bool {
    let receipt = &detail["receipt"];
    let bound = &receipt["scope"];
    let mode = &scope["background"];
    let epoch = &detail["service_epoch"];
    detail["schema"] == 1
        && detail["abi"] == "desktop-registration-mode-v1"
        && detail["read_only"] == true
        && detail["configuration"] == scope["configuration"]
        && detail["code"] == "original_choice_result"
        && matches!(
            detail["effective_mode"].as_str(),
            Some("passive" | "background")
        )
        && detail["request_id"] == request
        && detail["outcome"] == "settled"
        && receipt["request"] == request
        && receipt["desired"] == "background"
        && receipt["phase"] == "settled"
        && epoch.as_str().is_some_and(uuid)
        && *epoch != scope["task"]["service_epoch"]
        && detail["service_generation"].is_u64()
        && bound["service_epoch"] == *epoch
        && bound["generation"] == detail["service_generation"]
        && mode["journal"].as_str().is_some_and(uuid)
        && mode["owner_epoch"].as_str().is_some_and(uuid)
        && bound["journal"] == mode["journal"]
        && bound["owner_epoch"] == mode["owner_epoch"]
}

fn scope_digest(target: &str, action: Action, scope: &Value) -> Result<String> {
    ensure!(
        scope.is_object() && serde_json::to_vec(scope)?.len() <= 8192,
        "Invalid Windows setup scope"
    );
    digest(&(target, action, scope))
}

impl Claim {
    fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = DOMAIN.to_vec();
        serde_json::to_writer(&mut bytes, self)?;
        Ok(bytes)
    }

    fn validate(&self, now: i64) -> Result<()> {
        ensure!(
            uuid(&self.source)
                && uuid(&self.target)
                && self.source != self.target
                && uuid(&self.request)
                && hash(&self.identity_sha256)
                && hash(&self.review),
            "Invalid Windows setup identity"
        );
        ensure!(
            self.issued_ms > 0
                && self.expires_ms > self.issued_ms
                && self.expires_ms - self.issued_ms <= TTL_MS
                && now >= self.issued_ms.saturating_sub(5000)
                && now < self.expires_ms,
            "Windows setup request expired or clocks disagree"
        );
        Ok(())
    }

    // One slot per source message, destination and action. Never recycle
    // the slot with a changed preview, a second signature or a new deadline.
    fn reserve(&self, dir: &Directory, prefix: &str) -> Result<()> {
        let id = digest(&(&self.source, &self.target, self.action, &self.request))?;
        let file = dir.write_new_file(&format!("{prefix}-{id}.json"), &serde_json::to_vec(self)?)
            .map_err(|_| anyhow!("Windows setup already reserved or storage unavailable. Check current status before a new request"))?;
        file.sync_all()?;
        dir.verify().map_err(anyhow::Error::msg)
    }
}

fn directory(config: &Config, create: bool) -> Result<Directory> {
    let root = Directory::open(&config.dir).map_err(anyhow::Error::msg)?;
    let dir = match root.child(STORE) {
        Ok(dir) => dir,
        Err(_) if create => root
            .create(STORE, &format!(".setup-{}", uuid::Uuid::new_v4()))
            .map_err(anyhow::Error::msg)?,
        Err(_) => bail!("Windows setup has no provisioned controller"),
    };
    ensure!(
        dir.private().map_err(anyhow::Error::msg)?,
        "Unsafe Windows setup directory"
    );
    Ok(dir)
}

fn read_private(dir: &Directory, name: &str, cap: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    dir.read_private(name)
        .map_err(anyhow::Error::msg)?
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= cap, "Oversized Windows setup file");
    dir.verify().map_err(anyhow::Error::msg)?;
    Ok(bytes)
}

pub(super) fn dispatch(config: &Config, target: &str, args: &[String]) -> Result<Value> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    #[cfg(unix)]
    if !crate::state::guarded() {
        return sender::dispatch(config, target, &words);
    }
    #[cfg(windows)]
    if target.is_empty() && crate::state::guarded() {
        return receiver::dispatch(config, &words);
    }
    bail!(USAGE)
}
