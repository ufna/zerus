use super::{defaults, launch::Options, Adapter, Provider};

pub(super) const ADAPTER: Adapter = Adapter {
    provider: Provider::CLAUDE,
    defaults: Some(defaults::SETTINGS_JSON),
    launch: Some(Options::flag(&[
        "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
    ])),
};
