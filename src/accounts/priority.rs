//! Explicit order uses the inspected account's authentication and quota evidence.
//! A launch never starts a provider or requests a fresh usage sample.
use super::*;
use zerus_client_core::account_priority::{slot, Chain};

/// Evidence for the exact identity supplied to `usage`. Selection policies
/// decide independently how to treat missing, full and expired windows.
pub(crate) struct Usage {
    pub signed_in: bool,
    pub windows: Vec<UsageWindow>,
}

pub(crate) struct UsageWindow {
    pub used_percent: f64,
    pub resets_at: Option<i64>,
}

pub(crate) fn usage(
    data: &Value,
    agent: &str,
    id: &str,
) -> std::result::Result<Usage, &'static str> {
    if data["id"] != id || data["provider"] != agent {
        return Err("Account inspection identity changed");
    }
    // The provider's authenticated account reply can confirm an API key
    // even when it exposes no quota windows. A missing usage sample alone
    // must not turn it into a signed-out account.
    let method = data["identity"]["auth_method"].as_str().unwrap_or("");
    let native_auth = match agent {
        "codex" => {
            matches!(method, "apiKey" | "apikey" | "chatgpt")
                || (data["status"] == "configured" && method == "api_key")
        }
        "kimi" => method == "Kimi Code",
        _ => false,
    };
    // A reply that carries a plan marker describes a coding plan: its `status`
    // is the plan's usage, so only the account's own `auth_status` signs it
    // in, as in Accounts. Every other reply keeps the rule below.
    let plan_bound = data["usage_binding"].is_object();
    let signed_in = data["auth_status"] != "signed_out"
        && data["status"] != "signed_out"
        && (data["auth_status"] == "signed_in"
            || (!plan_bound
                && (data["status"] == "ok"
                    || native_auth
                    || (matches!(agent, "dsh" | "opencode") && data["status"] == "configured"))));
    let windows = data["windows"]
        .as_array()
        .ok_or("Account usage windows unavailable")?;
    if windows.len() > 32 {
        return Err("Account windows exceed their bound");
    }
    let windows = windows
        .iter()
        .map(|w| {
            let used_percent = w["used_percent"]
                .as_f64()
                .filter(|n| n.is_finite())
                .ok_or("Invalid usage window")?;
            let resets_at = w["resets_at"].as_i64().or_else(|| {
                w["resets_at"]
                    .as_str()
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map(|t| t.timestamp())
            });
            Ok::<_, &'static str>(UsageWindow {
                used_percent,
                resets_at,
            })
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(Usage { signed_in, windows })
}

// Account IDs can identify the same subscription or API key on several
// computers. Never put an email, provider account ID or secret in policy.
// A slot explicitly naming a profile instead follows that local profile.
pub(super) fn key(agent: &str, id: &str, status: &Value) -> String {
    let identity = &status["identity"];
    let account = identity["account_id"].as_str().unwrap_or("").trim();
    let email = identity["email"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let org = identity["organization"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let who = if !account.is_empty() {
        ("id", account)
    } else if !email.is_empty() {
        ("email", email.as_str())
    } else {
        return id.into();
    };
    format!(
        "account:{}",
        revision(json!([agent, who, org]).to_string().as_bytes())
    )
}

#[derive(Debug)]
struct Candidate {
    agent: String,
    id: String,
    key: String,
    available: bool,
    readiness: &'static str,
}

impl Candidate {
    fn from_row(row: &Value, now: i64) -> Option<Self> {
        let agent = row["provider"].as_str()?;
        let id = row["id"].as_str()?;
        let key = row["priority_key"].as_str().unwrap_or(id);
        let mut status = row["account_status"].clone();
        status["id"] = json!(id);
        status["provider"] = json!(agent);
        let readiness = if row["installed"] != true {
            "not-installed"
        } else if row["native"] != true
            && !row["home"]
                .as_str()
                .is_some_and(|home| Path::new(home).is_dir())
        {
            "missing"
        } else if crate::state::account_reset(key) > now as f64 {
            "limited"
        } else {
            match usage(&status, agent, id) {
                Err(_) => "unknown",
                Ok(account) if !account.signed_in => "signed-out",
                Ok(account)
                    if account.windows.iter().any(|w| {
                        w.used_percent >= 100.0 && w.resets_at.is_none_or(|reset| reset > now)
                    }) =>
                {
                    "limited"
                }
                Ok(_) => "available",
            }
        };
        Some(Self {
            agent: agent.into(),
            id: id.into(),
            key: key.into(),
            available: readiness == "available",
            readiness,
        })
    }

    fn matches(&self, slot: &str) -> bool {
        self.id == slot || self.key == slot
    }
}

fn candidates(rows: &Value, agent: &str) -> Vec<Candidate> {
    let now = inspection::now() as i64;
    rows.as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["provider"] == agent)
        .filter_map(|row| Candidate::from_row(row, now))
        .collect()
}

// Never wrap on failover. Starting outside the list is not permission to
// move a conversation. A second local alias of the same identity is no hop.
fn select<'a>(
    anchor: &str,
    chain: &Chain,
    profiles: &'a [Candidate],
    source: &str,
    cursor: Option<usize>,
) -> Option<(usize, &'a Candidate)> {
    let source = profiles.iter().find(|row| row.id == source)?;
    let mut seen = BTreeSet::new();
    let mut passed = false;
    for (index, value) in chain.order.iter().enumerate() {
        let (agent, key) = slot(anchor, value);
        for candidate in profiles
            .iter()
            .filter(|c| c.agent == agent && c.matches(key))
        {
            if !passed {
                seen.insert((&candidate.agent, &candidate.key));
                if candidate.agent == source.agent && candidate.key == source.key {
                    if cursor.is_some_and(|at| at != index) {
                        return None;
                    }
                    passed = true;
                }
            } else if candidate.available
                && (agent == source.agent || chain.allow_agent_change)
                && !seen.contains(&(&candidate.agent, &candidate.key))
            {
                return Some((index, candidate));
            }
        }
    }
    None
}

