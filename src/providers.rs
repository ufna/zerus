//! Native account settings and argument adapters. Hosts access only their
//! own capability. Other domains share the identity, not the operations.
mod agy;
mod claude;
mod codex;
pub(crate) mod defaults;
mod kimi;
pub(crate) mod launch;
mod opencode;
pub(crate) mod service_catalog;

struct Adapter {
    provider: Provider,
    defaults: Option<defaults::Reader>,
    launch: Option<launch::Options>,
}

const BUILTINS: &[Adapter] = &[agy::ADAPTER, claude::ADAPTER, codex::ADAPTER, kimi::ADAPTER];

fn adapter(agent: &str) -> Option<&'static Adapter> {
    BUILTINS.iter().find(|entry| entry.provider.matches(agent))
}

// Only the checked-in inventory needs explicit version numbers. The local
// CLI still binds the actual Rust function types at compile time.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
pub(crate) struct ApiVersion {
    pub major: u16,
    pub minor: u16,
}

#[cfg(test)]
impl ApiVersion {
    pub(crate) const V1_0: Self = Self { major: 1, minor: 0 };
    pub(crate) const V1_1: Self = Self { major: 1, minor: 1 };
    pub(crate) const V1_2: Self = Self { major: 1, minor: 2 };
    pub(crate) const V1_3: Self = Self { major: 1, minor: 3 };
}

#[cfg(test)]
pub(crate) fn registered() -> impl Iterator<Item = (Provider, &'static str)> {
    BUILTINS.iter().flat_map(|entry| {
        [
            entry
                .defaults
                .as_ref()
                .map(|_| (entry.provider, "defaults")),
            entry.launch.as_ref().map(|_| (entry.provider, "launch")),
        ]
        .into_iter()
        .flatten()
    })
}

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
    fn native_adapters_are_unique_nonempty_and_reachable() {
        let mut ids = std::collections::BTreeSet::new();
        for entry in BUILTINS {
            assert!(ids.insert(entry.provider));
            let name = entry.provider.id().strip_prefix("provider.").unwrap();
            assert!(!name.is_empty());
            assert!(entry.defaults.is_some() || entry.launch.is_some());
            assert_eq!(adapter(name).unwrap().provider, entry.provider);
            assert_eq!(defaults::get(name).is_some(), entry.defaults.is_some());
            assert_eq!(launch::get(name).is_some(), entry.launch.is_some());
        }
    }

    #[test]
    fn native_settings_with_the_same_filename_keep_their_own_keys() {
        let text = r#"
            default_model = "kimi-choice"
            default_reasoning_effort = "high"
            model = "root"
            model_reasoning_effort = "medium"
            profile = "active"
            [profiles.active]
            model = "-unusable"
            model_reasoning_effort = true
        "#;
        let codex = (defaults::get("codex").unwrap().decode)(text);
        assert!(codex.model.is_empty());
        assert_eq!(codex.effort, "medium");
        let kimi = (defaults::get("kimi").unwrap().decode)(text);
        assert_eq!(kimi.model, "kimi-choice");
        assert_eq!(kimi.effort, "high");
        assert!(launch::get("kimi").is_none());
    }

    #[test]
    fn native_argv_dialects_and_account_efforts_remain_provider_local() {
        let codex = launch::get("codex").unwrap();
        assert!(codex.valid_account_effort("persistent"));
        assert_eq!(
            codex.effort("high"),
            ["-c", r#"model_reasoning_effort="high""#]
        );
        for key in ["-c", "--config"] {
            assert!(codex.owns_override(key, Some("model=alternate")));
            assert!(codex.owns_override(key, Some("model_reasoning_effort=high")));
            assert!(!codex.owns_override(key, Some("model_provider=alternate")));
            assert!(!codex.owns_override(key, None));
        }
        assert!(!codex.owns_override("--effort", Some("high")));
        for (name, extra) in [("claude", true), ("agy", false)] {
            let flags = launch::get(name).unwrap();
            assert!(flags.valid_account_effort("high"));
            assert_eq!(flags.valid_account_effort("ultra"), extra);
            assert!(!flags.valid_account_effort("persistent"));
            assert_eq!(flags.effort("high"), ["--effort", "high"]);
            assert!(flags.owns_override("--effort", None));
            assert!(!flags.owns_override("-c", Some("model=alternate")));
        }
    }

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
