//! Stable identities shared by capability-specific built-in registries.
//! A provider has no implicit operations. Each host looks only in its own
//! registry, and session records keep their existing native identifiers.
pub(crate) mod defaults;
pub(crate) mod launch;

/// Shared model and effort field limits for account and session settings.
pub(crate) fn safe_scalar(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 120
        && !value.starts_with('-')
        && !value.chars().any(char::is_control)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct Provider(&'static str);

impl Provider {
    pub(crate) const AGY: Self = Self("provider.agy");
    pub(crate) const CLAUDE: Self = Self("provider.claude");
    pub(crate) const CODEX: Self = Self("provider.codex");
    pub(crate) const CURSOR: Self = Self("provider.cursor");
    pub(crate) const DSH: Self = Self("provider.dsh");
    pub(crate) const GROK: Self = Self("provider.grok");
    pub(crate) const HERMES: Self = Self("provider.hermes");
    pub(crate) const KIMI: Self = Self("provider.kimi");
    pub(crate) const OPENCODE: Self = Self("provider.opencode");
    pub(crate) const QWEN: Self = Self("provider.qwen");

    pub(crate) fn matches(self, name: &str) -> bool {
        self.0.strip_prefix("provider.") == Some(name)
    }

    #[cfg(test)]
    pub(crate) fn id(self) -> &'static str {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_defaults_and_effort_options_resolve_independently() {
        for agent in ["codex", "claude", "agy"] {
            assert!(defaults::get(agent).is_some());
            assert!(launch::get(agent).is_some());
        }
        assert!(defaults::get("kimi").is_some());
        assert!(launch::get("kimi").is_none());
        for agent in [
            "Codex",
            "claude ",
            "provider.codex",
            "native-claude",
            "dsh",
            "cursor",
            "unknown",
            "",
        ] {
            assert!(defaults::get(agent).is_none());
            assert!(launch::get(agent).is_none());
        }
    }
}