// Both the dialog and an unqualified manual Switch can skip the current
// identity. A deliberate manual switch can return to an earlier account.
fn available<'a>(chain: &Chain, profiles: &'a [Candidate]) -> Vec<&'a Candidate> {
    let mut seen = BTreeSet::new();
    chain
        .order
        .iter()
        .filter_map(|slot| {
            let candidate = profiles.iter().find(|p| p.available && p.matches(slot))?;
            seen.insert(&candidate.key).then_some(candidate)
        })
        .collect()
}

pub(super) fn describe(listing: &mut Value, include_choices: bool) {
    // An unsaved order can include profiles outside all active chains. Give
    // the editor exactly the host-side launch verdict for each profile.
    let now = inspection::now() as i64;
    let mut by_agent = std::collections::BTreeMap::<String, Vec<Candidate>>::new();
    for row in listing["profiles"].as_array_mut().into_iter().flatten() {
        if matches!(row["provider"].as_str(), Some("codex" | "claude" | "kimi")) {
            if let Some(candidate) = Candidate::from_row(row, now) {
                row["priority_state"] = json!(candidate.readiness);
                if include_choices {
                    by_agent
                        .entry(candidate.agent.clone())
                        .or_default()
                        .push(candidate);
                }
            }
        }
    }
    // A provider listing has the same row verdicts but cannot describe
    // choices across providers. Leave unrelated account policy unread.
    if !include_choices {
        return;
    }
    let Ok((priority, automatic)) = crate::state::account_priority() else {
        listing["account_choices"] =
            json!({"global":{"codex":[],"claude":[],"kimi":[]},"projects":{}});
        return;
    };
    if priority.is_empty() || priority.paused {
        return;
    }
    let mut choices = json!({"global":{},"projects":{}});
    for agent in ["codex", "claude", "kimi"] {
        let profiles = by_agent.remove(agent).unwrap_or_default();
        let mut describe_order = |project: &str, chain: Option<&Chain>| {
            let at = |data: &mut Value, value: Value| {
                if project.is_empty() {
                    data["global"][agent] = value;
                } else {
                    data["projects"][project][agent] = value;
                }
            };
            at(
                &mut choices,
                chain.map_or(Value::Null, |rule| {
                    json!(available(rule, &profiles)
                        .into_iter()
                        .map(|p| &p.id)
                        .collect::<Vec<_>>())
                }),
            );
            // Keep the rank of the first viable slot even when all preceding
            // profiles were skipped by the host. Never expose the opaque keys.
            if let Some(position) = chain
                .and_then(|rule| {
                    rule.order
                        .iter()
                        .position(|slot| profiles.iter().any(|p| p.available && p.matches(slot)))
                })
                .filter(|position| *position > 0)
            {
                at(&mut choices["first_rank"], json!(position + 1));
            }
            // The picker can also select a profile manually. Expose which
            // agents may follow each local identity, without exposing keys.
            if let Some(rule) = chain.filter(|c| automatic && c.automatic() && c.allow_agent_change)
            {
                let mut later = Vec::new();
                let mut warnings = json!({});
                for value in rule.order.iter().rev() {
                    let (provider, key) = slot(agent, value);
                    if agent != provider {
                        later.retain(|p| *p != provider);
                        later.insert(0, provider);
                    } else if !later.is_empty() {
                        for profile in profiles.iter().filter(|p| p.matches(key)) {
                            warnings[&profile.id] = json!(later);
                        }
                    }
                }
                at(&mut choices["agent_changes"], warnings);
            }
        };
        if let Some(chain) = priority.chain("", agent) {
            describe_order("", Some(chain));
        }
        for (project, rules) in &priority.projects {
            if rules
                .get(agent)
                .is_some_and(|rule| rule.mode != zerus_client_core::account_priority::Mode::Inherit)
                && !priority.paused_projects.contains(project)
            {
                describe_order(project, priority.chain(project, agent));
            }
        }
    }
    for project in &priority.paused_projects {
        choices["projects"][project] = json!({"codex":null,"claude":null,"kimi":null});
    }
    listing["account_choices"] = choices;
}

