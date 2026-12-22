//! Profile-local Codex provider authentication and model catalog selection.
use super::Config;
use crate::platform;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

// Codex can run the provider's key helper as soon as the App Server
// starts, before account/read. Inspect a selected command locally.
pub(super) struct CodexProvider {
    pub(super) configured: bool,
    pub(super) revision: [u8; 32],
    catalog: Option<PathBuf>,
    account_id: Option<String>,
}

impl CodexProvider {
    pub(super) fn load(home: &Path) -> Option<Self> {
        Self::read(home, None)
    }

    // Only account discovery may read a managed key source. Catalog path
    // resolution in the hot session listing path never needs a credential.
    pub(super) fn for_account(config: &Config, id: &str, home: &Path) -> Option<Self> {
        let managed = !id.starts_with("native-") && home == super::profile_home(config, id);
        Self::read(home, managed.then_some(config))
    }

    pub(super) fn status(&self) -> Value {
        let mut identity = json!({});
        if self.configured {
            identity["auth_method"] = json!("api_key");
            if let Some(id) = &self.account_id {
                identity["account_id"] = json!(id);
            }
        }
        json!({
            "identity": identity,
            "status": if self.configured { "configured" } else { "signed_out" },
            "windows": [], "source": "Codex configuration",
        })
    }

    pub(super) fn identified(&self) -> bool {
        self.account_id.is_some()
    }

    fn read(home: &Path, managed: Option<&Config>) -> Option<Self> {
        let bytes = crate::state::hook_health::read_bounded(&home.join("config.toml"), 1024 * 1024)
            .ok()??;
        let text = std::str::from_utf8(&bytes).ok()?;
        if !text.contains("model_provider") {
            return None;
        }
        let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
        let profile = doc
            .get("profile")
            .and_then(|v| doc.get("profiles")?.get(v.as_str()?));
        let name = profile
            .and_then(|p| p.get("model_provider"))
            .or_else(|| doc.get("model_provider"))?
            .as_str()?;
        let provider = doc.get("model_providers")?.get(name)?;
        let auth = provider.get("auth")?;
        let command = auth.get("command")?.as_str()?;
        let configured = !name.trim().is_empty()
            && name != "openai"
            && provider
                .get("requires_openai_auth")
                .is_none_or(|v| v.as_bool() == Some(false))
            && provider.get("env_key").is_none()
            && provider.get("experimental_bearer_token").is_none()
            && provider
                .get("name")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty())
            && provider
                .get("base_url")
                .and_then(|v| v.as_str())
                .is_some_and(|url| {
                    url.strip_prefix("https://")
                        .or_else(|| url.strip_prefix("http://"))
                        .is_some_and(|rest| !rest.starts_with('/') && !rest.trim().is_empty())
                })
            && auth.get("args").is_none_or(|args| {
                args.as_array()
                    .is_some_and(|a| a.iter().all(|arg| arg.is_str()))
            })
            && Path::new(command).is_absolute()
            && platform::executable(command);
        // An edit to the selected route or a missing executable invalidates
        // cached identity and quotas. Unrelated project trust edits do not.
        let account_id = managed.filter(|_| configured).and_then(|config| {
            let args = auth.get("args")?.as_array()?;
            credential::identity(
                config,
                home,
                provider.get("base_url")?.as_str()?,
                command,
                args,
            )
        });
        let mut revision = Sha256::new();
        revision.update(format!("{name}\0{provider}"));
        if let Some(id) = &account_id {
            revision.update(b"\0");
            revision.update(id.as_bytes());
        }
        let revision = revision.finalize().into();
        let catalog = profile
            .and_then(|p| p.get("model_catalog_json"))
            .or_else(|| doc.get("model_catalog_json"))
            .map(|v| PathBuf::from(v.as_str().unwrap_or_default()));
        Some(Self {
            configured,
            revision,
            account_id,
            catalog,
        })
    }
}

mod credential;

// Session listing asks twice per session. Cache only the selected path,
// never provider settings or credentials. A configured catalog takes
// precedence even when missing, so stale OpenAI models cannot replace it.
pub(crate) fn catalog_path(home: &Path) -> Option<PathBuf> {
    type Entry = (u64, SystemTime, Option<PathBuf>);
    static CACHE: OnceLock<Mutex<std::collections::BTreeMap<PathBuf, Entry>>> = OnceLock::new();
    let default = home.join("models_cache.json");
    let Ok(meta) = std::fs::symlink_metadata(home.join("config.toml")) else {
        return Some(default);
    };
    let modified = meta.modified().ok()?;
    let cache = CACHE.get_or_init(Default::default);
    if let Some((size, stamp, path)) = cache.lock().ok()?.get(home) {
        if *size == meta.len() && *stamp == modified {
            return path.clone();
        }
    }
    let path = match CodexProvider::load(home).and_then(|route| route.catalog) {
        None => Some(default),
        Some(path) => {
            // Only a direct file of this profile can supply public model rows.
            let path = home.join(path);
            (path.parent() == Some(home) && path.extension().is_some_and(|ext| ext == "json"))
                .then_some(path)
        }
    };
    if let Ok(mut entries) = cache.lock() {
        if entries.len() >= 64 {
            entries.clear();
        }
        entries.insert(home.to_owned(), (meta.len(), modified, path.clone()));
    }
    path
}
