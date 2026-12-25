use super::defaults::{scalar, NativeDefaults, Reader};
use super::{launch::Options, Adapter, Provider};

pub(super) const ADAPTER: Adapter = Adapter {
    provider: Provider::CODEX,
    defaults: Some(Reader {
        file: "config.toml",
        decode,
    }),
    launch: Some(Options {
        account_efforts: &[
            "none",
            "minimal",
            "low",
            "medium",
            "high",
            "xhigh",
            "max",
            "ultra",
            "persistent",
        ],
        encode: effort,
        claims: owns_override,
    }),
};

fn decode(text: &str) -> NativeDefaults {
    let Ok(data) = text.parse::<toml_edit::DocumentMut>() else {
        return NativeDefaults::default();
    };
    let profile = data
        .get("profile")
        .and_then(|v| v.as_str())
        .and_then(|p| data.get("profiles")?.get(p));
    // A selected unsafe string hides its root value. Missing and non-string
    // keys inherit the root value before scalar validation.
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

fn effort(value: &str) -> [String; 2] {
    [
        "-c".into(),
        format!("model_reasoning_effort={}", serde_json::json!(value)),
    ]
}

fn owns_override(key: &str, value: Option<&str>) -> bool {
    matches!(key, "-c" | "--config")
        && value
            .is_some_and(|v| v.starts_with("model=") || v.starts_with("model_reasoning_effort="))
}
