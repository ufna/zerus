use super::*;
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
        },
        &plan.machine,
    )
    .args;
    if plan.agent == "opencode" {
        return Ok(args);
    }
    let mut native = Vec::new();
    if !plan.model.is_empty() {
        native.extend(["--model".into(), plan.model.clone()]);
    }
    if !plan.effort.is_empty() {
        match plan.agent.as_str() {
            "codex" => native.extend([
                "-c".into(),
                format!("model_reasoning_effort={}", json!(plan.effort)),
            ]),
            "claude" => native.extend(["--effort".into(), plan.effort.clone()]),
            _ => {
                return Err(invalid(
                    "This agent has no supported launch effort argument",
                ))
            }
        }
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
    crate::accounts::priority::usage(data, agent, id).map_err(invalid)
}
