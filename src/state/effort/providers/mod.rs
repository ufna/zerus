//! Built-in provider extensions for local, read-only model discovery.
//! The host supplies a profile directory or a machine cache projection.
//! A reader never receives a session, transport, or model change operation.
use super::{MachineCache, ModelOption};
#[cfg(test)]
use crate::providers::ApiVersion;
use crate::providers::Provider;
use serde_json::Value;
use std::path::Path;

mod agy;
mod claude;
mod codex;
mod kimi;

#[derive(Default)]
pub(super) struct Snapshot {
    pub models: Vec<ModelOption>,
    // Only providers that publish availability set this wire field.
    pub unavailable: Option<bool>,
}

impl From<Vec<ModelOption>> for Snapshot {
    fn from(models: Vec<ModelOption>) -> Self {
        Self {
            models,
            unavailable: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Source {
    Profile {
        native_directory: &'static str,
        read: fn(&Path) -> Snapshot,
        // The active model may be absent from the provider's picker list.
        efforts: fn(&Path, &str) -> Vec<String>,
    },
    Machine {
        cache: MachineCache,
        decode: fn(&Value) -> Snapshot,
        model_id: for<'a> fn(&'a [ModelOption], &str) -> Option<&'a str>,
    },
}

struct ModelCatalog {
    provider: Provider,
    #[cfg(test)]
    required: ApiVersion,
    source: Source,
}

const BUILTINS: &[ModelCatalog] = &[
    ModelCatalog {
        provider: Provider::AGY,
        // Catalog 1.2 accepts a machine cache and resolves native model aliases.
        #[cfg(test)]
        required: ApiVersion::V1_2,
        source: Source::Machine {
            cache: MachineCache::Antigravity,
            decode: agy::decode,
            model_id: agy::model_id,
        },
    },
    ModelCatalog {
        provider: Provider::CLAUDE,
        #[cfg(test)]
        required: ApiVersion::V1_1,
        source: Source::Profile {
            native_directory: ".claude",
            read: claude::catalog,
            efforts: claude::efforts,
        },
    },
    ModelCatalog {
        provider: Provider::CODEX,
        #[cfg(test)]
        required: ApiVersion::V1_0,
        source: Source::Profile {
            native_directory: ".codex",
            read: codex::catalog,
            efforts: codex::efforts,
        },
    },
    ModelCatalog {
        provider: Provider::KIMI,
        #[cfg(test)]
        required: ApiVersion::V1_0,
        source: Source::Profile {
            native_directory: ".kimi-code",
            read: kimi::catalog,
            efforts: kimi::efforts,
        },
    },
];

/// Resolve only exact native provider IDs. Session records keep their existing IDs.
fn get(agent: &str) -> Option<&'static ModelCatalog> {
    BUILTINS.iter().find(|entry| entry.provider.matches(agent))
}

pub(super) fn source(agent: &str) -> Option<Source> {
    get(agent).map(|entry| entry.source)
}

// Resolve only in the snapshot already selected for this account or session.
pub(super) fn model_id<'a>(agent: &str, models: &'a [ModelOption], raw: &str) -> Option<&'a str> {
    match source(agent)? {
        Source::Machine { model_id, .. } => model_id(models, raw),
        Source::Profile { .. } => None,
    }
}

#[cfg(test)]
pub(in crate::state) fn registered() -> impl Iterator<Item = (Provider, ApiVersion)> {
    BUILTINS
        .iter()
        .map(|entry| (entry.provider, entry.required))
}

#[cfg(test)]
mod tests {
    use super::super::{account_models, catalog, options, profile_directory};
    use super::{get, source, ApiVersion, Source, BUILTINS};
    use serde_json::json;
    use std::{collections::BTreeSet, fs};

    #[test]
    fn exact_provider_ids_select_unique_model_extensions() {
        let mut ids = BTreeSet::new();
        for entry in BUILTINS {
            assert!(ids.insert(entry.provider.id()));
            let agent = entry.provider.id().strip_prefix("provider.").unwrap();
            assert!(!agent.is_empty());
            assert_eq!(get(agent).unwrap().provider.id(), entry.provider.id());
        }
        for (agent, dir) in [
            ("claude", ".claude"),
            ("codex", ".codex"),
            ("kimi", ".kimi-code"),
        ] {
            let Some(Source::Profile {
                native_directory, ..
            }) = source(agent)
            else {
                panic!("expected profile catalog for {agent}");
            };
            assert!(profile_directory(&json!({"agent":agent}), native_directory).ends_with(dir));
        }
        for other in [
            "",
            "Claude",
            "claude-beta",
            "provider.claude",
            "provider.agy",
            "agy/native",
            "AGY",
            "opencode",
            "cursor",
            "grok",
            "qwen",
            "hermes",
        ] {
            assert!(source(other).is_none());
        }
    }

    #[test]
    fn account_and_session_share_exact_profile_catalogs_without_cross_provider_fallback() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        fs::create_dir(home.join("cache")).unwrap();
        fs::write(home.join("settings.json"), r#"{"env":{"ANTHROPIC_BASE_URL":"https://gateway.example.test","CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY":"true"}}"#).unwrap();
        fs::write(home.join("cache/gateway-models.json"), r#"{"baseUrl":"https://gateway.example.test","fetchedAt":1,"models":[{"id":"claude-opus-5-6"}]}"#).unwrap();
        fs::write(home.join("models_cache.json"), r#"{"models":[{"slug":"fixture-codex","supported_reasoning_levels":[{"effort":"high"}]}]}"#).unwrap();
        fs::write(
            home.join("config.toml"),
            r#"
[models.fixture-kimi]
support_efforts = ["high"]
[models.fixture-kimi.overrides]
support_efforts = ["medium"]
"#,
        )
        .unwrap();

        for (agent, id) in [
            ("claude", "claude-opus-5-6"),
            ("codex", "fixture-codex"),
            ("kimi", "fixture-kimi"),
        ] {
            let record = json!({"agent":agent,"agent_home":home});
            let account = account_models(agent, home);
            assert_eq!(
                account.get("catalog_unavailable").is_some(),
                agent == "claude"
            );
            assert_eq!(
                get(agent).unwrap().required,
                if account.get("catalog_unavailable").is_some() {
                    ApiVersion::V1_1
                } else {
                    ApiVersion::V1_0
                }
            );
            assert_eq!(account["models"].as_array().unwrap().len(), 1);
            assert_eq!(account["models"][0]["id"], id);
            let models = catalog(&record);
            assert_eq!(models.len(), 1);
            assert_eq!(models[0].id, id);
            assert!(!models[0].efforts.is_empty());
            assert_eq!(options(&record, id), models[0].efforts);
            assert_eq!(
                account["models"][0]["effort_options"],
                json!(models[0].efforts)
            );
            assert!(account_models(agent, &home.join("other"))["models"]
                .as_array()
                .unwrap()
                .is_empty());
        }
        assert_eq!(
            account_models("kimi", home)["models"][0]["effort_options"],
            json!(["off", "medium"])
        );
        assert_eq!(
            account_models("unknown", home),
            json!({"models":[],"truncated":false})
        );
        let mut pinned =
            json!({"agent":"claude","agent_home":home,"model_server":{"api_model":"local-only"}});
        assert_eq!(catalog(&pinned)[0].id, "local-only");
        pinned["model_server"] = json!({});
        assert!(catalog(&pinned).is_empty());
    }
}
