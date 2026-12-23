//! One forward-only Codex Keep Switch for a fresh native limit. The durable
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

fn eligible(s: &Value, p: &Policy) -> bool {
    let at = seconds(&s["provider_error"], "at");
    s["agent"] == "codex"
        && s["phase"] == "error"
        && s["process_state"] == "running"
        && enabled(p, "session_limit")
        && p.priority_since > 0.0
        && at > p.enabled_at.max(p.priority_since)
        && at
            > seconds(s, "recovery_user_at")
                .max(seconds(s, "recovery_cancel_at"))
                .max(seconds(s, "recovery_success_at"))
        && !string(s, "conversation_id").is_empty()
        && !keep_warm::ping_was_last_prompt(s)
        && session_limits::codex_reset(&s["provider_error"]).is_some_and(|reset| reset > now())
        && p.account_priority
            .global
            .values()
            .chain(
                p.account_priority
                    .projects
                    .values()
                    .flat_map(|m| m.values()),
            )
            .any(|chain| chain.switch_on_limit)
}

fn current_id(s: &Value) -> &str {
    match string(s, "account_id") {
        "" => "native-codex",
        id => id,
    }
}

/// Catalog I/O and project lookup stay outside Root. Only a new failure can
/// move to another account. A waiting episode keeps its original schedule.
pub(super) fn plan(s: &Value, p: &Policy) -> Option<Value> {
    if s["agent"] != "codex"
        || s["phase"] != "error"
        || p.account_priority.is_empty()
        || seconds(&s["provider_error"], "at") <= p.priority_since
    {
        return None;
    }
    let reset = session_limits::codex_reset(&s["provider_error"])?;
    if reset <= now() {
        return None;
    }
    let previous = load_job(&owner(s));
    if same_failure(&previous, s) {
        return (eligible(s, p)
            && previous["state"] == "waiting"
            && previous["pending_switch"]["order"] == json!(policy_order(p)))
        .then(|| previous["pending_switch"].clone());
    }
    let config = Config::load().ok()?;
    let source_key = accounts::priority::current_key(&config, current_id(s))?;
    if reset > account_reset(&source_key) {
        atomic(&reset_path(&source_key), &reset.to_string()).ok()?;
    }
    if !eligible(s, p) {
        return None;
    }
    let project = crate::swarm::account_project(&config, s).ok()?;
    let chain = p
        .account_priority
        .chain(&project, "codex")
        .filter(|c| c.switch_on_limit)?;
    let (target, key) = accounts::priority::next(&config, "codex", chain, current_id(s)).ok()??;
    Some(
        json!({"account":target,"key":key,"source_key":source_key,"project":project,"order":policy_order(p)}),
    )
}

pub(super) fn reserve(job: &mut Value, plan: &Value, p: &Policy, occupied: bool) -> bool {
    if job["state"] != "waiting"
        || job["class"] != "session_limit"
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
    if accounts::priority::current_key(&config, current_id(&s)).as_deref()
        != job["switch"]["source_key"].as_str()
    {
        return Err("Source account changed during automatic Switch".into());
    }
    input::checked_terminal(record, true)?;
    Ok(())
}

fn verify_destination(config: &Config, job: &Value) -> Result<()> {
    let plan = &job["switch"];
    let account = string(plan, "account");
    let (home, _) = accounts::launch_home(config, account, "codex").map_err(|e| e.message)?;
    if let Some(reason) = accounts::budget::hold(
        &json!({"agent":"codex","account_id":account,"agent_home":home}),
        now(),
    ) {
        return Err(reason);
    }
    accounts::priority::verify(config, account, string(plan, "key"))
}

fn fresh_target(record: &Value, job: &Value) -> bool {
    let plan = &job["switch"];
    record["session_id"] == plan["session"]
        && record["run_id"] == plan["run"]
        && record["name"] == plan["name"]
        && record["agent"] == "codex"
        && record["account_id"] == plan["account"]
        && record["fork_parent_id"] == plan["parent"]
        && record["fork_source_name"] == job["name"]
        && string(record, "agent_home") == string(plan, "home")
        && record["pending_settings"].is_null()
        && !codex_tasks::multiple(record)
        && !pause_active(record)
        && !terminating::pending(record)
        && seconds(record, "recovery_user_at") == 0.0
        && seconds(record, "recovery_cancel_at") == 0.0
        && seconds(record, "input_pending_at") == 0.0
        && !telemetry::work_remains(record)
        && (resume_input::fork_pending(record) && input::first_message_candidate(record)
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
        accounts::launch_home(&config, &account_id, "codex").map_err(|e| e.message)?;
    let account = fork::Account {
        id: account_id,
        recorded_home,
    };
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
    {
        let _guard = lock(None)?;
        let current = read(name)?;
        let saved = load_job(&owner(&current));
        if saved["id"] != job["id"]
            || saved["request_id"] != job["request_id"]
            || saved["state"] != "dispatching"
        {
            return Err("Automatic Switch was cancelled".into());
        }
        // Persist the allocation before publication so a restart can only
        // report uncertainty for this exact destination.
        save_job(job, &owner(&current))?;
    }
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
            archive_stage: None,
            #[cfg(target_os = "linux")]
            handoff: None,
        },
    )?;
    // Use the ordinary first-message proof on every platform, including a
    // Codex fork that defers SessionStart until it receives its first turn.
    let until = Instant::now() + Duration::from_secs(10 + (prepared.bytes() / (32 << 20)).min(110));
    let record = loop {
        if let Ok(record) = read(&target) {
            if fresh_target(&record, job)
                && input::checked_input(
                    &target,
                    allocation.run(),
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
    if crate::swarm::account_project(&config, &source)? != job["switch"]["project"] {
        return Err("Project changed during automatic Switch".into());
    }
    job["target_conversation"] = json!(string(&record, "conversation_id"));
    let payload = json!({"request_id":job["request_id"],"text":CONTINUATION,
        "expected_run_id":allocation.run(),"expected_conversation_id":string(&record,"conversation_id")});
    input::submit_switched(&target, payload.to_string().as_bytes(), job)
}

#[cfg(test)]
mod tests {
    use super::*;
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
