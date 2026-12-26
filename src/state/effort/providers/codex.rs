use super::super::{codex_models, safe_model, string, valid_for, ModelOption};
use super::Snapshot;
use serde_json::Value;
use std::path::Path;

// The native picker and hotkeys walk regular choices (including Persistent)
// before advanced choices, even when the catalog lists Persistent last.
fn codex_levels(entry: &Value) -> Vec<String> {
    let mut levels: Vec<_> = entry["supported_reasoning_levels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|level| level["effort"].as_str())
        .filter(|level| valid_for("codex", level))
        .map(str::to_owned)
        .collect();
    levels.sort_by_key(|level| match level.as_str() {
        "max" => 1,
        "ultra" => 2,
        _ => 0,
    });
    levels
}

// New catalogs advertise service tier IDs. Some older catalogs supply
// only additional_speed_tiers. Never project arbitrary provider strings.
fn speed_options(entry: &Value) -> Vec<String> {
    let offered = |name| {
        entry["additional_speed_tiers"].as_array().into_iter().flatten().take(16).any(|s| s == name)
            || entry["service_tiers"].as_array().into_iter().flatten().take(16).any(|s| s["id"] == name)
    };
    let mut speeds = Vec::new();
    if offered("fast") || offered("priority") { speeds.push("fast".into()); }
    if offered("ultrafast") { speeds.push("ultrafast".into()); }
    if !speeds.is_empty() { speeds.insert(0, "standard".into()); }
    speeds
}

pub(super) fn efforts(home: &Path, model: &str) -> Vec<String> {
    let Some(cache) = codex_models(home) else {
        return vec![];
    };
    cache["models"]
        .as_array()
        .and_then(|models| {
            models
                .iter()
                .find(|entry| string(entry, "slug").eq_ignore_ascii_case(model))
        })
        .map(codex_levels)
        .unwrap_or_default()
}

pub(super) fn catalog(home: &Path) -> Snapshot {
    let mut result = Vec::new();
    let parsed = codex_models(home);
    if let Some(models) = parsed.as_ref().and_then(|v| v["models"].as_array()) {
        let mut entries: Vec<_> = models.iter().take(256).collect();
        // Codex's ModelsManager stably sorts by its signed i32 priority.
        // Incomplete legacy entries follow ranked models in source order.
        entries.sort_by_key(|entry| {
            let priority = entry["priority"]
                .as_i64()
                .and_then(|value| i32::try_from(value).ok());
            (priority.is_none(), priority)
        });
        for entry in entries {
            let id = string(entry, "slug");
            if !safe_model(id)
                || (!string(entry, "visibility").is_empty()
                    && string(entry, "visibility") != "list")
            {
                continue;
            }
            let label = if safe_model(string(entry, "display_name")) {
                string(entry, "display_name")
            } else {
                id
            };
            let mut efforts = codex_levels(entry);
            if id.starts_with("codex-auto-") {
                efforts.retain(|e| e != "ultra");
            }
            result.push(ModelOption {
                speeds: speed_options(entry),
                claude_alias: None,
                id: id.into(),
                label: label.into(),
                efforts,
                default_effort: string(entry, "default_reasoning_level").into(),
            });
        }
    }

    result.into()
}
