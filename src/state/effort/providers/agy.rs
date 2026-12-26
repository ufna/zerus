//! Antigravity shares one catalog on the computer. Its projection receives
//! only the cached model list selected by the host, never an account path.
use super::super::{safe_model, string, valid, ModelOption};
use super::Snapshot;
use serde_json::Value;

pub(super) fn decode(data: &Value) -> Snapshot {
    let Some(models) = data["models"].as_array() else {
        return Snapshot::default();
    };
    models
        .iter()
        .take(64)
        .filter_map(|entry| {
            let id = string(entry, "id");
            if !safe_model(id) {
                return None;
            }
            let label = string(entry, "label");
            let efforts: Vec<String> = entry["effort_options"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .filter(|v| valid(v))
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let default_effort = string(entry, "default_effort").to_owned();
            Some(ModelOption {
                speeds: Vec::new(),
                claude_alias: None,
                id: id.to_owned(),
                label: if label.is_empty() {
                    id.to_owned()
                } else {
                    label.to_owned()
                },
                efforts,
                default_effort,
            })
        })
        .collect::<Vec<_>>()
        .into()
}

pub(super) fn model_id<'a>(models: &'a [ModelOption], raw: &str) -> Option<&'a str> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(found) = models.iter().find(|m| m.id == raw) {
        return Some(found.id.as_str());
    }
    for suffix in ["-low", "-medium", "-high", "-xhigh", "-max"] {
        if let Some(base) = raw.strip_suffix(suffix) {
            if let Some(found) = models.iter().find(|m| m.id == base) {
                return Some(found.id.as_str());
            }
        }
    }
    let stripped_label = raw.rsplit_once(" (").and_then(|(head, tail)| {
        let inside = tail.strip_suffix(')')?;
        ["low", "medium", "high", "xhigh", "max"]
            .iter()
            .any(|effort| inside.eq_ignore_ascii_case(effort))
            .then_some(head.trim())
    });
    models
        .iter()
        .find(|m| {
            m.label.eq_ignore_ascii_case(raw)
                || stripped_label.is_some_and(|head| m.label.eq_ignore_ascii_case(head))
        })
        .map(|m| m.id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn machine_cache_preserves_catalog_order_and_native_alias_precedence() {
        let mut models = vec![
            json!({"id":"-unsafe"}),
            json!({"id":"alpha","label":"Primary","effort_options":["low",null,"unsupported","high"],"default_effort":"high"}),
            json!({"id":"alpha-high"}),
            json!({"id":"two","label":"Beta (Pro)"}),
        ];
        models.resize(64, Value::Null);
        models.push(json!({"id":"past-limit"}));
        let snapshot = decode(&json!({"models":models}));
        let models = &snapshot.models;
        assert_eq!(snapshot.unavailable, None);
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].efforts, ["low", "high"]);
        assert_eq!(models[0].default_effort, "high");
        assert_eq!(models[1].label, "alpha-high");
        assert_eq!(model_id(models, "alpha-high"), Some("alpha-high"));
        assert_eq!(model_id(models, "alpha-low"), Some("alpha"));
        assert_eq!(model_id(models, " primary (HIGH) "), Some("alpha"));
        assert_eq!(model_id(models, "Beta (Pro)"), Some("two"));
        for raw in ["", "alpha-ultra", "Primary (Unknown)", "past-limit"] {
            assert_eq!(model_id(models, raw), None);
        }
        for agent in ["claude", "codex", "kimi", "agy/work", "unknown"] {
            assert_eq!(super::super::model_id(agent, models, "alpha-high"), None);
        }
        for invalid in [Value::Null, json!({"models":false}), json!({"models":[]})] {
            assert!(decode(&invalid).models.is_empty());
        }
    }
}
