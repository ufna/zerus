//! One forward-only Keep Switch for a fresh native limit. The durable
//! dispatch belongs to the source. Never replay a launch or a first message.
use super::*;
use crate::{accounts, config::Config};
use std::time::Instant;

/// A one-time local migration fence. Do not copy it with policy sync.
pub(super) fn activation(p: &Policy) -> Result<f64> {
    let path = root().join("recovery/codex-limits-since");
    if path.exists() {
        return read_json(&path)?
            .as_f64()
            .filter(|v| *v > 0.0)
            .ok_or_else(|| "Invalid Codex limit activation time".into());
    }
    let at = if p.priority_since > 0.0 {
        p.priority_since
    } else {
        now()
    };
    atomic(&path, &at.to_string())?;
    Ok(at)
}

// Only native failures can authorize a different account. The one known
// rolling Kimi window has its own recovery class and no invented deadline.
fn window(s: &Value) -> Option<Option<f64>> {
    let error = &s["provider_error"];
    if error["type"] != "StopFailure" || !matches!(string(error, "agent_id"), "" | "main") {
        return None;
    }
    let reset = match string(s, "agent") {
        "codex" => session_limits::codex_reset(error)?,
        "claude" | "kimi" if error["source"] == "provider_hook" => {
            if s["agent"] == "kimi"
                && class(error) == "rate_limit"
                && provider_errors::rolling_rate_error(error)
            {
                return Some(None);
            }
            if class(error) != "session_limit" {
                return None;
            }
            session_limits::reset_at(error)?
        }
        _ => return None,
    };
    (reset > now() && reset > seconds(error, "at")).then_some(Some(reset))
}

fn eligible(s: &Value, p: &Policy) -> bool {
    let at = seconds(&s["provider_error"], "at");
    !p.account_priority.paused
        && s["phase"] == "error"
        && s["process_state"] == "running"
        && enabled(p, "session_limit")
        && enabled(p, class(&s["provider_error"]))
        && p.priority_since > 0.0
        && at > p.enabled_at.max(p.priority_since)
        && at
            > seconds(s, "recovery_user_at")
                .max(seconds(s, "recovery_cancel_at"))
                .max(seconds(s, "recovery_success_at"))
        && !string(s, "conversation_id").is_empty()
        && !keep_warm::ping_was_last_prompt(s)
        && window(s).is_some()
        && p.account_priority
            .global
            .values()
            .chain(
                p.account_priority
                    .projects
                    .values()
                    .flat_map(|m| m.values()),
            )
            .any(|chain| chain.automatic())
}

fn current_id(s: &Value) -> &str {
    match string(s, "account_id") {
        "" => match string(s, "agent") {
            "claude" => "native-claude",
            "kimi" => "native-kimi",
            _ => "native-codex",
        },
        id => id,
    }
}

// A handoff keeps the starting agent's order, even after the agent changes.
// Pin the cursor before first input. A moved project, changed rule or changed
// login must never jump to another chain or back to its first account.
fn cursor_path(run: &str) -> PathBuf {
    root().join("recovery/routes").join(storage::label_key(run))
}
fn fingerprint(chain: &zerus_client_core::account_priority::Chain) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(chain).expect("serializable account order"))
    )
}

