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
pub(super) mod grant;
#[cfg(windows)]
mod native;
#[cfg(windows)]
pub(in crate::desktop) use grant::{Ticket, OP};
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
const USAGE: &str = "usage: hgs @HOST desktop windows-setup review ACTION --machine UUID --json | apply ACTION --machine UUID --review SHA256 --json (repair-folders, install-service, install-notifications, start-service, refresh-passive, refresh-service, grant-background, enable-background)";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    RepairFolders,
    InstallService,
    InstallNotifications,
    StartService,
    EnableBackground,
    RefreshPassive,
    RefreshService,
    GrantBackground,
}
impl Action {
    fn parse(name: &str) -> Result<Self> {
        match name {
            "repair-folders" => Ok(Self::RepairFolders),
            "install-service" => Ok(Self::InstallService),
            "install-notifications" => Ok(Self::InstallNotifications),
            "start-service" => Ok(Self::StartService),
            "refresh-passive" => Ok(Self::RefreshPassive),
            "refresh-service" => Ok(Self::RefreshService),
            "grant-background" => Ok(Self::GrantBackground),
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    allow_refresh_passive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_grant: Option<Pair>,
    // Authorize only the selected replacement, never an arbitrary staged CLI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh_service_cli: Option<String>,
}

// Independently deployed hashes. No request chooses a program or an installation path.
#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Pair {
    gui: String,
    cli: String,
    version: String,
    commit: String,
}
impl Pair {
    fn valid(&self) -> bool {
        hash(&self.gui)
            && hash(&self.cli)
            && self.gui != self.cli
            && self.commit.len() == 40
            && self
                .commit
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && !self.version.is_empty()
            && self.version.len() <= 64
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
    }
}
impl Controller {
    fn allows(&self, action: Action) -> bool {
        match action {
            Action::StartService => self.allow_start_service,
            Action::EnableBackground => self.allow_background,
            Action::RefreshPassive => self.allow_refresh_passive,
            Action::RefreshService => self.refresh_service_cli.as_deref().is_some_and(hash),
            Action::GrantBackground => self.first_grant.as_ref().is_some_and(Pair::valid),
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

// The same person message may authorize both a refresh and a distinct first
// mode choice. They cannot share an original ID in the registration journal.
fn passive_refresh_id(request: &str) -> String {
    refresh_id(b"Zerus initial passive refresh v1\n", request)
}

fn service_refresh_id(request: &str) -> String {
    refresh_id(b"Zerus background service refresh v1\n", request)
}

fn refresh_id(domain: &[u8], request: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(domain);
    digest.update(request);
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest.finalize()[..16]);
    bytes[6] = (bytes[6] & 15) | 0x80;
    bytes[8] = (bytes[8] & 63) | 0x80;
    uuid::Uuid::from_bytes(bytes).to_string()
}

fn settled_refresh(detail: &Value, request: &str, scope: &Value) -> bool {
    let id = passive_refresh_id(request);
    let receipt = &detail["receipt"];
    let expected = &scope["passive"];
    let ready = &receipt["ready"];
    detail["schema"] == 1
        && detail["read_only"] == true
        && detail["refresh_abi"] == "desktop-registration-refresh-v1"
        && detail["request_id"] == id
        && detail["outcome"] == "settled"
        && detail["configuration"] == scope["configuration"]
        && receipt["request"] == id
        && receipt["phase"] == "settled"
        && receipt["scope"] == expected["scope"]
        && receipt["original"] == expected["original"]
        && receipt["scope"]["kind"] == "initial_passive_refresh"
        && receipt["scope"]["mode"] == "passive"
        && receipt["scope"]["journal"].as_str().is_some_and(uuid)
        && receipt["scope"]["passive_binding"]
            .as_str()
            .is_some_and(hash)
        && receipt["scope"]["owner_epoch"].is_null()
        && receipt["original"]["epoch"] == scope["task"]["service_epoch"]
        && receipt["scope"]["original_generation"] == scope["task"]["service_generation"]
        && ready["instance"]["epoch"].as_str().is_some_and(uuid)
        && ready["instance"]["epoch"] != scope["task"]["service_epoch"]
        && ready["generation"].is_u64()
}

fn service_target(scope: &Value, cli: Option<&str>) -> bool {
    let task = &scope["task"];
    let original = &scope["service"]["original"];
    let target = &scope["service"]["scope"];
    cli.is_some_and(hash)
        && scope["stable"]["sha256"].as_str() == cli
        && scope["cli"] == scope["stable"]
        && task["registered"] == true
        && task["state"] == 4
        && task["running_mode"] == "background"
        && task["selected_mode"] == "background"
        && target["kind"] == "original_instance_refresh"
        && target["mode"] == "background"
        && target["journal"].as_str().is_some_and(uuid)
        && target["owner_epoch"].as_str().is_some_and(uuid)
        && target["grant_binding"].as_str().is_some_and(hash)
        && target["selection"].as_str().is_some_and(hash)
        && target["passive_binding"].is_null()
        && target["original_image"] != target["replacement_image"]
        && scope["stable"]["identity"]
            .as_str()
            .is_some_and(|id| id.replace(':', "") == target["replacement_image"])
        && original["epoch"].as_str().is_some_and(uuid)
        && original["epoch"] == task["service_epoch"]
        && target["original_generation"].is_u64()
        && target["original_generation"] == task["service_generation"]
}

fn settled_service(detail: &Value, request: &str, scope: &Value) -> bool {
    let id = service_refresh_id(request);
    let receipt = &detail["receipt"];
    let old = &receipt["original"];
    let ready = &receipt["ready"];
    let new = &ready["instance"];
    let instance = |value: &Value| {
        let guid = uuid::Uuid::parse_str(value["guid"].as_str()?).ok()?;
        let pid = u32::try_from(value["pid"].as_u64()?).ok()?;
        let birth = value["birth"].as_u64()?;
        (!guid.is_nil() && pid > 0 && birth > 0).then_some((guid, (pid, birth)))
    };
    service_target(scope, scope["stable"]["sha256"].as_str())
        && detail["schema"] == 1
        && detail["read_only"] == true
        && detail["refresh_abi"] == "desktop-registration-refresh-v1"
        && detail["request_id"] == id
        && detail["outcome"] == "settled"
        && detail["configuration"] == scope["configuration"]
        && detail.get("pending").is_some_and(Value::is_null)
        && detail.get("lost_original").is_some_and(Value::is_null)
        && receipt["request"] == id
        && receipt["phase"] == "settled"
        && receipt["scope"] == scope["service"]["scope"]
        && *old == scope["service"]["original"]
        && instance(old)
            .zip(instance(new))
            .is_some_and(|(a, b)| a.0 != b.0 && a.1 != b.1)
        && new["epoch"].as_str().is_some_and(uuid)
        && new["epoch"] != old["epoch"]
        && ready["generation"]
            .as_u64()
            .is_some_and(|n| n <= 9_007_199_254_740_991)
}

fn confirmed_grant(detail: &Value, request: &str, scope: &Value) -> bool {
    let owner = &detail["current"];
    detail["accepted"] == true
        && detail["durable"] == true
        && detail["request_id"] == request
        && detail["action"] == "grant"
        && detail["revision"] == 1
        && detail["configuration"] == scope["configuration"]
        && detail["journal"] == scope["grant"]["journal"]
        && detail["journal"].as_str().is_some_and(uuid)
        && owner["request_id"] == request
        && owner["revision"] == 1
        && owner["state"] == "service"
        && owner["rearm_required"] == false
        && owner["identity_current"] == true
        && owner["configuration"] == scope["configuration"]
        && owner["owner_epoch"].as_str().is_some_and(uuid)
        && owner["journal"] == detail["journal"]
        && detail["outcome"]["state"] == "granted"
        && detail["outcome"]["owner_epoch"] == owner["owner_epoch"]
        && detail["connected_at_startup"] == true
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
    if target.is_empty() && !crate::state::guarded() && words == ["check-service-update", "--json"]
    {
        return native::check_service_update(config);
    }
    #[cfg(windows)]
    if target.is_empty() && crate::state::guarded() {
        return receiver::dispatch(config, &words);
    }
    bail!(USAGE)
}

#[cfg(any(windows, test))]
fn first_actor(status: &Value, scope: &Value) -> bool {
    let life = &status["lifecycle"];
    let owner = &status["desktop_ownership"];
    life["mode"] == "passive"
        && life["effective_mode"] == "passive"
        && life["ipc_ready"] == true
        && life["configuration"] == scope["configuration"]
        && life["epoch"].as_str().is_some_and(uuid)
        && life["epoch"] == scope["task"]["service_epoch"]
        && life["generation"].is_u64()
        && life["generation"] == scope["task"]["service_generation"]
        && status["writers_enabled"] == false
        && status["executable_upgrade"].is_null()
        && owner["configuration"] == scope["configuration"]
        && owner["revision"] == 0
        && owner["journal"].as_str().is_some_and(uuid)
        && owner["journal"] == scope["grant"]["journal"]
        && owner["state"] == "passive"
        && owner["rearm_required"] == false
        && owner["identity_current"] == false
        && owner["request_id"].is_null()
        && owner["owner_epoch"].is_null()
}

#[cfg(all(windows, test))]
pub(in crate::desktop) fn check_pinned_profile(config: &Config) -> Result<()> {
    let dir = directory(config, false)?;
    let pin = receiver::policy(&dir)?;
    ensure!(
        dir.private().map_err(anyhow::Error::msg)?
            && Some(pin.target) == crate::swarm::existing_local_node_id(config),
        "Profile changed"
    );
    Ok(())
}
