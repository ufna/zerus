use super::*;
use crate::providers::launch as options;
use zerus_client_core::{
    launch::{self, Launch},
    ComputerId,
};
pub(super) fn worktree(plan: &Plan) -> Vec<String> {
    let p = &plan.placement;
    [
        "worktrees",
        "create",
        "--path",
        &p.source,
        "--branch",
        &p.branch,
        "--destination",
        &p.destination,
        "--base",
        &plan.base_commit,
        "--json",
    ]
    .map(str::to_owned)
    .into()
}
pub(super) fn launch(plan: &Plan, tree: &Worktree) -> Result<Vec<String>> {
    let mut args = launch::launch_invocation(
        &ComputerId::local(),
        &Launch {
            agent: plan.agent.clone(),
            target: tree.path.clone(),
            name: if plan.session_name.is_empty() {
                // A saved pre-upgrade original keeps its exact launch arguments.
                format!("team-{}", plan.launch_id)
            } else {
                plan.session_name.clone()
            },
            account: plan.account.clone(),
            launch_id: plan.launch_id.clone(),
            model: plan.model.clone(),
            effort: plan.effort.clone(),
            agent_options: Default::default(),
        },
        &plan.machine,
    )
    .args;
    if plan.agent == "opencode" {
        return Ok(args);
    }
    let mut native = Vec::new();
    if !plan.model.is_empty() {
        native.extend(options::model(&plan.model));
    }
    if !plan.effort.is_empty() {
        // Teams accepts only the native effort dialects qualified for team plans.
        let codec = options::get(&plan.agent)
            .filter(|_| matches!(plan.agent.as_str(), "codex" | "claude"))
            .ok_or_else(|| invalid("This agent has no supported launch effort argument"))?;
        native.extend(codec.effort(&plan.effort));
    }
    if plan.agent == "dsh" && !native.is_empty() {
        return Err(invalid("DeepSeek model is managed in its native account"));
    }
    if !native.is_empty() {
        args.push("--".into());
        args.extend(native);
    }
    Ok(args)
}
pub(super) fn usage(data: &Value, agent: &str, id: &str) -> Result<AccountUsage> {
    let usage = crate::accounts::priority::usage(data, agent, id).map_err(invalid)?;
    Ok(AccountUsage {
        id: id.into(),
        agent: agent.into(),
        signed_in: usage.signed_in,
        windows: usage
            .windows
            .into_iter()
            .map(|w| zerus_team_plan::accounts::UsageWindow {
                used_percent: w.used_percent,
                resets_at: w.resets_at,
            })
            .collect(),
    })
}
