use super::super::{safe_model, valid, ModelOption};
use super::Snapshot;
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// A Kimi model entry's value, as overridden by its `overrides` table.
fn kimi_value<'a>(entry: &'a toml_edit::Item, key: &str) -> Option<&'a toml_edit::Item> {
    entry
        .get("overrides")
        .and_then(|overrides| overrides.get(key))
        .or_else(|| entry.get(key))
}

fn config(home: &Path) -> Option<toml_edit::DocumentMut> {
    let mut text = String::new();
    File::open(home.join("config.toml"))
        .ok()?
        .take(1024 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    text.parse().ok()
}

fn levels(entry: &toml_edit::Item) -> Vec<String> {
    let mut levels: Vec<String> = kimi_value(entry, "support_efforts")
        .and_then(|value| value.as_array())
        .map(|values| {
            values
                .iter()
                .filter_map(|v| v.as_str())
                .filter(|v| valid(v))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let always = kimi_value(entry, "capabilities")
        .and_then(|v| v.as_array())
        .is_some_and(|v| v.iter().any(|v| v.as_str() == Some("always_thinking")));
    if levels.is_empty() {
        let thinking = always
            || kimi_value(entry, "capabilities")
                .and_then(|v| v.as_array())
                .is_some_and(|v| v.iter().any(|v| v.as_str() == Some("thinking")))
            || kimi_value(entry, "adaptive_thinking").and_then(|v| v.as_bool()) == Some(true);
        if thinking {
            levels.push("on".into());
        }
        if !always {
            levels.push("off".into());
        }
    } else if !always {
        levels.insert(0, "off".into());
    }
    levels
}

pub(super) fn efforts(home: &Path, model: &str) -> Vec<String> {
    config(home)
        .as_ref()
        .and_then(|cfg| cfg.get("models")?.get(model))
        .map(levels)
        .unwrap_or_default()
}

pub(super) fn catalog(home: &Path) -> Snapshot {
    let mut result = Vec::new();
    let config = config(home);
    let Some(models) = config
        .as_ref()
        .and_then(|cfg| cfg.get("models")?.as_table_like())
    else {
        return Snapshot::default();
    };
    for (id, entry) in models.iter().take(256) {
        if !safe_model(id) {
            continue;
        }
        // Kimi shows the overridden alias on its status line.
        let label = kimi_value(entry, "display_name")
            .or_else(|| kimi_value(entry, "model"))
            .and_then(|v| v.as_str())
            .filter(|v| safe_model(v))
            .unwrap_or(id);
        let efforts = levels(entry);
        let default_effort = kimi_value(entry, "default_effort")
            .and_then(|v| v.as_str())
            .filter(|v| efforts.iter().any(|e| e == v))
            .map(str::to_owned)
            .unwrap_or_else(|| efforts.get(efforts.len() / 2).cloned().unwrap_or_default());
        result.push(ModelOption {
            speeds: Vec::new(),
            claude_alias: None,
            id: id.into(),
            label: label.into(),
            efforts,
            default_effort,
        });
    }
    result.into()
}
