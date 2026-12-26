//! Claude Code owns gateway discovery. Reads here are local to the account,
//! never contact the gateway and never retain the settings or credentials.
use super::{hook_health, safe_model, string, ModelOption};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

const MAX_FILE: usize = 1024 * 1024;
type Stamp = (SystemTime, u64);
type Entry = (Stamp, Stamp, Vec<ModelOption>);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE as u64 {
        return None;
    }
    Some((meta.modified().ok()?, meta.len()))
}

fn read(path: &Path) -> Option<Value> {
    let bytes = hook_health::read_bounded(path, MAX_FILE).ok()??;
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn models(home: &Path) -> Option<Vec<ModelOption>> {
    static CACHE: OnceLock<Mutex<BTreeMap<PathBuf, Entry>>> = OnceLock::new();
    let path = home.join("cache/gateway-models.json");
    let config = home.join("settings.json");
    let discovery = stamp(&path)?;
    let settings = stamp(&config)?;
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(entries) = cache.lock() {
        if let Some((a, b, models)) = entries.get(home) {
            if (*a, *b) == (discovery, settings) {
                return Some(models.clone());
            }
        }
    }
    let profile = read(&config)?;
    let env = &profile["env"];
    let base = string(env, "ANTHROPIC_BASE_URL");
    if !matches!(
        string(env, "CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY"),
        "1" | "true"
    ) || !(base.starts_with("https://") || base.starts_with("http://"))
        || env
            .as_object()?
            .keys()
            .any(|key| key.starts_with("CLAUDE_CODE_USE_"))
        || profile["modelPicker"]["replaceBuiltInOptions"] == true
    {
        return None;
    }
    let data = read(&path)?;
    if string(&data, "baseUrl") != base || data["fetchedAt"].as_u64()? == 0 {
        return None;
    }
    let mut ids = BTreeSet::new();
    let mut models = Vec::new();
    for row in data["models"].as_array()?.iter().take(1000) {
        let id = string(row, "id");
        let lower = id.to_ascii_lowercase();
        if !safe_model(id)
            || id.contains(char::is_whitespace)
            || !(lower.contains("claude") || lower.contains("anthropic"))
            || !ids.insert(id)
        {
            continue;
        }
        let short = native_name(id);
        let display = string(row, "display_name");
        let label = if display == id || !safe_model(display) {
            short
                .as_ref()
                .map_or_else(|| id.to_owned(), |name| format!("Claude {name}"))
        } else {
            display.to_owned()
        };
        // A gateway can supply arbitrary labels. Only the exact native ID
        // establishes an alternate versioned name for a picker or receipt.
        let alias = short.filter(|name| label.strip_prefix("Claude ") == Some(name));
        // Discovery has no thinking metadata. Use the verified Claude 5
        // picker levels only for its native IDs, never for a provider alias.
        let efforts = if matches!(
            id,
            "claude-opus-5-5"
                | "claude-opus-5-6"
                | "claude-sonnet-5-5"
                | "claude-sonnet-5-6"
                | "claude-haiku-5-5"
                | "claude-fable-5-2"
        ) {
            ["low", "medium", "high", "xhigh", "max"]
                .map(String::from)
                .to_vec()
        } else {
            Vec::new()
        };
        models.push(ModelOption {
            speeds: Vec::new(),
            id: id.into(),
            label,
            claude_alias: alias,
            default_effort: efforts.get(1).cloned().unwrap_or_default(),
            efforts,
        });
        if models.len() == 65 {
            break;
        }
    }
    if models.is_empty() || stamp(&path)? != discovery || stamp(&config)? != settings {
        return None;
    }
    if let Ok(mut entries) = cache.lock() {
        if entries.len() >= 64 {
            entries.clear();
        }
        entries.insert(home.to_owned(), (discovery, settings, models.clone()));
    }
    Some(models)
}

fn native_name(id: &str) -> Option<String> {
    let (family, version) = id.strip_prefix("claude-")?.split_once('-')?;
    let family = match family {
        "opus" => "Opus",
        "sonnet" => "Sonnet",
        "haiku" => "Haiku",
        "fable" => "Fable",
        _ => return None,
    };
    let (major, minor) = version.split_once('-')?;
    if ![major, minor]
        .iter()
        .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(format!("{family} {major}.{minor}"))
}
