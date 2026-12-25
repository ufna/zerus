use super::defaults::{scalar, NativeDefaults, Reader};
use super::{Adapter, Provider};

pub(super) const ADAPTER: Adapter = Adapter {
    provider: Provider::KIMI,
    defaults: Some(Reader {
        file: "config.toml",
        decode,
    }),
    launch: None,
};

fn decode(text: &str) -> NativeDefaults {
    let Ok(data) = text.parse::<toml_edit::DocumentMut>() else {
        return NativeDefaults::default();
    };
    let get = |key: &str| scalar(data.get(key).and_then(|v| v.as_str()));
    NativeDefaults {
        model: get("default_model"),
        effort: get("default_reasoning_effort"),
    }
}
