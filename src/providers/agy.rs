use super::{defaults, launch::Options, Adapter, Provider};

pub(super) const ADAPTER: Adapter = Adapter {
    provider: Provider::AGY,
    defaults: Some(defaults::SETTINGS_JSON),
    launch: Some(Options::flag(&["low", "medium", "high", "xhigh", "max"])),
};
