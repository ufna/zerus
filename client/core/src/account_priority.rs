//! Shared launch order. Missing project rules inherit. An empty override
//! explicitly restores that provider's ordinary default on the project.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Priority {
    pub global: Rules,
    pub projects: BTreeMap<String, Rules>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub paused_projects: BTreeSet<String>,
}

pub type Rules = BTreeMap<String, Chain>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Custom,
    Inherit,
    Off,
}

fn custom(mode: &Mode) -> bool {
    *mode == Mode::Custom
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chain {
    pub order: Vec<String>,
    #[serde(default)]
    pub switch_on_limit: bool,
    #[serde(default, skip_serializing_if = "custom")]
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_agent_change: bool,
}

// Original slots are always local to the requested agent. A different
// provider has an explicit prefix, including for opaque account:... keys.
pub fn slot<'a>(agent: &'a str, value: &'a str) -> (&'a str, &'a str) {
    match value.split_once(':') {
        Some((provider @ ("codex" | "claude" | "kimi"), id)) => (provider, id),
        _ => (agent, value),
    }
}

impl Chain {
    pub fn automatic(&self) -> bool {
        self.mode == Mode::Custom && self.switch_on_limit && self.order.len() > 1
    }
}

impl Priority {
    pub fn is_empty(&self) -> bool {
        !self.paused
            && self.paused_projects.is_empty()
            && self.global.is_empty()
            && self.projects.is_empty()
    }

    pub fn chain(&self, project: &str, agent: &str) -> Option<&Chain> {
        if self.paused || self.paused_projects.contains(project) {
            return None;
        }
        self.projects
            .get(project)
            .and_then(|rules| rules.get(agent))
            .filter(|chain| chain.mode != Mode::Inherit)
            .or_else(|| self.global.get(agent))
            .filter(|chain| chain.mode == Mode::Custom && !chain.order.is_empty())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.projects.len() > 256
            || self.paused_projects.len() > 256
            || self.global.values().any(|rule| rule.mode != Mode::Custom)
            || self
                .projects
                .keys()
                .chain(self.paused_projects.iter())
                .any(|key| {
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
                || chain.order.iter().any(|id| {
                    let (provider, key) = slot(agent, id);
                    (provider == agent && key != id) || !valid_slot(provider, key)
                })
                || chain
                    .order
                    .first()
                    .is_some_and(|id| slot(agent, id).0 != agent)
                || (chain.allow_agent_change
                    && (!chain.switch_on_limit
                        || !chain.order.iter().any(|id| slot(agent, id).0 != agent)))
            {
                return Err(
                    "Use distinct accounts and start the order with the selected agent.".into(),
                );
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
    fn pausing_and_inheriting_keep_the_mixed_order_and_consent() {
        let mut p: Priority = serde_json::from_value(serde_json::json!({
            "global":{"codex":{"order":["default"]}},
            "projects":{"p":{"codex":{"order":["start","claude:next","kimi:last","finish"],
                "switch_on_limit":true,"allow_agent_change":true,"mode":"inherit"}}}
        }))
        .unwrap();
        p.validate().unwrap();
        assert_eq!(p.chain("p", "codex").unwrap().order, ["default"]);
        p.projects
            .get_mut("p")
            .unwrap()
            .get_mut("codex")
            .unwrap()
            .mode = Mode::Off;
        assert!(p.chain("p", "codex").is_none());
        p.paused_projects.insert("p".into());
        p.projects
            .get_mut("p")
            .unwrap()
            .get_mut("codex")
            .unwrap()
            .mode = Mode::Custom;
        assert!(p.chain("p", "codex").is_none());
        p.paused = true;
        p.paused_projects.clear();
        assert!(p.chain("p", "codex").is_none());
        p = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        p.paused = false;
        let rule = p.chain("p", "codex").unwrap();
        assert!(rule.automatic() && rule.allow_agent_change);
        assert_eq!(slot("codex", &rule.order[1]), ("claude", "next"));
        assert_eq!(slot("codex", &rule.order[3]), ("codex", "finish"));
    }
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
            vec!["claude:first", "x"],
            vec!["x", "codex:x"],
            vec!["x", "kimi:native-claude"],
            vec!["x", "native-kimi"],
            vec!["x", "account:bad"],
            vec!["x", "../a"],
        ] {
            p.global.get_mut("codex").unwrap().order = bad.into_iter().map(String::from).collect();
            assert!(p.validate().is_err());
        }
    }
}