/// Catalog I/O and project lookup stay outside Root. Only a new failure can
/// move to another account. A waiting episode keeps its original schedule.
pub(super) fn plan(s: &Value, p: &Policy) -> Option<Value> {
    if s["phase"] != "error"
        || p.account_priority.is_empty()
        || seconds(&s["provider_error"], "at") <= p.priority_since
    {
        return None;
    }
    let reset = window(s)?;
    let previous = load_job(&owner(s));
    if same_failure(&previous, s) {
        return (eligible(s, p)
            && previous["state"] == "waiting"
            && previous["pending_switch"]["order"] == json!(policy_order(p)))
        .then(|| previous["pending_switch"].clone());
    }
    let config = Config::load().ok()?;
    let source_key = accounts::priority::current_key(&config, string(s, "agent"), current_id(s))?;
    if let Some(reset) = reset.filter(|v| *v > account_reset(&source_key)) {
        atomic(&reset_path(&source_key), &reset.to_string()).ok()?;
    }
    if !eligible(s, p) {
        return None;
    }
    let project = crate::swarm::account_project(&config, s).ok()?;
    let path = cursor_path(string(s, "run_id"));
    let prior = if path.try_exists().ok()? {
        Some(read_json(&path).ok()?)
    } else {
        None
    };
    let anchor = prior
        .as_ref()
        .map_or_else(|| string(s, "agent"), |route| string(route, "anchor"));
    let chain = p
        .account_priority
        .chain(&project, anchor)
        .filter(|c| c.automatic())?;
    let signature = fingerprint(chain);
    let cursor = if let Some(route) = &prior {
        if route["submitted"] != true
            || route["run"] != s["run_id"]
            || route["agent"] != s["agent"]
            || route["key"] != source_key
            || route["project"] != project
            || route["signature"] != signature
        {
            return None;
        }
        Some(usize::try_from(route["index"].as_u64()?).ok()?)
    } else {
        None
    };
    let mut plan =
        accounts::priority::next(&config, anchor, chain, current_id(s), cursor).ok()??;
    plan["source_key"] = json!(source_key);
    plan["project"] = json!(project);
    plan["order"] = json!(policy_order(p));
    plan["signature"] = json!(signature);
    plan["study"] =
        json!(plan["agent"] != s["agent"] || !switch::transfer::supported(string(s, "agent")));
    Some(plan)
}

pub(super) fn reserve(job: &mut Value, plan: &Value, p: &Policy, occupied: bool) -> bool {
    if job["state"] != "waiting"
        || !(job["class"] == "session_limit"
            || (job["class"] == "rate_limit" && job["agent"] == "kimi"))
        || plan["order"] != json!(policy_order(p))
    {
        return false;
    }
    if occupied {
        // Several sessions can exhaust the same window in one observation.
        // Leave the next unattempted hop available to the following round.
        job["pending_switch"] = plan.clone();
        return false;
    }
    job.as_object_mut().unwrap().remove("pending_switch");
    job["switch"] = plan.clone();
    job["action"] = json!("switch_account");
    true
}

fn verify_source(record: &Value, job: &Value) -> Result<()> {
    let saved = load_job(&owner(record));
    let p = policy()?;
    let s = journal::summary(record, true);
    if saved["state"] != "dispatching"
        || saved["id"] != job["id"]
        || saved["request_id"] != job["request_id"]
        || saved["switch"] != job["switch"]
        || job["switch"]["order"] != json!(policy_order(&p))
        || identity(&s) != job["identity"]
        || !same_failure(job, &s)
        || !eligible(&s, &p)
        || seconds(&s, "recovery_user_at") > seconds(job, "user_at")
        || !record["pending_settings"].is_null()
        || codex_tasks::multiple(record)
        || pause_active(record)
        || terminating::pending(record)
    {
        return Err(
            "The original failure, input or account order changed. Automatic Switch stopped."
                .into(),
        );
    }
    let config = Config::load().map_err(|e| e.message)?;
    if accounts::priority::current_key(&config, string(&s, "agent"), current_id(&s)).as_deref()
        != job["switch"]["source_key"].as_str()
    {
        return Err("Source account changed during automatic Switch".into());
    }
    let plan = &job["switch"];
    let rule = p
        .account_priority
        .chain(string(plan, "project"), string(plan, "anchor"));
    if !rule.is_some_and(|rule| {
        rule.automatic()
            && fingerprint(rule) == plan["signature"]
            && (plan["agent"] == s["agent"] || rule.allow_agent_change)
    }) {
        return Err("The account order or agent transfer consent changed".into());
    }
    input::checked_terminal(record, true)?;
    Ok(())
}

fn verify_destination(config: &Config, job: &Value) -> Result<()> {
    let plan = &job["switch"];
    let account = string(plan, "account");
    let agent = string(plan, "agent");
    let (home, _) = accounts::launch_home(config, account, agent).map_err(|e| e.message)?;
    if let Some(reason) = accounts::budget::hold(
        &json!({"agent":agent,"account_id":account,"agent_home":home}),
        now(),
    ) {
        return Err(reason);
    }
    accounts::priority::verify(config, agent, account, string(plan, "key"))
}

