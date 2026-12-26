use super::super::{claude_gateway, safe_model, string, valid, ModelOption, MAX_TAIL};
use super::Snapshot;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

// Claude reports availability together with the catalog, including when a
// stale signed catalog can still supply picker labels.
fn snapshot(models: Vec<ModelOption>, unavailable: bool) -> Snapshot {
    Snapshot {
        models,
        unavailable: Some(unavailable),
    }
}

/// Claude Code caches its account's signed model catalog for the /model picker.
/// The picker lists main models and its expandable overflow section.
fn newest_claude_catalog(home: &Path) -> Option<(Option<SystemTime>, u64, PathBuf)> {
    let entries = fs::read_dir(home.join("cache").join("model-catalog")).ok()?;
    // One file per account and organization; the newest belongs to this sign-in.
    entries
        .flatten()
        .take(64)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with("-cc.json"))
        .filter_map(|entry| {
            let meta = entry.metadata().ok().filter(|meta| meta.is_file())?;
            Some((meta.modified().ok(), meta.len(), entry.path()))
        })
        .max_by_key(|(modified, _, _)| *modified)
}

fn claude_models(value: &Value) -> Vec<ModelOption> {
    let catalog = &value["catalog"];
    if value["version"] != 2 || string(catalog, "surface") != "cc" {
        return vec![];
    }
    let defaults = catalog["state"]["thinking_by_model"].as_array();
    let mut models = Vec::new();
    for entry in catalog["config"]["models"]
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
    {
        let (id, label) = (string(entry, "id"), string(entry, "name"));
        if !["main", "overflow"].contains(&string(entry, "section"))
            || !safe_model(id)
            || !safe_model(label)
        {
            continue;
        }
        let thinking = &entry["thinking"];
        let options = thinking["effort_options"]
            .as_array()
            .filter(|_| string(thinking, "type") == "effort");
        let efforts: Vec<String> = options
            .into_iter()
            .flatten()
            .map(|option| string(option, "id"))
            .filter(|value| valid(value))
            .map(str::to_owned)
            .collect();
        let recommended = options.into_iter().flatten().find_map(|option| {
            (option["badge"]["message"] == "Recommended").then(|| string(option, "id").to_owned())
        });
        let default_effort = defaults
            .into_iter()
            .flatten()
            .find(|state| string(state, "id") == id)
            .map(|state| string(&state["thinking"], "effort").to_owned())
            .filter(|value| efforts.contains(value))
            .or(recommended.filter(|value| efforts.contains(value)))
            .unwrap_or_default();
        models.push(ModelOption {
            speeds: Vec::new(),
            claude_alias: None,
            id: id.into(),
            label: label.into(),
            efforts,
            default_effort,
        });
    }
    models
}

pub(super) fn catalog(home: &Path) -> Snapshot {
    if let Some(models) = claude_gateway::models(home) {
        return snapshot(models, false);
    }
    type Cached = (u64, Option<SystemTime>, Vec<ModelOption>, Option<f64>);
    static CACHE: OnceLock<Mutex<BTreeMap<PathBuf, Cached>>> = OnceLock::new();
    let Some((modified, size, path)) = newest_claude_catalog(home) else {
        return snapshot(vec![], true);
    };
    let cache = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    let cached = cache
        .lock()
        .ok()
        .and_then(|entries| entries.get(&path).cloned());
    let (models, stale_at) = match cached {
        Some((cached_size, stamp, models, stale_at))
            if cached_size == size && stamp == modified =>
        {
            (models, stale_at)
        }
        _ => {
            let Some(value) = File::open(&path).ok().and_then(|file| {
                serde_json::from_reader::<_, Value>(BufReader::new(file.take(MAX_TAIL))).ok()
            }) else {
                return snapshot(vec![], true);
            };
            let stale_at = value["staleAt"].as_f64().filter(|stale| stale.is_finite());
            let models = claude_models(&value);
            if let Ok(mut entries) = cache.lock() {
                entries.insert(path, (size, modified, models.clone(), stale_at));
            }
            (models, stale_at)
        }
    };
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.0;
    let unavailable = models.is_empty() || stale_at.is_none_or(|stale| stale <= now);
    snapshot(models, unavailable)
}

pub(super) fn efforts(home: &Path, model: &str) -> Vec<String> {
    catalog(home)
        .models
        .into_iter()
        .find(|option| option.id == model)
        .map(|option| option.efforts)
        .unwrap_or_default()
}
