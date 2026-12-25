//! Stable identities shared by capability-specific built-in registries.
//! A provider has no implicit operations. Each host looks only in its own
//! registry, and session records keep their existing native identifiers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct Provider(&'static str);

impl Provider {
    pub(crate) const AGY: Self = Self("provider.agy");
    pub(crate) const CLAUDE: Self = Self("provider.claude");
    pub(crate) const CODEX: Self = Self("provider.codex");
    pub(crate) const CURSOR: Self = Self("provider.cursor");
    pub(crate) const GROK: Self = Self("provider.grok");
    pub(crate) const HERMES: Self = Self("provider.hermes");
    pub(crate) const KIMI: Self = Self("provider.kimi");
    pub(crate) const QWEN: Self = Self("provider.qwen");

    pub(crate) fn matches(self, name: &str) -> bool {
        self.0.strip_prefix("provider.") == Some(name)
    }

    #[cfg(test)]
    pub(crate) fn id(self) -> &'static str {
        self.0
    }
}
