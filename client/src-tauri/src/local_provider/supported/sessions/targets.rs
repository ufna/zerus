//! User proposals are inert. Only the native review joins them to a live
//! peer identity and, for local sessions, a held directory handle.

use super::*;
use std::collections::BTreeMap;
use zerus_client_core::creation::canonical_uuid;
use zerus_client_core::model_servers::{self, DirectServer};

const DESTINATION: &str = "destination";
const MAX_OWNERS: usize = 4;
const REVIEW_ROWS: usize = 4;
const REVIEW_CHARS: usize = 1400;

pub(super) struct Target {
    agent: &'static str,
    peer: Option<Peer>,
    account: Option<String>,
    model: Option<String>,
    server: Option<DirectServer>,
    effort: Option<String>,
    selected: Option<Value>,
    binding: Option<Value>,
    separate: bool,
    picked: Option<Value>,
}

struct Peer {
    alias: String,
    machine: String,
    folder: String,
}

impl Target {
    pub(super) fn local(&self) -> bool {
        self.peer.is_none() && self.selected.is_none()
    }

    pub(super) fn reusing(&self) -> bool {
        self.selected.is_some()
    }

    pub(super) fn shared_local(&self) -> bool {
        self.local() && !self.separate
    }
}

fn remote_folder(dir: &str) -> bool {
    dir.len() <= 1024
        && dir.starts_with('/')
        && !dir[1..]
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || part.trim() != part)
        && !dir.chars().any(|c| {
            c.is_control()
                || (c != ' ' && c.is_whitespace())
                || matches!(c, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
}

fn identifier(text: &str, max: usize) -> bool {
    text.len() <= max
        && text
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub(super) fn parse(selection: &Value) -> Result<Vec<Target>> {
    let list = selection
        .as_array()
        .filter(|v| (1..=MAX_TARGETS).contains(&v.len()))
        .ok_or("invalid")?;
    let mut peers = BTreeMap::new();
    let mut folders = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut selected = Vec::new();
    for row in list {
        let fields = row.as_object().ok_or("invalid")?;
        let agent = match row["agent"].as_str() {
            Some("codex") => "codex",
            Some("claude") => "claude",
            Some("kimi") if fields.contains_key("selected") => "kimi",
            _ => return Err("invalid"),
        };
        let alias = row["computer"].as_str().ok_or("invalid")?;
        let optional_identifier = |key: &str| {
            fields
                .get(key)
                .map(|v| {
                    v.as_str()
                        .filter(|s| identifier(s, 128))
                        .map(str::to_owned)
                        .ok_or("invalid")
                })
                .transpose()
        };
        let account = optional_identifier("account")?;
        let server: Option<DirectServer> = fields
            .get("server")
            .map(|s| {
                if !s.is_object() {
                    return Err("invalid");
                }
                serde_json::from_value(s.clone()).map_err(|_| "invalid")
            })
            .transpose()?;
        let model = if let Some(pin) = &server {
            if !alias.is_empty()
                || account.is_some()
                || fields.contains_key("effort")
                || fields.contains_key("selected")
            {
                return Err("invalid");
            }
            Some(
                row["model"]
                    .as_str()
                    .filter(|s| pin.valid(s))
                    .ok_or("invalid")?
                    .to_owned(),
            )
        } else {
            optional_identifier("model")?
        };
        // The native hook journal can retain 120 ASCII characters of a
        // model identity. A longer choice cannot round-trip exactly.
        if model
            .as_ref()
            .is_some_and(|id| id.len() > 120 || (account.is_none() && server.is_none()))
        {
            return Err("invalid");
        }
        let effort = optional_identifier("effort")?;
        if let Some(level) = effort.as_deref() {
            let supported = matches!(
                level,
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
            ) || (agent == "codex" && level == "persistent");
            if model.is_none() || !supported {
                return Err("invalid");
            }
        }
        // Renderer input is only a lookup key and refusal constraints.
        // Session label, account and directory come from the native mirror.
        let selection = fields.get("selected");
        let separate = match fields.get("separateFolder") {
            None => false,
            Some(Value::Bool(true)) if selection.is_none() => true,
            _ => return Err("invalid"),
        };
        if let Some(pin) = selection {
            let conversation = pin["conversation_id"].as_str().ok_or("invalid")?;
            let id = if agent == "kimi" {
                conversation.strip_prefix("session_").ok_or("invalid")?
            } else {
                conversation
            };
            if account.is_some()
                || model.is_some()
                || effort.is_some()
                || fields.contains_key("folder")
                || !pin.as_object().is_some_and(|v| v.len() == 4)
                || !canonical_uuid(id)
                || !["launch_id", "session_id", "run_id"]
                    .iter()
                    .all(|&k| pin[k].as_str().is_some_and(canonical_uuid))
                || !seen.insert((alias, pin["session_id"].as_str().ok_or("invalid")?))
            {
                return Err("invalid");
            }
        }
        let width = fields.len()
            - usize::from(account.is_some())
            - usize::from(model.is_some())
            - usize::from(server.is_some())
            - usize::from(effort.is_some())
            - usize::from(selection.is_some())
            - usize::from(separate);
        let peer = if alias.is_empty() {
            if width != 2 {
                return Err("invalid");
            }
            None
        } else {
            let machine = row["machine"].as_str().ok_or("invalid")?;
            let dir = if selection.is_some() {
                ""
            } else {
                row["folder"].as_str().ok_or("invalid")?
            };
            if width != 4 - usize::from(selection.is_some())
                || !canonical_uuid(machine)
                || !identifier(alias, 63)
                || (selection.is_none()
                    && (!remote_folder(dir)
                        || (!separate && folders.insert(alias, dir).is_some_and(|d| d != dir))))
            {
                return Err("invalid");
            }
            if peers
                .insert(alias, machine)
                .is_some_and(|prev| prev != machine)
                || peers
                    .iter()
                    .any(|(&other, &id)| other != alias && id == machine)
            {
                return Err("invalid");
            }
            Some(Peer {
                alias: alias.into(),
                machine: machine.into(),
                folder: dir.into(),
            })
        };
        selected.push(Target {
            agent,
            peer,
            account,
            model,
            server,
            effort,
            selected: selection.cloned(),
            binding: None,
            separate,
            picked: None,
        });
    }
    if peers.len() + usize::from(selected.iter().any(|target| target.peer.is_none())) > MAX_OWNERS {
        return Err("invalid");
    }
    Ok(selected)
}

// Read the local CLI configuration once per check, never the network or a
// renderer cache. The launch owner also checks the actual configuration.
pub(super) fn verify_servers(plan: &[Target]) -> Result<()> {
    if !plan.iter().any(|target| target.server.is_some()) {
        return Ok(());
    }
    let listed = model_servers::run(&zerus_client_core::default_hgs(), &model_servers::Op::List)
        .map_err(|_| DESTINATION)?;
    check_servers(plan, &model_servers::parse_list(&listed))
}

fn check_servers(plan: &[Target], servers: &[model_servers::Server]) -> Result<()> {
    for target in plan {
        if let Some(pin) = &target.server {
            let mut rows = servers.iter().filter(|s| s.name == pin.name);
            let row = rows.next().ok_or(DESTINATION)?;
            if rows.next().is_some()
                || !row.session_preview
                || !pin.matches(
                    target.agent,
                    &row.name,
                    &row.base_url,
                    &row.kind,
                    &row.protocol,
                )
            {
                return Err(DESTINATION);
            }
        }
    }
    Ok(())
}

// Only the desktop can supply a local path. Keep each selected directory
// open through enrollment, even when the person chose the same folder twice.
pub(super) fn pick_individual(
    plan: &mut [Target],
    mut pick: impl FnMut(usize) -> Result<Option<PathBuf>>,
    held: &mut Vec<fs::File>,
) -> Result<bool> {
    for (index, target) in plan.iter_mut().enumerate() {
        if target.local() && target.separate {
            let Some(path) = pick(index + 1)? else {
                return Ok(false);
            };
            let (scope, handle) = folder(path)?;
            held.push(handle);
            target.picked = Some(scope);
        }
    }
    Ok(true)
}

pub(super) fn bind(
    plan: &mut [Target],
    lookup: impl Fn(&str, &str) -> Option<zerus_client_core::ViewRow>,
    handles: &mut Vec<fs::File>,
) -> Result<()> {
    for target in plan {
        let Some(pin) = &target.selected else {
            continue;
        };
        let alias = target.peer.as_ref().map_or("", |p| p.alias.as_str());
        let id = pin["session_id"].as_str().ok_or(DESTINATION)?;
        let row = lookup(alias, id).ok_or(DESTINATION)?;
        let mut selected = json!({"session_id":row.session_id, "launch_id":row.launch_id,
            "run_id":row.run_id, "conversation_id":row.conversation_id});
        if &selected != pin
            || row.agent != target.agent
            || !row.tracked
            || row.state != "running"
            || row.archived_at.is_some()
            || row.archive_id.is_some()
            || !row.name.starts_with(&format!("{}/", target.agent))
            || row.name.len() > 512
            || row.name.chars().any(|c| {
                c.is_control()
                    || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
            })
        {
            return Err(DESTINATION);
        }
        selected["name"] = json!(row.name);
        let mut bound = if let Some(peer) = &target.peer {
            if !remote_folder(&row.cwd) {
                return Err(DESTINATION);
            }
            json!({"machine":peer.machine,"folder":row.cwd})
        } else {
            let (scope, handle) = folder(PathBuf::from(&row.cwd)).map_err(|_| DESTINATION)?;
            handles.push(handle);
            scope
        };
        bound["selected"] = selected;
        bound["agent"] = json!(target.agent);
        bound["computer"] = json!(alias);
        if !row.account_id.is_empty() {
            if !identifier(&row.account_id, 128) {
                return Err(DESTINATION);
            }
            bound["account"] = json!(row.account_id);
        }
        if target.binding.as_ref().is_some_and(|prior| prior != &bound) {
            return Err(DESTINATION);
        }
        target.binding = Some(bound);
    }
    Ok(())
}

// Reject disconnected cards and reassigned aliases on both sides of the
// native dialog. The remote CLI independently checks its identity before
// receiving the approval, then pins the directory on that machine.
pub(super) fn verify(plan: &[Target], live: impl Fn(&str) -> Option<MachineMeta>) -> Result<()> {
    for peer in plan.iter().filter_map(|t| t.peer.as_ref()) {
        let card = live(&peer.alias).ok_or(DESTINATION)?;
        if card.machine_id.as_deref() != Some(&peer.machine)
            || card.ok != Some(true)
            || card.local_sessions == Some(false)
            || !matches!(card.platform.as_deref(), Some("linux" | "macos"))
        {
            return Err(DESTINATION);
        }
    }
    Ok(())
}

pub(super) fn confirmed_scope(
    plan: &[Target],
    local: Option<&Value>,
    limit: u64,
    notice: Option<&str>,
) -> Result<(Value, Vec<String>)> {
    if !(1..=MAX_TARGETS).contains(&plan.len()) {
        return Err("invalid");
    }
    let mut targets = Vec::new();
    let mut pages = Vec::new();
    // Keep a long directory and the slot it belongs to on the same page.
    // Never cut a path to fit. Single large targets get their own page.
    while targets.len() < plan.len() {
        let start = targets.len();
        let mut end = plan.len().min(start + REVIEW_ROWS);
        loop {
            let page = with_notice(
                review_page(&plan[start..end], local, &mut targets, limit)?,
                notice,
            );
            if end == start + 1 || page.chars().count() <= REVIEW_CHARS {
                pages.push(page);
                break;
            }
            targets.truncate(start);
            end -= 1;
        }
    }
    Ok((json!({"targets":targets}), pages))
}

fn review_page(
    plan: &[Target],
    local: Option<&Value>,
    targets: &mut Vec<Value>,
    limit: u64,
) -> Result<String> {
    let reuse = plan.iter().any(Target::reusing);
    let mut message = if reuse {
        render(&text!("Sessions this extension can use"))
    } else {
        render(&text!("New agent sessions"))
    };
    let here = render(&text!("This computer"));
    let default_account = render(&text!("Automatic at launch"));
    let mut peers = BTreeMap::new();
    for target in plan {
        let index = targets.len();
        if let Some(peer) = &target.peer {
            peers.insert(peer.alias.as_str(), &peer.machine);
        }
        if target.reusing() {
            let bound = target.binding.as_ref().ok_or(DESTINATION)?;
            let label = target
                .peer
                .as_ref()
                .map_or(here.as_str(), |peer| &peer.alias);
            let current = render(&text!("Existing session"));
            let name = bound["selected"]["name"].as_str().ok_or(DESTINATION)?;
            let folder = bound["folder"].as_str().ok_or(DESTINATION)?;
            let session_id = bound["selected"]["session_id"]
                .as_str()
                .ok_or(DESTINATION)?;
            let account = bound["account"].as_str().unwrap_or("");
            message.push_str(&format!(
                "\n{}. {current} — {label}\n{name}  {account}\n{folder}\n{session_id}",
                index + 1
            ));
            targets.push(bound.clone());
            continue;
        }
        let agent = target.agent;
        let name = match agent {
            "claude" => "Claude",
            "codex" => "Codex",
            _ => return Err(DESTINATION),
        };
        let label = if let Some(peer) = &target.peer {
            targets.push(json!({"computer":peer.alias,"machine":peer.machine,"agent":agent,"folder":peer.folder}));
            peer.alias.as_str()
        } else {
            let mut slot = if target.separate {
                target.picked.as_ref()
            } else {
                local
            }
            .ok_or("invalid")?
            .clone();
            slot["computer"] = json!("");
            slot["agent"] = json!(agent);
            targets.push(slot);
            &here
        };
        if let Some(account) = &target.account {
            targets[index]["account"] = json!(account);
        }
        if target.separate {
            targets[index]["separateFolder"] = json!(true);
        }
        if let Some(pin) = &target.server {
            targets[index]["server"] = json!(pin);
            let title = render(&text!("Server"));
            message.push_str(&format!(
                "\n{}. {name} — {label}\n{title} — {}\n{}",
                index + 1,
                pin.name,
                pin.root
            ));
        } else {
            let account = target.account.as_deref().unwrap_or(&default_account);
            message.push_str(&format!("\n{}. {name} — {label} — {account}", index + 1));
        }
        if let Some(model) = &target.model {
            targets[index]["model"] = json!(model);
            let title = render(&text!("Model"));
            message.push_str(&format!("\n{title} — {model}"));
        }
        if let Some(effort) = &target.effort {
            targets[index]["effort"] = json!(effort);
            let title = render(&text!("Effort"));
            message.push_str(&format!("\n{title} — {effort}"));
        }
        let dir = targets[index]["folder"].as_str().ok_or("invalid")?;
        message.push_str(&format!("\n{dir}"));
    }
    let risk = if plan.iter().any(|target| target.server.is_some()) {
        render(&text!("The extension can start agents and send instructions without asking again. The selected model servers can receive prompts and project data. Agents keep their normal permissions and can act outside the selected folders."))
    } else {
        render(&text!("The extension can start agents and send instructions on these computers without asking again. Agents use the accounts shown above and their normal permissions. They can act outside the selected folders."))
    };
    let limit = operation_notice(limit);
    message.push_str(&format!("\n\n{risk}\n\n{limit}"));
    if reuse {
        message.push_str(&format!("\n\n{}",render(&text!("New instructions enter the selected conversations with their existing history and permissions. Disabling access leaves these sessions running."))));
    }
    if plan.iter().any(|target| target.separate) {
        let note = render(&text!("Zerus uses the folders shown for each session. It does not create worktrees, copy files or isolate agents from one another."));
        message.push_str(&format!("\n\n{note}"));
    }
    if !peers.is_empty() {
        let remote = render(&text!("Remote computers bind the folders when access starts. Zerus does not sync files between computers."));
        message.push_str(&format!("\n\n{remote}"));
    }
    for (alias, machine) in peers {
        message.push_str(&format!("\n\n{alias} — {machine}"));
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    const NODE: &str = "11111111-2222-4333-8444-555555555555";
    const OTHER: &str = "22222222-2222-4333-8444-555555555555";

    fn remote() -> Value {
        json!({"computer":"studio","machine":NODE,"agent":"claude","folder":"/Users/example/demo room"})
    }

    fn local() -> Value {
        json!({"computer":"","agent":"codex"})
    }

    #[test]
    fn kimi_requires_a_selected_native_conversation() {
        let id = format!("session_{NODE}");
        let target = json!({"agent":"kimi","computer":"studio","machine":OTHER,
            "selected":{"session_id":NODE,"run_id":OTHER,"conversation_id":id,"launch_id":OTHER}});
        let mut plan = parse(&json!([target])).unwrap();
        let mut row = zerus_client_core::ViewRow {
            session_id: Some(NODE.into()),
            run_id: Some(OTHER.into()),
            launch_id: Some(OTHER.into()),
            conversation_id: Some(id.clone()),
            cwd: "/example".into(),
            state: "running".into(),
            tracked: true,
            agent: "kimi".into(),
            name: "kimi/example/chosen".into(),
            ..Default::default()
        };
        bind(&mut plan, |_, _| Some(row.clone()), &mut Vec::new()).unwrap();
        let (scope, _) = confirmed_scope(&plan, None, DEFAULT_OPERATION_LIMIT, None).unwrap();
        assert_eq!(scope["targets"][0]["selected"]["conversation_id"], id);
        row.conversation_id = Some(format!("session_{OTHER}"));
        assert!(bind(&mut plan, |_, _| Some(row.clone()), &mut Vec::new()).is_err());
        for field in ["launch_id", "run_id", "session_id", "conversation_id"] {
            let mut bad = target.clone();
            bad["selected"][field] = if field == "conversation_id" {
                json!(NODE)
            } else {
                json!(id)
            };
            assert!(parse(&json!([bad])).is_err());
        }
        let mut bad = target;
        bad["agent"] = json!("claude");
        assert!(parse(&json!([bad])).is_err());
        assert!(parse(&json!([{"agent":"kimi","computer":""}])).is_err());
    }

    #[test]
    fn existing_slots_resolve_native_pins_and_recheck_the_dialog() {
        let selected =
            json!({"session_id":NODE,"run_id":OTHER,"conversation_id":NODE,"launch_id":OTHER});
        let target = json!({"agent":"codex","computer":"","selected":selected});
        let mut plan = parse(&json!([target])).unwrap();
        assert!(!plan[0].local());
        assert!(confirmed_scope(&plan, None, DEFAULT_OPERATION_LIMIT, None).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        let row = zerus_client_core::ViewRow {
            session_id: Some(NODE.into()),
            run_id: Some(OTHER.into()),
            conversation_id: Some(NODE.into()),
            launch_id: Some(OTHER.into()),
            cwd: path.to_str().unwrap().into(),
            state: "running".into(),
            tracked: true,
            agent: "codex".into(),
            name: "codex/example/one".into(),
            account_id: "main".into(),
            ..Default::default()
        };
        let mut held = Vec::new();
        bind(
            &mut plan,
            |alias, id| {
                assert_eq!((alias, id), ("", NODE));
                Some(row.clone())
            },
            &mut held,
        )
        .unwrap();
        assert_eq!(held.len(), 1);
        let (scope, pages) = confirmed_scope(&plan, None, DEFAULT_OPERATION_LIMIT, None).unwrap();
        assert_eq!(pages.len(), 1);
        let message = &pages[0];
        assert_eq!(scope["targets"][0]["selected"]["name"], row.name);
        assert_eq!(scope["targets"][0]["account"], "main");
        assert!(message.contains(&row.name) && message.contains(NODE));
        for update in [
            zerus_client_core::ViewRow {
                conversation_id: Some(OTHER.into()),
                ..row.clone()
            },
            zerus_client_core::ViewRow {
                account_id: "replacement".into(),
                ..row.clone()
            },
            zerus_client_core::ViewRow {
                state: "stopped".into(),
                ..row.clone()
            },
            zerus_client_core::ViewRow {
                name: "codex/example/new".into(),
                ..row.clone()
            },
        ] {
            assert_eq!(
                bind(&mut plan, |_, _| Some(update.clone()), &mut Vec::new()),
                Err(DESTINATION)
            );
        }
        assert!(parse(&json!([target, target])).is_err());
        for field in ["folder", "account", "model", "existing", "name"] {
            let mut forged = target.clone();
            forged[field] = json!("substitution");
            assert!(parse(&json!([forged])).is_err());
        }
        let remote =
            json!({"agent":"codex","computer":"studio","machine":OTHER,"selected":selected});
        let mut plan = parse(&json!([remote])).unwrap();
        bind(&mut plan, |_, _| Some(row.clone()), &mut Vec::new()).unwrap();
        let entry = &confirmed_scope(&plan, None, DEFAULT_OPERATION_LIMIT, None)
            .unwrap()
            .0["targets"][0];
        assert_eq!(entry["machine"], OTHER);
        assert_eq!(entry["folder"], row.cwd);
        assert!(entry.get("inode").is_none() && entry.get("model").is_none());
        assert!(entry.get("effort").is_none());
        let mut forged = remote;
        forged["account"] = json!("main");
        forged["model"] = json!("foreign");
        assert!(parse(&json!([forged])).is_err());
        forged["effort"] = json!("high");
        assert!(parse(&json!([forged])).is_err());
    }

    #[test]
    fn only_a_session_enable_can_propose_an_ordered_plan() {
        let mut req = json!({"op":"enable","id":"example.demo","generation":"c".repeat(32),"targets":[remote(),local()]});
        assert_eq!(super::super::super::validate(&req), Ok("enable"));
        for op in ["remove", "disable", "list", "add", "tick"] {
            req["op"] = json!(op);
            assert_eq!(super::super::super::validate(&req), Err("invalid"));
        }
        let mut forged = local();
        forged["folder"] = json!("/new");
        for bad in [
            json!([]),
            Value::Array(vec![local(); 17]),
            json!([forged]),
            json!([{"agent":"claude","computer":"","key":"a"}]),
        ] {
            assert!(parse(&bad).is_err());
        }
    }

    #[test]
    fn account_is_optional_per_slot_and_reviewed_exactly() {
        let mut first = remote();
        first["account"] = json!("reviewer-1");
        let plan = parse(&json!([first, remote()])).unwrap();
        let (scope, pages) = confirmed_scope(&plan, None, DEFAULT_OPERATION_LIMIT, None).unwrap();
        let message = &pages[0];
        assert_eq!(scope["targets"][0], first);
        assert_eq!(scope["targets"][1], remote());
        assert_eq!(message.matches("reviewer-1").count(), 1);
        for invalid in [
            Value::Null,
            json!(""),
            json!("_hidden"),
            json!("a/b"),
            json!("a\nb"),
            json!("a".repeat(129)),
        ] {
            first["account"] = invalid;
            assert!(parse(&json!([first])).is_err());
        }
    }

    #[test]
    fn model_requires_an_exact_owner_identifier_on_new_slots() {
        for invalid in [
            Value::Null,
            json!(false),
            json!(12),
            json!([]),
            json!(""),
            json!("_hidden"),
            json!("-flag"),
            json!(".dot"),
            json!("a/b"),
            json!("a:b"),
            json!("a b"),
            json!("a\n"),
            json!("a\u{202e}b"),
            json!("модель"),
            json!("m".repeat(121)),
        ] {
            for mut slot in [local(), remote()] {
                slot["account"] = json!("fixture");
                slot["model"] = invalid.clone();
                assert!(parse(&json!([slot])).is_err(), "{invalid}");
            }
        }
        let mut slot = local();
        slot["model"] = json!("model-1");
        assert!(parse(&json!([slot])).is_err());
    }

    #[test]
    fn effort_requires_an_explicit_account_model_and_an_exact_agent_level() {
        for mut slot in [local(), remote()] {
            slot["effort"] = json!("high");
            assert!(parse(&json!([slot])).is_err());
            slot["account"] = json!("fixture");
            assert!(parse(&json!([slot])).is_err());
            slot["model"] = json!("model-1");
            for level in [
                "none",
                "minimal",
                "low",
                "medium",
                "high",
                "xhigh",
                "max",
                "ultra",
                "persistent",
            ] {
                slot["effort"] = json!(level);
                let codex_only = level == "persistent";
                assert_eq!(
                    parse(&json!([slot])).is_ok(),
                    !codex_only || slot["agent"] == "codex",
                    "{slot}"
                );
            }
            for bad in [
                Value::Null,
                json!(false),
                json!(1),
                json!([]),
                json!(""),
                json!("High"),
                json!("high "),
                json!("high\n"),
                json!("x-high"),
                json!("off"),
                json!("on"),
            ] {
                slot["effort"] = bad;
                assert!(parse(&json!([slot])).is_err(), "{slot}");
            }
            slot["effort"] = json!("high");
            slot["effort_options"] = json!(["high"]);
            assert!(parse(&json!([slot])).is_err());
        }
    }

    #[test]
    fn new_local_server_is_reviewed_and_rechecked_without_account_fallback() {
        let endpoint = "https://api.example.test/local";
        let pin = json!({"name":"_lab","root":endpoint});
        let choice = json!({"computer":"","agent":"codex","server":pin,"model":"org/edge:q4"});
        let plan = parse(&json!([choice, remote()])).unwrap();
        let row = model_servers::Server {
            name: "_lab".into(),
            base_url: endpoint.into(),
            kind: "openai".into(),
            session_preview: true,
            ..Default::default()
        };
        assert!(check_servers(&plan, std::slice::from_ref(&row)).is_ok());
        assert!(check_servers(&plan, &[]).is_err());
        assert!(check_servers(&plan, &[row.clone(), row.clone()]).is_err());
        for stale in [
            model_servers::Server {
                session_preview: false,
                ..row.clone()
            },
            model_servers::Server {
                kind: "anthropic".into(),
                ..row.clone()
            },
            model_servers::Server {
                protocol: "model-catalog/2".into(),
                ..row.clone()
            },
            model_servers::Server {
                name: "renamed".into(),
                ..row.clone()
            },
            model_servers::Server {
                base_url: format!("{endpoint}/other"),
                ..row.clone()
            },
        ] {
            assert!(check_servers(&plan, &[stale]).is_err());
        }
        let folder = json!({"folder":"/local","device":"7","inode":"22"});
        let (scope, pages) =
            confirmed_scope(&plan, Some(&folder), DEFAULT_OPERATION_LIMIT, None).unwrap();
        assert_eq!(scope["targets"][0]["server"], pin);
        assert_eq!(scope["targets"][0]["model"], "org/edge:q4");
        assert!(scope["targets"][0].get("account").is_none());
        assert!(scope["targets"][1].get("server").is_none());
        assert!(pages[0].contains(&format!("_lab\n{endpoint}\n")));
        assert!(pages[0].contains("org/edge:q4\n/local"));
        let mut other = remote();
        other["server"] = pin;
        other["model"] = json!("small");
        assert!(parse(&json!([other])).is_err());
        for (field, value) in [
            ("account", json!("a")),
            ("effort", json!("high")),
            ("selected", json!({})),
            ("server", Value::Null),
            ("server", json!(["lab", endpoint])),
            ("server", json!({"name":"lab","root":endpoint,"key":true})),
            ("model", Value::Null),
            ("model", json!("a/../b")),
            ("model", json!("--help")),
        ] {
            let mut bad = choice.clone();
            bad[field] = value;
            assert!(parse(&json!([bad])).is_err(), "{bad}");
        }
    }

    #[test]
    fn mixed_review_pages_keep_models_with_their_approved_launches() {
        let longest = "A8_.".repeat(30);
        let mut first = local();
        first["model"] = json!(longest);
        first["account"] = json!("writer");
        first["effort"] = json!("persistent");
        let mut last = remote();
        last["model"] = json!("9-Pro.v2_B");
        last["account"] = json!("second");
        last["effort"] = json!("none");
        last["separateFolder"] = json!(true);
        last["folder"] = json!("/other");
        let mut model_only = remote();
        model_only["account"] = json!("writer");
        model_only["model"] = json!("Claude-1");
        let rows = json!([first, remote(), local(), model_only, last]);
        let request =
            json!({"op":"enable","id":"example.demo","generation":"c".repeat(32),"targets":rows});
        assert_eq!(super::super::super::validate(&request), Ok("enable"));
        let plan = parse(&rows).unwrap();
        let pin = json!({"folder":"/local","device":"7","inode":"22"});
        let (scope, pages) =
            confirmed_scope(&plan, Some(&pin), DEFAULT_OPERATION_LIMIT, None).unwrap();
        assert_eq!(
            scope["targets"][0],
            json!({"agent":"codex","computer":"","folder":"/local",
            "device":"7","inode":"22","account":"writer","model":longest,"effort":"persistent"})
        );
        assert_eq!(scope["targets"][1], remote());
        assert!(scope["targets"][2].get("model").is_none());
        assert_eq!(scope["targets"][3], model_only);
        assert_eq!(scope["targets"][4], last);
        assert!(pages.len() >= 2);
        let label = render(&text!("Model"));
        let effort = render(&text!("Effort"));
        assert!(pages[0].contains(&format!(
            "writer\n{label} — {longest}\n{effort} — persistent\n/local"
        )));
        let end = pages.last().unwrap();
        assert!(end.contains(&format!(
            "5. Claude — studio — second\n{label} — 9-Pro.v2_B\n{effort} — none\n/other"
        )));
        let text = pages.join("\n");
        assert_eq!(text.matches(&format!("\n{label} — ")).count(), 3);
        assert_eq!(text.matches(&format!("\n{effort} — ")).count(), 2);
    }

    #[test]
    fn refuses_ambiguous_remote_destinations() {
        for (key, value) in [
            ("machine", "unknown"),
            ("agent", "shell"),
            ("computer", "-F"),
            ("computer", "a@b"),
            ("folder", "/"),
            ("folder", "a"),
            ("folder", "/a/../b"),
            ("folder", "/a /b"),
            ("folder", "/a/ b"),
            ("folder", "//a"),
            ("folder", "/a//b"),
            ("folder", "/a/."),
            ("folder", "/a/"),
            ("folder", "/a\nb"),
            ("folder", "/a\u{202e}b"),
            ("folder", "/a\u{a0}b"),
            ("device", "42"),
        ] {
            let mut row = remote();
            row[key] = json!(value);
            assert!(parse(&json!([row])).is_err(), "{key}");
        }
        for (key, value) in [
            ("machine", OTHER),
            ("computer", "second"),
            ("folder", "/other"),
        ] {
            let mut row = remote();
            row[key] = json!(value);
            assert!(parse(&json!([remote(), row])).is_err());
        }
    }

    #[test]
    fn review_uses_live_cards_and_rejects_reassignment() {
        let mut explicit = remote();
        explicit["account"] = json!("fixture");
        explicit["model"] = json!("chosen");
        let plan = parse(&json!([remote(), local(), explicit])).unwrap();
        let card = MachineMeta {
            machine_id: Some(NODE.into()),
            ok: Some(true),
            platform: Some("macos".into()),
            ..Default::default()
        };
        verify(&plan, |alias| (alias == "studio").then(|| card.clone())).unwrap();
        assert_eq!(verify(&plan, |_| None), Err(DESTINATION));
        for stale in [
            MachineMeta {
                machine_id: Some(OTHER.into()),
                ..card.clone()
            },
            MachineMeta {
                local_sessions: Some(false),
                ..card.clone()
            },
            MachineMeta {
                platform: Some("windows".into()),
                ..card.clone()
            },
            MachineMeta {
                ok: Some(false),
                ..card
            },
        ] {
            assert_eq!(verify(&plan, |_| Some(stale.clone())), Err(DESTINATION));
        }
    }

    #[test]
    fn individual_folders_are_shown_and_granted_for_the_exact_slot() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        let first = root.join("one");
        let last = root.join("two");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&last).unwrap();
        let mut own = local();
        own["separateFolder"] = json!(true);
        own["account"] = json!("reviewer");
        let mut peer = remote();
        peer["separateFolder"] = json!(true);
        peer["folder"] = json!("/peer/other");
        let mut plan = parse(&json!([own, remote(), local(), peer, own])).unwrap();
        let mut held = Vec::new();
        let (shared, _file) = folder(root.clone()).unwrap();
        assert!(confirmed_scope(&plan, Some(&shared), DEFAULT_OPERATION_LIMIT, None).is_err());
        assert!(pick_individual(
            &mut plan,
            |number| {
                Ok(Some(match number {
                    1 => first.clone(),
                    5 => last.clone(),
                    _ => panic!("a shared or remote target must not open another picker"),
                }))
            },
            &mut held
        )
        .unwrap());
        assert_eq!(held.len(), 2);
        let (scope, pages) =
            confirmed_scope(&plan, Some(&shared), DEFAULT_OPERATION_LIMIT, None).unwrap();
        assert_eq!(pages.len(), 2);
        let targets = &scope["targets"];
        assert_eq!(targets[1], remote());
        assert_eq!(targets[3], peer);
        assert_eq!(targets[2]["folder"], json!(root));
        assert!(targets[2].get("separateFolder").is_none());
        for (i, path) in [first, last].iter().enumerate() {
            let slot = i * 4;
            assert_eq!(targets[slot]["folder"], json!(path));
            assert_eq!(
                targets[slot]["inode"],
                held[i].metadata().unwrap().ino().to_string()
            );
            assert_eq!(targets[slot]["separateFolder"], true);
            assert_eq!(targets[slot]["account"], "reviewer");
            assert!(pages[i].contains(&format!("{}. Codex", slot + 1)));
            assert!(pages[i].contains(&format!("reviewer\n{}", path.display())));
            assert!(!pages[1 - i].contains(path.to_str().unwrap()));
        }
        assert!(pages[0].contains("/Users/example/demo room"));
        assert!(pages[0].contains("/peer/other"));
        assert!(pages[0].find("/Users/example").unwrap() < pages[0].find("/peer/other").unwrap());
    }

    #[test]
    fn individual_choice_never_replaces_identity_checks_or_falls_back_on_cancel() {
        let mut marked = remote();
        marked["separateFolder"] = json!(true);
        marked["folder"] = json!("/other");
        let mut changed = marked.clone();
        changed.as_object_mut().unwrap().remove("separateFolder");
        assert!(parse(&json!([marked, remote(), changed])).is_err());
        marked["machine"] = json!(OTHER);
        assert!(parse(&json!([remote(), marked])).is_err());
        for flag in [json!(false), json!("true"), Value::Null, json!(1)] {
            assert!(
                parse(&json!([{"agent":"codex","computer":"","separateFolder":flag}])).is_err()
            );
        }
        let mut local = local();
        local["separateFolder"] = json!(true);
        let mut plan = parse(&json!([local])).unwrap();
        assert!(!plan[0].shared_local());
        assert!(!pick_individual(&mut plan, |_| Ok(None), &mut Vec::new()).unwrap());
        assert!(confirmed_scope(
            &plan,
            Some(&json!({"folder":"/wrong"})),
            DEFAULT_OPERATION_LIMIT,
            None
        )
        .is_err());
        local["selected"] =
            json!({"session_id":NODE,"run_id":OTHER,"conversation_id":NODE,"launch_id":OTHER});
        assert!(parse(&json!([local])).is_err());
        local.as_object_mut().unwrap().remove("selected");
        local["folder"] = json!("/untrusted");
        assert!(parse(&json!([local])).is_err());
    }

    #[test]
    fn long_paths_get_their_own_page_and_keep_the_original_slot_numbers() {
        let rows: Vec<_> = (0..5)
            .map(|index| {
                let mut row = remote();
                row["folder"] = json!(format!("/item-{index}/{}", "long/".repeat(190)) + "end");
                row["separateFolder"] = json!(true);
                row
            })
            .collect();
        let plan = parse(&json!(rows)).unwrap();
        let (scope, pages) = confirmed_scope(&plan, None, DEFAULT_OPERATION_LIMIT, None).unwrap();
        assert_eq!(scope["targets"], json!(rows));
        assert_eq!(pages.len(), rows.len());
        for (i, page) in pages.iter().enumerate() {
            assert!(page.contains(&format!("{}. Claude", i + 1)));
            assert!(page.contains(rows[i]["folder"].as_str().unwrap()));
            assert_eq!(page.matches("/item-").count(), 1);
        }
    }

    #[test]
    fn sixteen_targets_are_reviewed_in_order_across_pages_for_at_most_four_owners() {
        let mut rows = Vec::new();
        for i in 0..16 {
            let mut slot = remote();
            slot["computer"] = json!(format!("peer{}", i % 4));
            slot["machine"] = json!(format!("00000000-2222-4333-8444-{:012}", i % 4));
            slot["account"] = json!(format!("account-{i:02}"));
            rows.push(slot);
        }
        let plan = parse(&json!(rows)).unwrap();
        let (scope, pages) = confirmed_scope(&plan, None, DEFAULT_OPERATION_LIMIT, None).unwrap();
        assert_eq!(scope["targets"], json!(rows));
        assert_eq!(pages.len(), 4);
        assert!(pages.iter().all(|text| text.contains("128")));
        for i in 0..16 {
            assert!(pages[i / 4].contains(&format!(
                "{}. Claude — peer{} — account-{i:02}",
                i + 1,
                i % 4
            )));
        }
        let notice = "Note".repeat(90);
        let (ack, pages) = confirmed_scope(&plan, None, 10_000, Some(&notice)).unwrap();
        assert_eq!(ack, scope);
        assert!(pages.iter().all(|text| text.starts_with(&notice)));
        assert!(pages
            .iter()
            .all(|text| text.contains("10000") && !text.contains("128") && !text.contains("%1")));
        assert!(pages
            .iter()
            .all(|text| text.chars().count() <= REVIEW_CHARS));
        rows[0] = local();
        assert!(parse(&json!(rows)).is_err());
    }

    #[test]
    fn exact_order_is_both_shown_and_granted_with_native_local_pin() {
        let plan = parse(&json!([remote(), local(), remote()])).unwrap();
        assert!(confirmed_scope(&plan, None, DEFAULT_OPERATION_LIMIT, None).is_err());
        let local = json!({"folder":"/local","device":"7","inode":"22"});
        let (scope, pages) =
            confirmed_scope(&plan, Some(&local), DEFAULT_OPERATION_LIMIT, None).unwrap();
        let msg = &pages[0];
        assert_eq!(scope["targets"][0], remote());
        assert_eq!(
            scope["targets"][1],
            json!({"agent":"codex","computer":"","folder":"/local","device":"7","inode":"22"})
        );
        assert_eq!(scope["targets"][2], remote());
        assert!(msg.contains("1. Claude — studio") && msg.contains("2. Codex"));
        assert!(msg.contains("3. Claude — studio"));
        assert!(msg.contains(&render(&text!("Automatic at launch"))));
        assert_eq!(msg.matches(NODE).count(), 1);
        assert!(msg.contains("/local") && msg.contains("/Users/example/demo room"));
        let only_remote = parse(&json!([remote()])).unwrap();
        assert_eq!(
            confirmed_scope(&only_remote, None, DEFAULT_OPERATION_LIMIT, None)
                .unwrap()
                .0,
            json!({"targets":[remote()]})
        );
    }
}
