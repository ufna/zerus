//! Shared launch order. Missing project rules inherit. An empty override
//! explicitly restores that provider's ordinary default on the project.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Priority {
    pub global: Rules,
    pub projects: BTreeMap<String, Rules>,
}

pub type Rules = BTreeMap<String, Chain>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chain {
    pub order: Vec<String>,
    #[serde(default)]
    pub switch_on_limit: bool,
}

impl Priority {
    pub fn is_empty(&self) -> bool {
        self.global.is_empty() && self.projects.is_empty()
    }

    pub fn chain(&self, project: &str, agent: &str) -> Option<&Chain> {
        self.projects
            .get(project)
            .and_then(|rules| rules.get(agent))
            .or_else(|| self.global.get(agent))
            .filter(|chain| !chain.order.is_empty())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.projects.len() > 256
            || self.projects.keys().any(|key| {
                key.is_empty()
                    || key.len() > 128
                    || key.trim() != key
                    || key.chars().any(char::is_control)
            })
            || serde_json::to_vec(self).map_or(true, |v| v.len() > 24576)
        {
            return Err("Invalid project or account priority settings too large".into());
        }
        for (agent, chain) in self.global.iter().chain(self.projects.values().flatten()) {
            if !matches!(agent.as_str(), "codex" | "claude" | "kimi")
                || chain.order.len() > 64
                || chain.order.iter().collect::<BTreeSet<_>>().len() != chain.order.len()
                || chain.order.iter().any(|id| !valid_slot(agent, id))
                || (chain.switch_on_limit && (agent != "codex" || chain.order.len() < 2))
            {
                return Err("Use distinct accounts of one agent. Automatic switching needs at least two Codex accounts.".into());
            }
        }
        Ok(())
    }
}

fn valid_slot(agent: &str, id: &str) -> bool {
    if let Some(key) = id.strip_prefix("account:") {
        return key.len() == 64
            && key
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
    }
    !id.is_empty()
        && id.len() <= 80
        && !id.starts_with('-')
        && (!id.starts_with("native-") || id == format!("native-{agent}"))
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overrides_are_per_agent_and_empty_means_ordinary_defaults() {
        let mut p: Priority = serde_json::from_value(serde_json::json!({
            "global":{"codex":{"order":["primary","backup"],"switch_on_limit":true},"kimi":{"order":["other"]}},
            "projects":{"p":{"codex":{"order":[]}}}
        })).unwrap();
        p.validate().unwrap();
        assert!(p.chain("q", "codex").unwrap().switch_on_limit);
        assert!(p.chain("p", "codex").is_none());
        assert_eq!(p.chain("p", "kimi").unwrap().order, ["other"]);
        for bad in [
            vec!["x", "x"],
            vec!["x"],
            vec!["x", "native-kimi"],
            vec!["x", "account:bad"],
            vec!["x", "../a"],
        ] {
            p.global.get_mut("codex").unwrap().order = bad.into_iter().map(String::from).collect();
            assert!(p.validate().is_err());
        }
    }
}
