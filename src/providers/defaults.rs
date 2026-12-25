//! Decode only the native model and effort from an account settings snapshot.
//! The caller selects the account home and bounds the read.

#[derive(Default)]
pub(crate) struct NativeDefaults {
    pub(crate) model: String,
    pub(crate) effort: String,
}

pub(super) fn scalar(value: Option<&str>) -> String {
    value
        .filter(|v| super::safe_scalar(v))
        .unwrap_or_default()
        .into()
}

pub(crate) struct Reader {
    pub(crate) file: &'static str,
    pub(crate) decode: fn(&str) -> NativeDefaults,
}

pub(crate) fn get(agent: &str) -> Option<&'static Reader> {
    super::adapter(agent)?.defaults.as_ref()
}

pub(super) const SETTINGS_JSON: Reader = Reader {
    file: "settings.json",
    decode: settings,
};

fn settings(text: &str) -> NativeDefaults {
    let data: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    NativeDefaults {
        model: scalar(data["model"].as_str()),
        effort: scalar(data["effortLevel"].as_str()),
    }
}
