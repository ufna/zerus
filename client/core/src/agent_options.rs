//! Native switches that can be stored in a creation journal or an account.
//! Never accept free-form command text, prompts, credentials or safety overrides.
use serde::{Deserialize, Serialize};

pub fn switches(agent: &str) -> &'static [&'static str] {
    match agent {
        "codex" => &[
            "--search",
            "--no-alt-screen",
            "--no-daemon",
            "--strict-config",
        ],
        "claude" => &["--verbose", "--no-chrome"],
        "kimi" => &["--plan"],
        _ => &[],
    }
}

pub fn valid_switches(agent: &str, values: &[String]) -> bool {
    let allowed = switches(agent);
    values.len() <= allowed.len()
        && values
            .iter()
            .enumerate()
            .all(|(i, v)| allowed.contains(&v.as_str()) && !values[..i].contains(v))
}

pub fn speed(value: &str) -> bool {
    matches!(value, "standard" | "fast" | "ultrafast")
}

/// The model is explicit for any speed or reasoning override. Empty switches
/// disable inherited switches, while omission keeps the account's selection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentOptions {
    pub model: String,
    pub effort: String,
    pub speed: String,
    pub native_arguments: Option<Vec<String>>,
}

impl AgentOptions {
    pub fn empty(&self) -> bool {
        self == &Self::default()
    }
    pub fn valid(&self, agent: &str) -> bool {
        let model = if self.model.is_empty() {
            self.effort.is_empty() && self.speed.is_empty()
        } else {
            agent == "codex"
                && self.model.len() <= 120
                && !self.model.starts_with('-')
                && !self.model.chars().any(char::is_control)
                && self.effort.len() <= 40
                && self.effort.bytes().all(|c| c.is_ascii_lowercase())
                && (self.speed.is_empty() || speed(&self.speed))
        };
        model
            && self
                .native_arguments
                .as_ref()
                .is_none_or(|args| !switches(agent).is_empty() && valid_switches(agent, args))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switches_are_agent_specific_and_never_prompts_or_permission_changes() {
        for invalid in [
            "--",
            "--model",
            "--plan",
            "prompt",
            "--search --no-daemon",
            "--dangerously-bypass-approvals-and-sandbox",
            "--config",
        ] {
            assert!(!valid_switches("codex", &[invalid.into()]));
        }
        assert!(!valid_switches(
            "codex",
            &["--search".into(), "--search".into()]
        ));
        assert!(valid_switches("kimi", &["--plan".into()]));
        let mut options = AgentOptions {
            speed: "fast".into(),
            ..Default::default()
        };
        assert!(!options.valid("codex"));
        options.model = "model".into();
        assert!(options.valid("codex"));
        assert!(!options.valid("claude"));
    }
}