pub(crate) fn launch(
    config: &Config,
    agent: &str,
    dir: &Path,
    source: Option<&Value>,
) -> Result<Option<String>> {
    if matches!(agent, "codex" | "claude" | "kimi") {
        let (priority, _) = crate::state::account_priority().map_err(|why| Error::new(1, why))?;
        let project = if priority.paused_projects.is_empty()
            && !priority
                .projects
                .values()
                .any(|rules| rules.contains_key(agent))
        {
            String::new()
        } else if let Some(record) = source {
            crate::swarm::account_project(config, record).map_err(|why| Error::new(1, why))?
        } else {
            crate::swarm::directory_project(config, dir)
                .and_then(|v| v["project_id"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "ungrouped".into())
        };
        if let Some(chain) = priority.chain(&project, agent) {
            let listing = listing(config, Some(agent))?;
            let profiles = candidates(&listing["profiles"], agent);
            let current = source.filter(|s| s["agent"] == agent).and_then(|s| {
                let id = s["account_id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("native-{agent}"));
                profiles.iter().find(|p| p.id == id)
            });
            let selected = available(chain,&profiles).into_iter()
                .find(|p|current.is_none_or(|old|old.key != p.key))
                .ok_or_else(|| Error::new(1,format!("No available {agent} account in the configured order. Check Agent accounts or choose --account explicitly.")))?;
            return Ok(Some(selected.id.clone()));
        }
    }
    default_account(config, agent)
}

pub(crate) fn current_key(config: &Config, agent: &str, id: &str) -> Option<String> {
    let (profile, home, _) = lookup(config, id).ok()?;
    if profile.provider != agent {
        return None;
    }
    let status = inspection::catalog_snapshot(config, id, agent, &home).0;
    Some(key(agent, id, &status))
}

pub(crate) fn next(
    config: &Config,
    anchor: &str,
    chain: &Chain,
    source: &str,
    cursor: Option<usize>,
) -> Result<Option<Value>> {
    let mut profiles = Vec::new();
    for agent in chain
        .order
        .iter()
        .map(|value| slot(anchor, value).0)
        .collect::<BTreeSet<_>>()
    {
        let listing = listing(config, Some(agent))?;
        profiles.extend(candidates(&listing["profiles"], agent));
    }
    for candidate in profiles
        .iter_mut()
        .filter(|p| p.available && p.id != source)
    {
        let agent = &candidate.agent;
        let Ok((home, _)) = launch_home(config, &candidate.id, agent) else {
            candidate.available = false;
            continue;
        };
        candidate.available = budget::hold(
            &json!({"agent":agent,"account_id":candidate.id,"agent_home":home}),
            inspection::now() as f64,
        )
        .is_none();
    }
    Ok(
        select(anchor, chain, &profiles, source, cursor).map(|(index, p)| {
            json!({
                "agent":p.agent,"account":p.id,"key":p.key,"index":index,"anchor":anchor
            })
        }),
    )
}

pub(crate) fn verify(
    config: &Config,
    agent: &str,
    id: &str,
    expected: &str,
) -> std::result::Result<(), String> {
    let raw = read(config).map_err(|e| e.message)?;
    if decode(&raw)
        .map_err(|e| e.message)?
        .hidden_profiles
        .contains(id)
    {
        return Err("Destination account was hidden".into());
    }
    let (profile, home, native) = lookup(config, id).map_err(|e| e.message)?;
    let status = inspection::catalog_snapshot(config, id, agent, &home).0;
    let key = key(agent, id, &status);
    let row = json!({"id":id,"provider":agent,"native":native,"installed":true,"home":home,"account_status":status,"priority_key":key});
    if profile.provider != agent
        || key != expected
        || Candidate::from_row(&row, inspection::now() as i64).is_none_or(|p| !p.available)
    {
        return Err("Destination account changed or became unavailable".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_chain_keeps_its_anchor_and_requires_opt_in() {
        let profiles = [
            ("codex", "a"),
            ("claude", "b"),
            ("kimi", "c"),
            ("codex", "d"),
        ]
        .map(|(agent, id)| Candidate {
            agent: agent.into(),
            key: id.into(),
            id: id.into(),
            available: true,
            readiness: "available",
        });
        let mut chain = Chain {
            order: ["a", "claude:b", "kimi:c", "d"].map(String::from).into(),
            switch_on_limit: true,
            ..Default::default()
        };
        let pick = |chain: &Chain, source, cursor| {
            select("codex", chain, &profiles, source, cursor).map(|(i, p)| (i, p.id.clone()))
        };
        assert_eq!(pick(&chain, "a", None), Some((3, "d".into())));
        chain.allow_agent_change = true;
        assert_eq!(pick(&chain, "a", None), Some((1, "b".into())));
        assert_eq!(pick(&chain, "b", Some(1)), Some((2, "c".into())));
        assert_eq!(pick(&chain, "c", Some(2)), Some((3, "d".into())));
        assert!(pick(&chain, "d", Some(3)).is_none());
        assert!(pick(&chain, "b", Some(2)).is_none());
    }
    #[test]
    fn exact_order_skips_signed_out_and_full_and_never_cycles_or_uses_an_alias() {
        let rows = json!([
            {"provider":"codex","id":"full","installed":true,"native":true,"account_status":{"status":"ok","windows":[{"used_percent":100,"resets_at":15}]}},
            {"provider":"codex","id":"out","installed":true,"native":true,"account_status":{"status":"signed_out","windows":[]}},
            {"provider":"codex","id":"key","priority_key":"same","installed":true,"native":true,"account_status":{"status":"configured","identity":{"auth_method":"api_key"},"windows":[]}},
            {"provider":"codex","id":"copy","priority_key":"same","installed":true,"native":true,"account_status":{"status":"ok","windows":[]}},
            {"provider":"codex","id":"paid","installed":true,"native":true,"account_status":{"status":"ok","windows":[{"used_percent":2}]}}
        ]);
        let chain = Chain {
            order: ["missing", "out", "full", "same", "copy", "paid"]
                .map(String::from)
                .into(),
            switch_on_limit: true,
            ..Default::default()
        };
        let at = |time| {
            rows.as_array()
                .unwrap()
                .iter()
                .filter_map(|row| Candidate::from_row(row, time))
                .collect::<Vec<_>>()
        };
        let profiles = at(10);
        assert_eq!(profiles[0].readiness, "limited");
        assert_eq!(profiles[1].readiness, "signed-out");
        assert_eq!(profiles[2].readiness, "available");
        assert_eq!(at(16)[0].readiness, "available");
        assert_eq!(available(&chain, &profiles)[0].id, "key");
        assert_eq!(
            select("codex", &chain, &profiles, "key", None)
                .map(|(_, p)| p)
                .unwrap()
                .id,
            "paid"
        );
        assert!(select("codex", &chain, &profiles, "paid", None)
            .map(|(_, p)| p)
            .is_none());
        assert!(select("codex", &chain, &profiles, "missing", None)
            .map(|(_, p)| p)
            .is_none());
        assert_eq!(available(&chain, &at(16))[0].id, "full");
        let s = json!({"identity":{"account_id":"user"}});
        assert_eq!(key("codex", "local", &s), key("codex", "peer", &s));
        assert_ne!(key("claude", "local", &s), key("codex", "peer", &s));
    }
}