fn fresh_target(record: &Value, job: &Value) -> bool {
    let plan = &job["switch"];
    record["session_id"] == plan["session"]
        && record["run_id"] == plan["run"]
        && record["name"] == plan["name"]
        && record["agent"] == plan["agent"]
        && record["account_id"] == plan["account"]
        && if plan["study"] == true {
            record["launch_id"] == plan["launch"]
                && string(record, "fork_parent_id").is_empty()
                && record["launch_dir"] == plan["folder"]
        } else {
            record["fork_parent_id"] == plan["parent"] && record["fork_source_name"] == job["name"]
        }
        && string(record, "agent_home") == string(plan, "home")
        && record["pending_settings"].is_null()
        && !codex_tasks::multiple(record)
        && !pause_active(record)
        && !terminating::pending(record)
        && seconds(record, "recovery_user_at") == 0.0
        && seconds(record, "recovery_cancel_at") == 0.0
        && seconds(record, "input_pending_at") == 0.0
        && !telemetry::work_remains(record)
        // Claude's SessionStart binds a conversation before first input.
        // Its composer can appear first. Codex and Kimi may bind on send.
        && ((plan["study"] == true && record["agent"] != "claude" || resume_input::fork_pending(record))
            && input::first_message_candidate(record)
            || record["phase"] == "idle"
                && record["activity"] == "idle"
                && !string(record, "conversation_id").is_empty())
}

pub(super) fn check_submission(record: &Value, job: &Value) -> Result<()> {
    if !fresh_target(record, job)
        || record["conversation_id"].as_str().unwrap_or("") != string(job, "target_conversation")
    {
        return Err("Switched session changed or received input. Check Terminal.".into());
    }
    let source = read(string(job, "name"))?;
    verify_source(&source, job)?;
    verify_destination(&Config::load().map_err(|e| e.message)?, job)
}

pub(super) fn dispatch(s: &Value, job: &mut Value) -> Result<Value> {
    let config = Config::load().map_err(|e| e.message)?;
    let name = string(s, "name");
    let source = read(name)?;
    verify_source(&source, job)?;
    let account_id = string(&job["switch"], "account").to_owned();
    let (home, recorded_home) =
        accounts::launch_home(&config, &account_id, string(&job["switch"], "agent"))
            .map_err(|e| e.message)?;
    let account = fork::Account {
        id: account_id,
        recorded_home,
    };
    if job["switch"]["study"] == true {
        return study(&config, &source, job, &account.recorded_home);
    }
    let prepared = match switch::transfer::check(&source, &home)? {
        switch::transfer::Admission::Ready(prepared) => prepared,
        switch::transfer::Admission::Unavailable(why) => return Err(why.into()),
    };
    let allocation = launch_identity::Allocation::fresh();
    let tag = switch::visible_tag(&source);
    let target = switch::keep_address(name, tag, &allocation)?;
    let project = crate::swarm::SwitchProject::capture(&config, name, &target, &source, false);
    if project.project_id() != job["switch"]["project"] {
        return Err("Project changed before automatic Switch".into());
    }
    let parent = prepared
        .snapshot_id()
        .unwrap_or_else(|| string(&source, "conversation_id"));
    let plan = &mut job["switch"];
    plan["name"] = json!(target);
    plan["session"] = json!(allocation.session());
    plan["run"] = json!(allocation.run());
    plan["parent"] = json!(parent);
    plan["home"] = json!(account.recorded_home);
    persist(name, job)?;
    let verify = |current: &Value| {
        verify_source(current, job)?;
        verify_destination(&config, job)
    };
    verify(&source)?;
    fork::start_in_account(
        name,
        tag,
        None,
        string(s, "run_id"),
        string(s, "conversation_id"),
        fork::Switch {
            account: &account,
            project: &project,
            transfer: &prepared,
            restored: None,
            creation: false,
            address: Some(&allocation),
            guard: Some(&verify),
            keep_background: false,
            archive_stage: None,
            #[cfg(target_os = "linux")]
            handoff: None,
        },
    )?;
    submit(
        &config,
        &source,
        job,
        CONTINUATION,
        10 + (prepared.bytes() / (32 << 20)).min(110),
    )
}

