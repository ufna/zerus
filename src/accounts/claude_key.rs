//! A Claude profile can authenticate directly from settings.json. Keep the
//! credential in the private transfer pipe and rebuild an allowlisted document
//! on both ends. Never copy the user's settings file or an auth command.
use super::{json, Digest, Path, Sha256, Value};

const KEYS: [&str; 2] = ["ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"];
const OPTIONS: &[&str] = &[
    "ANTHROPIC_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
    "CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY",
    "CLAUDE_CODE_DISABLE_ADAPTIVE_THINKING",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
    "CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL",
    "CLAUDE_CODE_PROMPT_CACHE_TTL",
    "CLAUDE_CODE_EFFORT_LEVEL",
    "_CLAUDE_CODE_EFFORT_LEVEL",
    "MAX_THINKING_TOKENS",
    "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
];

pub(super) struct Settings {
    pub bytes: Vec<u8>,
    pub id: String,
}

fn literal(value: &Value, limit: usize) -> Option<&str> {
    let text = value.as_str()?;
    (!text.is_empty()
        && text.len() <= limit
        && !text.contains(['$', '\0'])
        && !text.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then_some(text)
}

impl Settings {
    pub fn read(home: &Path) -> Option<Self> {
        if !home.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        let bytes = crate::state::hook_health::read_bounded(&home.join("settings.json"), 1 << 20)
            .ok()??;
        Self::project(&serde_json::from_slice(&bytes).ok()?)
    }

    fn project(doc: &Value) -> Option<Self> {
        let env = doc["env"].as_object()?;
        if doc.get("apiKeyHelper").is_some()
            || env.keys().any(|k| {
                k.starts_with("CLAUDE_CODE_USE_")
                    || k.starts_with("CLAUDE_CODE_OAUTH_")
                    || matches!(
                        k.as_str(),
                        "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR" | "ANTHROPIC_PROFILE"
                    )
            })
        {
            return None;
        }
        let mut keys = KEYS.into_iter().filter(|name| env.contains_key(*name));
        let name = keys.next()?;
        let key = literal(&env[name], 16 * 1024)?;
        if keys.next().is_some() {
            return None;
        }
        let mut selected = json!({"env":{name:key}});
        let endpoint = if let Some(value) = env.get("ANTHROPIC_BASE_URL") {
            let url = literal(value, 2048)?;
            let uri = url.parse::<ureq::http::Uri>().ok()?;
            if !matches!(uri.scheme_str(), Some("https" | "http"))
                || uri.host()?.is_empty()
                || uri.authority()?.as_str().contains('@')
                || url.contains(['?', '#', '\\'])
            {
                return None;
            }
            selected["env"]["ANTHROPIC_BASE_URL"] = value.clone();
            url
        } else {
            "https://api.anthropic.com"
        };
        for &option in OPTIONS {
            if let Some(value) = env.get(option) {
                selected["env"][option] = json!(literal(value, 512)?);
            }
        }
        for option in ["model", "effortLevel"] {
            if let Some(value) = doc.get(option) {
                selected[option] = json!(literal(value, 512)?);
            }
        }
        // Account grouping ignores host paths and model preferences. The
        // export guard below still pins every byte of the selected settings.
        let mut digest = Sha256::new();
        digest.update(b"zerus-claude-key-v1\0");
        digest.update(endpoint.trim_end_matches('/'));
        digest.update([0]);
        digest.update(key);
        Some(Self {
            id: format!("{:x}", digest.finalize()),
            bytes: serde_json::to_vec_pretty(&selected).ok()?,
        })
    }

    pub fn revision(&self, auth: &str) -> String {
        let mut digest = Sha256::new();
        digest.update(auth);
        digest.update(&self.bytes);
        format!("{:x}", digest.finalize())
    }

    pub fn import(bytes: &[u8]) -> Option<Vec<u8>> {
        let doc = serde_json::from_slice(bytes).ok()?;
        let settings = Self::project(&doc)?;
        let safe: Value = serde_json::from_slice(&settings.bytes).ok()?;
        (doc == safe).then_some(settings.bytes)
    }
}
