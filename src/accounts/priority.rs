//! Explicit order uses the same authentication and quota evidence as Teams.
//! A launch never starts a provider or requests a fresh usage sample.
use super::*;
use zerus_client_core::account_priority::Chain;
use zerus_team_plan::accounts::{AccountUsage, UsageWindow};

pub(crate) fn usage(
    data: &Value,
    agent: &str,
    id: &str,
) -> std::result::Result<AccountUsage, &'static str> {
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
    Ok(AccountUsage {
        id: id.into(),
        agent: agent.into(),
        signed_in,
        windows,
    })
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
    id: String,
    key: String,
    available: bool,
}

impl Candidate {
    fn from_row(row: &Value, now: i64) -> Option<Self> {
        let agent = row["provider"].as_str()?;
        let id = row["id"].as_str()?;
        let key = row["priority_key"].as_str().unwrap_or(id);
        let mut status = row["account_status"].clone();
        status["id"] = json!(id);
        status["provider"] = json!(agent);
        let available = row["installed"] == true
            && (agent != "codex" || crate::state::account_reset(key) <= now as f64)
            && (row["native"] == true
                || row["home"]
                    .as_str()
                    .is_some_and(|home| Path::new(home).is_dir()))
            && usage(&status, agent, id).is_ok_and(|account| {
                account.signed_in
                    && account.windows.iter().all(|w| {
                        w.used_percent < 100.0 || w.resets_at.is_some_and(|reset| reset <= now)
                    })
            });
        Some(Self {
            id: id.into(),
            key: key.into(),
            available,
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
    chain: &Chain,
    profiles: &'a [Candidate],
    after: Option<&str>,
) -> Option<&'a Candidate> {
    // Resolve each identity only once, including aliases separated by
    // other slots. Otherwise A, B, alias-of-A would loop forever.
    let mut seen = BTreeSet::new();
    let mut waiting = match after {
        Some(id) => Some(profiles.iter().find(|row| row.id == id)?.key.as_str()),
        None => None,
    };
    for slot in &chain.order {
        for candidate in profiles.iter().filter(|c| c.matches(slot)) {
            if let Some(source) = waiting {
                seen.insert(&candidate.key);
                if source == candidate.key {
                    waiting = None;
                }
            } else if candidate.available && !seen.contains(&candidate.key) {
                return Some(candidate);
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

pub(super) fn describe(listing: &mut Value) {
    let Ok(priority) = crate::state::account_priority() else {
        listing["account_choices"] =
            json!({"global":{"codex":[],"claude":[],"kimi":[]},"projects":{}});
        return;
    };
    if priority.is_empty() {
        return;
    }
    let mut choices = json!({"global":{},"projects":{}});
    for agent in ["codex", "claude", "kimi"] {
        let profiles = candidates(&listing["profiles"], agent);
        let choice = |chain: &Chain| {
            if chain.order.is_empty() {
                Value::Null
            } else {
                json!(available(chain, &profiles)
                    .into_iter()
                    .map(|p| &p.id)
                    .collect::<Vec<_>>())
            }
        };
        if let Some(chain) = priority.global.get(agent) {
            choices["global"][agent] = choice(chain);
        }
        for (project, rules) in &priority.projects {
            if let Some(chain) = rules.get(agent) {
                choices["projects"][project][agent] = choice(chain);
            }
        }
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
        let priority = crate::state::account_priority().map_err(|why| Error::new(1, why))?;
        let project = if !priority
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

pub(crate) fn current_key(config: &Config, id: &str) -> Option<String> {
    let (profile, home, _) = lookup(config, id).ok()?;
    if profile.provider != "codex" {
        return None;
    }
    let status = inspection::catalog_snapshot(config, id, "codex", &home).0;
    Some(key("codex", id, &status))
}

pub(crate) fn next(
    config: &Config,
    agent: &str,
    chain: &Chain,
    source: &str,
) -> Result<Option<(String, String)>> {
    let listing = listing(config, Some(agent))?;
    let mut profiles = candidates(&listing["profiles"], agent);
    for candidate in profiles
        .iter_mut()
        .filter(|p| p.available && p.id != source)
    {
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
    Ok(select(chain, &profiles, Some(source)).map(|p| (p.id.clone(), p.key.clone())))
}

pub(crate) fn verify(config: &Config, id: &str, expected: &str) -> std::result::Result<(), String> {
    let raw = read(config).map_err(|e| e.message)?;
    if decode(&raw)
        .map_err(|e| e.message)?
        .hidden_profiles
        .contains(id)
    {
        return Err("Destination account was hidden".into());
    }
    let (profile, home, native) = lookup(config, id).map_err(|e| e.message)?;
    let status = inspection::catalog_snapshot(config, id, "codex", &home).0;
    let key = key("codex", id, &status);
    let row = json!({"id":id,"provider":"codex","native":native,"installed":true,"home":home,"account_status":status,"priority_key":key});
    if profile.provider != "codex"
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
        };
        let at = |time| {
            rows.as_array()
                .unwrap()
                .iter()
                .filter_map(|row| Candidate::from_row(row, time))
                .collect::<Vec<_>>()
        };
        let profiles = at(10);
        assert_eq!(select(&chain, &profiles, None).unwrap().id, "key");
        assert_eq!(select(&chain, &profiles, Some("key")).unwrap().id, "paid");
        assert!(select(&chain, &profiles, Some("paid")).is_none());
        assert!(select(&chain, &profiles, Some("missing")).is_none());
        assert_eq!(select(&chain, &at(16), None).unwrap().id, "full");
        let s = json!({"identity":{"account_id":"user"}});
        assert_eq!(key("codex", "local", &s), key("codex", "peer", &s));
        assert_ne!(key("claude", "local", &s), key("codex", "peer", &s));
    }
}