/// A different native client cannot resume the other client's journal. Launch
/// with an empty composer and a pinned request. Only the normal guarded input
/// path may then deliver the reference to the original conversation.
fn study(config: &Config, source: &Value, job: &mut Value, recorded_home: &str) -> Result<Value> {
    let name = string(source, "name");
    let folder = string(source, "launch_dir");
    if !Path::new(folder).is_dir() || processes::any_live(source, None) {
        return Err(
            "Check the original working folder and background jobs before switching.".into(),
        );
    }
    let agent = string(&job["switch"], "agent").to_owned();
    let account = string(&job["switch"], "account").to_owned();
    let launch = uuid::Uuid::new_v4().to_string();
    let mut tag = switch::visible_tag(source).to_owned();
    let project = crate::cli::launch_project(folder, None);
    let mut target = format!("{agent}/{project}/{tag}");
    if storage::label_taken(&target) || live()?.contains_key(&target) {
        tag = format!("continue-{}", &launch[..12]);
        target = format!("{agent}/{project}/{tag}");
    }
    let placement = crate::swarm::SwitchProject::capture(config, name, &target, source, false);
    if placement.project_id() != job["switch"]["project"] {
        return Err("Project changed before automatic Switch".into());
    }
    let reference = crate::session_reference::from_record(config, source)
        .map_err(|e| e.message)?
        .0
        .uri();
    let action = if source["agent"] == agent {
        format!("Continue on a different {agent} account")
    } else {
        format!("Agent change from {} to {agent}", string(source, "agent"))
    };
    let text = format!("[HGS automatic recovery] {action} after a confirmed usage limit. Continue the unfinished work in this folder. Run hgs guide first. Read the original conversation with hgs inspect '{reference}'. Verify the current state and any uncertain operations before acting. Do not replay commands or assume outstanding approvals. The original stays open.");
    let plan = &mut job["switch"];
    plan["launch"] = json!(launch);
    plan["name"] = json!(target);
    plan["folder"] = json!(folder);
    plan["home"] = json!(recorded_home);
    persist(name, job)?;
    let mut command =
        std::process::Command::new(crate::self_exec::current().map_err(|e| e.to_string())?);
    command
        .args([
            agent.as_str(),
            folder,
            "--new",
            "--launch-id",
            &launch,
            "-n",
            &tag,
            "--account",
            &account,
            "-d",
        ])
        .env(crate::swarm::SWITCH_PROJECT_ENV, placement.encode());
    verify_source(&read(name)?, job)?;
    verify_destination(config, job)?;
    let (status, stdout, _) = crate::platform::run_bounded(
        &mut command,
        [16384, 16384],
        Instant::now() + Duration::from_secs(30),
        &|| false,
    )
    .map_err(|_| format!("Launch unconfirmed for {target}. Check Sessions."))?;
    let expected = format!("hgs: started {target}");
    if !status.success()
        || !String::from_utf8_lossy(&stdout)
            .lines()
            .any(|line| line == expected)
    {
        return Err(format!(
            "Could not confirm {target}. Check Sessions and Terminal."
        ));
    }
    let until = Instant::now() + Duration::from_secs(12);
    loop {
        if let Ok(record) = read(&target) {
            if record["launch_id"] != launch
                || record["agent"] != agent
                || record["account_id"] != account
            {
                return Err("Unexpected agent or launch identity. Check Sessions.".into());
            }
            if !string(&record, "run_id").is_empty() && !string(&record, "session_id").is_empty() {
                job["switch"]["run"] = record["run_id"].clone();
                job["switch"]["session"] = record["session_id"].clone();
                persist(name, job)?;
                break;
            }
        }
        if Instant::now() >= until {
            return Err(format!("No verified launch for {target}. Check Sessions."));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    submit(config, source, job, &text, 25)
}

fn persist(name: &str, job: &Value) -> Result<()> {
    let _guard = lock(None)?;
    let current = read(name)?;
    let saved = load_job(&owner(&current));
    if saved["id"] != job["id"]
        || saved["request_id"] != job["request_id"]
        || saved["state"] != "dispatching"
    {
        return Err("Automatic Switch was cancelled".into());
    }
    save_job(job, &owner(&current))
}

fn submit(
    config: &Config,
    source: &Value,
    job: &mut Value,
    text: &str,
    seconds_to_wait: u64,
) -> Result<Value> {
    let target = string(&job["switch"], "name").to_owned();
    let until = Instant::now() + Duration::from_secs(seconds_to_wait);
    let record = loop {
        if let Ok(record) = read(&target) {
            if fresh_target(&record, job)
                && input::checked_input(
                    &target,
                    string(&job["switch"], "run"),
                    string(&record, "conversation_id"),
                    input::InputAdmission::Working,
                )
                .is_ok()
                && input::checked_terminal(&record, true).is_ok()
            {
                break record;
            }
            if !record["exited_at"].is_null() || seconds(&record, "recovery_user_at") > 0.0 {
                return Err("Switched session stopped or received input".into());
            }
        }
        if Instant::now() >= until {
            return Err(format!(
                "Startup unconfirmed for {target}. Original kept. Check Terminal."
            ));
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    if crate::swarm::account_project(config, source)? != job["switch"]["project"]
        || crate::swarm::account_project(config, &record)? != job["switch"]["project"]
    {
        return Err("Project changed during automatic Switch".into());
    }
    job["target_conversation"] = json!(string(&record, "conversation_id"));
    let plan = &job["switch"];
    let path = cursor_path(string(plan, "run"));
    let mut route = json!({"anchor":plan["anchor"],"project":plan["project"],"index":plan["index"],
        "signature":plan["signature"],"key":plan["key"],"agent":plan["agent"],"run":plan["run"],
        "submitted":false});
    // A crash or uncertain send must not arm a later transfer from an
    // unconfirmed destination. The source dispatch itself is never replayed.
    atomic(&path, &route.to_string())?;
    let payload = json!({"request_id":job["request_id"],"text":text,
        "expected_run_id":plan["run"],"expected_conversation_id":string(&record,"conversation_id")});
    let receipt = input::submit_switched(&target, payload.to_string().as_bytes(), job)?;
    route["submitted"] = json!(true);
    atomic(&path, &route.to_string())?;
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_current_native_main_turn_limit_can_move_between_agents() {
        let mut s = json!({"agent":"claude", "provider_error":{
            "type":"StopFailure", "source":"provider_hook", "agent_id":"",
            "error_kind":"session_limit", "detail":"You've hit your session limit", "at":now()-1.0,
            "retry_not_before":now()+3600.0}});
        assert!(window(&s).is_some());
        s["provider_error"]["agent_id"] = json!("child");
        assert!(window(&s).is_none());
        s["provider_error"]["agent_id"] = json!("");
        s["provider_error"]["source"] = json!("terminal");
        assert!(window(&s).is_none());
        s["provider_error"]["source"] = json!("provider_hook");
        s["provider_error"]["retry_not_before"] = json!(now() - 0.5);
        assert!(window(&s).is_none());
        s["provider_error"]["retry_not_before"] = json!(now() + 3600.0);
        s["provider_error"]["error_kind"] = json!("quota");
        s["provider_error"]["detail"] = json!("Monthly billing quota exhausted");
        assert!(window(&s).is_none());
        s["agent"] = json!("kimi");
        assert!(window(&s).is_none());
        s["provider_error"]["error_kind"] = json!("rate_limit");
        s["provider_error"]["detail"] = json!("429 You've reached your 5-hour usage limit. Your quota will reset when the current 5-hour window ends.");
        s["provider_error"]["retry_not_before"] = Value::Null;
        assert_eq!(window(&s), Some(None));
    }

    #[test]
    fn concurrent_limits_defer_unattempted_switches_and_cancel_on_policy_change() {
        let mut p = Policy::default();
        let mut job = json!({"state":"waiting","class":"session_limit"});
        let plan = json!({"order":policy_order(&p),"account":"next"});
        assert!(!reserve(&mut job, &plan, &p, true));
        assert_eq!(job["pending_switch"], plan);
        let mut stale = job.clone();
        assert!(reserve(&mut job, &plan, &p, false));
        assert!(job["pending_switch"].is_null());
        assert_eq!(job["switch"], plan);
        p.revision += 1;
        assert!(!reserve(&mut stale, &plan, &p, false));
        assert!(stale["switch"].is_null());
    }
}
