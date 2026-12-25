//! Native scalar arguments. Each host chooses which settings take precedence
//! and which agents may use them. The codec has no account or process access.
use super::Provider;

enum Syntax {
    Config,
    Flag,
}

pub(crate) struct Options {
    provider: Provider,
    syntax: Syntax,
    account_efforts: &'static [&'static str],
}

const BUILTINS: &[Options] = &[
    Options {
        provider: Provider::CODEX,
        syntax: Syntax::Config,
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
    },
    Options {
        provider: Provider::CLAUDE,
        syntax: Syntax::Flag,
        account_efforts: &[
            "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
        ],
    },
    Options {
        provider: Provider::AGY,
        syntax: Syntax::Flag,
        account_efforts: &["low", "medium", "high", "xhigh", "max"],
    },
];

pub(crate) fn get(agent: &str) -> Option<&'static Options> {
    BUILTINS
        .iter()
        .find(|options| options.provider.matches(agent))
}

#[cfg(test)]
pub(crate) fn registered() -> impl Iterator<Item = Provider> {
    BUILTINS.iter().map(|options| options.provider)
}

pub(crate) fn model(value: &str) -> [String; 2] {
    ["--model".into(), value.into()]
}

impl Options {
    pub(crate) fn valid_account_effort(&self, value: &str) -> bool {
        self.account_efforts.contains(&value)
    }

    pub(crate) fn effort(&self, value: &str) -> [String; 2] {
        match self.syntax {
            Syntax::Config => [
                "-c".into(),
                format!("model_reasoning_effort={}", serde_json::json!(value)),
            ],
            Syntax::Flag => ["--effort".into(), value.into()],
        }
    }

    pub(crate) fn owns_override(&self, key: &str, value: Option<&str>) -> bool {
        match self.syntax {
            Syntax::Config => {
                matches!(key, "-c" | "--config")
                    && value.is_some_and(|v| {
                        v.starts_with("model=") || v.starts_with("model_reasoning_effort=")
                    })
            }
            Syntax::Flag => key == "--effort",
        }
    }
}
