//! Decode only the native model and effort from an account settings snapshot.
//! The caller selects the account home and bounds the read.
use super::Provider;

#[derive(Default)]
pub(crate) struct NativeDefaults {
    pub(crate) model: String,
    pub(crate) effort: String,
}

// Filter after profile precedence is settled. A selected unsafe string hides
// its root value, while a missing or non-string key inherits the root value.
fn scalar(value: Option<&str>) -> String {
    value
        .filter(|v| super::safe_scalar(v))
        .unwrap_or_default()
        .into()
}

pub(crate) struct Reader {
    provider: Provider,
    pub(crate) file: &'static str,
    pub(crate) decode: fn(&str) -> NativeDefaults,
}

const READERS: &[Reader] = &[
    Reader {
        provider: Provider::CLAUDE,
        file: "settings.json",
        decode: settings,
    },
    Reader {
        provider: Provider::AGY,
        file: "settings.json",
        decode: settings,
    },
    Reader {
        provider: Provider::CODEX,
        file: "config.toml",
        decode: codex,
    },
    Reader {
        provider: Provider::KIMI,
        file: "config.toml",
        decode: kimi,
    },
];

pub(crate) fn get(agent: &str) -> Option<&'static Reader> {
    READERS.iter().find(|reader| reader.provider.matches(agent))
}

#[cfg(test)]
pub(crate) fn registered() -> impl Iterator<Item = Provider> {
    READERS.iter().map(|reader| reader.provider)
}

fn settings(text: &str) -> NativeDefaults {
    let data: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    NativeDefaults {
        model: scalar(data["model"].as_str()),
        effort: scalar(data["effortLevel"].as_str()),
    }
}

fn codex(text: &str) -> NativeDefaults {
    let Ok(data) = text.parse::<toml_edit::DocumentMut>() else {
        return NativeDefaults::default();
    };
    let profile = data
        .get("profile")
        .and_then(|v| v.as_str())
        .and_then(|p| data.get("profiles")?.get(p));
    let get = |key: &str| {
        scalar(
            profile
                .and_then(|p| p.get(key)?.as_str())
                .or_else(|| data.get(key)?.as_str()),
        )
    };
    NativeDefaults {
        model: get("model"),
        effort: get("model_reasoning_effort"),
    }
}

fn kimi(text: &str) -> NativeDefaults {
    let Ok(data) = text.parse::<toml_edit::DocumentMut>() else {
        return NativeDefaults::default();
    };
    let get = |key: &str| scalar(data.get(key).and_then(|v| v.as_str()));
    NativeDefaults {
        model: get("default_model"),
        effort: get("default_reasoning_effort"),
    }
}
