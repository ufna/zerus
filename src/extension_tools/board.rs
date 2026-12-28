//! Host-owned provider boards. Never synthesize a receipt or retry a mutation.
mod engine;
mod replica;
use super::{
    delivery::{hex, issue, Result},
    desktop, input, publish,
};
use serde_json::{json, Value};
use std::ffi::OsString;
use zerus_extension_contract::board::{
    jobs::RECIPE, uuid, Action, Request, MAX_BYTES as MAX, PAGE_SIZE,
};

const HELP: &str = "hgs extension board --describe | [--check] FILE | [--remote ALIAS] [--replica NAME] - | --offline NAME [BEFORE]\nRead one board request. Writes need current revisions and a fresh requestId. Never replay an unknown result.";

// A reply can be lost after a commit. Emit only validated recovery IDs,
// never a copy of the input or diagnostics from the peer.
pub(super) fn recovery(code: &str, envelope: &Value) -> Value {
    let parsed = envelope["text"]
        .as_str()
        .and_then(|s| Request::parse(s).ok());
    let hint = match parsed.as_ref().map(|r| r.action) {
        Some(Action::Job) => "Never replay. Read action jobs for this task with job.op status and job.id equal to jobId. Compare receipts by requestId.",
        Some(Action::Protect) => "Never replay. Check Board access in the local desktop as owner. If protection succeeded, revoke the lost lead credential and issue a new one. Its token cannot be recovered.",
        Some(Action::Grant) => "Never replay. Read receipt by requestId as lead or owner. If the grant committed, revoke the lost memberId before issuing another credential.",
        Some(Action::Plan | Action::Journal | Action::List | Action::History | Action::Events | Action::Sync | Action::Watch | Action::Receipt | Action::Members | Action::Jobs) =>
            "The board read was not confirmed. Check access and resume from the last confirmed cursor.",
        _ => "Never replay an uncertain write. Read receipt by requestId and compare the current task or membership.",
    };
    let mut error = issue(code, hint);
    if let Some(req) = parsed {
        if let Some(id) = req.request_id {
            error["requestId"] = json!(id);
            if let Some(job) = req.job {
                error["jobId"] = json!(job["id"].as_str().unwrap_or(&id));
            }
        }
    }
    error
}

fn describe() -> Value {
    let example = json!({"api":"board.tasks/1","id":"ember.board","digest":"2b3efeb3cb486b3da0cf8ea8dcfcdce630a6acac7ebc832ea3b762de7362dd9c","packageRevision":2,"action":"list"});
    let mut create = example.clone();
    let mut receipt = example.clone();
    let request_id = "2b030000-1111-4444-aaaa-000000000001";
    create["action"] = json!("create");
    create["requestId"] = json!(request_id);
    create["revision"] = json!(0);
    create["task"] = json!("review-42");
    create["title"] = json!("Check the release notes");
    create["assignee"] = json!("Reviewer");
    receipt["action"] = json!("receipt");
    receipt["requestId"] = json!(request_id);
    json!({
        "apiVersion":1,"workflowVersion":1, "command":["hgs","extension","board","-"],"maxBytes":MAX,"pageSize":PAGE_SIZE,
        "check":["hgs","extension","board","--check","-"],
        "errors":{
            "invalid":"Correct path and check again. Unknown and duplicate fields are rejected.",
            "input":"Supply one bounded UTF-8 request.",
            "stale":"Read installed and list. Re-evaluate the intended change against both revisions.",
            "busy":"The store is in use. No write started. Refresh and review the current revisions.",
            "conflict":"Check the current task, binding, transition and request receipt.",
            "permissions":"Check the enabled package, its board grants and safety status.",
            "unknown":"Never replay. Read receipt by requestId for task and membership decisions. For a build read jobs with op status. If the first lead token was lost, use Board access in the local desktop.",
            "storage":"Check the local package store and board database. Treat writes as unknown."
        },
        "apis":{"board.tasks/1":"Local workspace. Omit binding.",
                "board.assigned/1":"Include binding with exact machine and conversation UUIDs on every operation. Creation links the task. This label does not prove session existence or assign an agent."},
        "required":["api","id","digest","packageRevision","action"],
        "pins":"From hgs extension installed use an enabled package id and digest and the top-level revision as packageRevision.",
        "reads":{"list":"Newest created first. Optional cursor from next.",
            "history":"Specify task. Newest event first. Optional cursor from next.",
            "watch":"Specify revision. Returns changed.",
            "events":"Specify after (initially 0). Ascending page. Continue with next or resume at revision when drained.",
            "receipt":"Specify requestId for task and membership decisions. A credential token is never returned again."},
        "writes":{"required":["task","revision","requestId"],
            "revision":"Use the board revision from list. Task and membership decisions increment it once. Builds have a separate job revision.",
            "requestId":"A fresh canonical lowercase UUID. Never retry an unknown write. Look up receipt and inspect current state.",
            "create":["title","assignee"],"start":[],"submit":["note"],"return":["note"],"reassign":["assignee"],"accept":[]},
        "limits":{"task":"^[a-z0-9][a-z0-9_-]{0,63}$","title":160,"assignee":60,"note":500,
            "text":"Trimmed nonempty text. Only notes may contain line breaks."},
        "workflow":"create → todo, start → working (new attempt), submit → review, return → todo, accept → next stage or accepted (final). Reassign unfinished tasks to a different label and reset to todo.",
        "teamEngine":engine::describe(),
        "packageWorkflow":{"api":"board.workflow/1","starter":["hgs","extension","create","ember.workflow","workflow"],
            "create":"If list supplies workflow, set stages to exactly workflow.stages[].id in order. Never supply the policy, round or escalated.",
            "row":"Use each task's pinned workflow after upgrades. Return goes to onReturn and increments round. At maxRounds the task remains in review with escalated=true. Only reassignment restarts it at stage 1, round 1. Attempts remain monotonic.",
            "receipt":"stage and round identify the decision. nextStage, nextRound and escalated describe the outcome."},
        "authority":"Local labels carry no rights. Protect the board to require per-installation role credentials on every CLI request. Only the local application has an owner entry. Links never grant write access to native Tasks.",
        "roles":{"protect":"Workspace only. With revision and requestId, no task. Returns a lead credential once. The trusted local desktop remains owner. The reply epoch identifies the actor before protection. Read list with the new token for its epoch.",
        "grant":"Owner or lead. Specify revision, requestId and role lead or member. Protect and grant return credential.token ONCE. Never log or put this secret in argv. Use private stdin.",
        "members":"List active IDs and roles, without credentials.","revoke":"Owner or another lead. Specify revision, requestId and memberId.",
        "token":"A protected board requires token on every CLI call. Members read the board, start and submit only their assignments. Leads have review and administration rights. Submitters cannot accept or return their own report."},
        "stages":{"create":"Optional stages array of 1–12 distinct names of up to 60 characters each. Use memberId for a member assignment; reassign without it releases the assignment.",
        "decisions":"Specify current stage (starts at 1) and attempt (starts at 0) on every existing staged or protected task write. Acceptance advances to the next stage or final acceptance."},
        "links":{"create":"Optional link with machine UUID, project key and task UUID. The person selects a native task, no assignment or command is implied.","link":"Attach or replace link on an unfinished task.","unlink":"Disconnect it."},
        "scheduler":{"describe":["hgs","extension","runner","--describe"],"job":"Specific job command plus task, revision, requestId, stage and attempt.","jobs":"Read job by id (op=status) or most recent (op=latest) with task."},
        "remote":{"args":["--remote","ALIAS","-"],"scope":"Configured SSH peer and explicit board token. Use protected board credentials on stdin only. Never replay a write after losing a response."},
        "sync":{"start":{"action":"sync","after":0},"resume":"Merge resume.epoch and resume.after from each successful response. Each page contains ordered events plus latest affected tasks. Reject epoch changes and refresh the package pins after an update.",
        "replica":"Optional --replica NAME with action sync and after 0. Persist bounded pages and cursor atomically on this computer. Use a new name after a change of identity. No credentials persisted. Read the cache with --offline NAME [BEFORE]. The local copy remains after revocation."},
        "example":example,"examples":{"create":create,"receipt":receipt,
            "receiptEvent":{"action":"create","task":"review-42","requestId":request_id,"revision":1,"attempt":0,"assignee":"Reviewer"},
            "replace":"Example pins and UUIDs are placeholders. Use installed, list and a fresh requestId for every new decision."}
    })
}

// Gate the same typed operations before offline validation, SSH forwarding
// and direct desktop dispatch. Older peers can still decode engine writes.
fn request(text: &str) -> Result<Request> {
    let request = Request::parse(text).map_err(|why| {
        let mut failure = issue("invalid", why.hint);
        failure["path"] = json!(why.path);
        failure
    })?;
    if request.action == Action::Engine {
        let mut refusal = issue(
            "permissions",
            "The legacy planner is read-only. Read plan, journal or receipt for existing work.",
        );
        refusal["path"] = json!("$.action");
        return Err(refusal);
    }
    Ok(request)
}

pub(super) fn run(args: &[OsString]) -> Result<String> {
    let bad = || issue("usage", HELP);
    if let [flag, name, rest @ ..] = args {
        if flag == "--offline" {
            return replica::offline(
                name.to_str().ok_or_else(bad)?,
                match rest {
                    [] => None,
                    [before] => Some(
                        before
                            .to_str()
                            .and_then(|s| s.parse::<i64>().ok())
                            .filter(|n| *n > 0)
                            .ok_or_else(bad)?,
                    ),
                    _ => return Err(bad()),
                },
            );
        }
    }
    let (remote, args) = match args {
        [flag, alias, rest @ ..] if flag == "--remote" => {
            (Some(alias.to_str().ok_or_else(bad)?), rest)
        }
        _ => (None, args),
    };
    let (replica, args) = match args {
        [flag, name, rest @ ..] if flag == "--replica" => {
            (Some(name.to_str().ok_or_else(bad)?), rest)
        }
        _ => (None, args),
    };
    if (remote.is_some() || replica.is_some()) && !matches!(args,[path] if path=="-") {
        return Err(bad());
    }
    let (path, check) = match args {
        [one] if one == "--describe" => return Ok(describe().to_string()),
        [one] if one == "--help" || one == "-h" => return Ok(HELP.into()),
        [one] if one != "--check" => (one, false),
        [flag, path] if flag == "--check" || (flag == "--peer-v1" && path == "-") => (path, true),
        _ => return Err(issue("usage", HELP)),
    };
    if matches!(args,[flag,stdin] if flag=="--peer-v1"&&stdin=="-") {
        // The peer uses a successful transport envelope even for a rejected
        // request. No stderr or untrusted SSH diagnostics become agent output.
        let result = peer();
        return Ok(match result {
            Ok(v) => json!({"version":1,"response":v}),
            Err(e) => json!({"version":1,"refused":e["error"]}),
        }
        .to_string());
    }
    let text = if path == "-" {
        input::read(std::io::stdin().lock(), MAX).ok()
    } else {
        publish::local(path, false)
            .ok()
            .and_then(|p| publish::read_bounded(&p, MAX))
    }
    .ok_or_else(|| {
        issue(
            "input",
            "Supply one UTF-8 request on stdin or in a regular local file (8 KiB maximum).",
        )
    })?;
    let request = request(&text)?;
    if check {
        return Ok(
            json!({"apiVersion":1,"valid":true,"checked":"syntax","action":request.action,
            "api":request.api,"applied":false})
            .to_string(),
        );
    }
    if let Some(name) = replica {
        return replica::sync(name, &text, &request, remote).map(|v| v.to_string());
    }
    send_to(&text, remote).map(|r| r.to_string())
}

fn peer() -> Result<Value> {
    let text = input::read(std::io::stdin().lock(), MAX).map_err(|_| issue("invalid", HELP))?;
    let request = request(&text)?;
    if request.token.is_none() {
        return Err(issue(
            "permissions",
            "A remote board requires a credential.",
        ));
    }
    desktop::dispatch(json!({"action":"board","text":text}))
}

pub(super) fn send_to(text: &str, remote: Option<&str>) -> Result<Value> {
    let request = request(text)?;
    let envelope = json!({"action":"board","text":text});
    let Some(alias) = remote else {
        return desktop::dispatch(envelope);
    };
    if request.token.is_none() {
        return Err(issue(
            "permissions",
            "Use a token for the selected protected remote board.",
        ));
    }
    if alias.is_empty()
        || alias.len() > 128
        || !alias
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        || alias.starts_with('-')
    {
        return Err(issue("invalid", "Select a configured SSH alias."));
    }
    let config = crate::config::Config::load()
        .map_err(|_| issue("storage", "Could not read the configured peers."))?;
    if config.is_self(alias) || !config.peers.iter().any(|peer| peer == alias) {
        return Err(issue(
            "permissions",
            "Select an enabled, configured remote computer.",
        ));
    }
    let raw: Value = serde_json::from_str(text).map_err(|_| issue("invalid", HELP))?;
    let unknown = || recovery("unknown", &envelope);
    let words = ["extension", "board", "--peer-v1", "-"].map(str::to_owned);
    let packet =
        crate::swarm::remote_hgs_input(&config, alias, &words, &raw).map_err(|_| unknown())?;
    if packet["version"] != 1 {
        return Err(unknown());
    }
    if let Some(err) = packet["refused"].as_str() {
        return match err{
            "storage" => Err(recovery(err, &envelope)),
            "permissions"|"invalid"|"conflict"|"busy"|"stale"|"limit" =>
                Err(issue(err,"Review the remote package, role, board pins and task status. Never replay an uncertain write.")),
            _=>Err(unknown())
        };
    }
    let result = &packet["response"];
    if result["apiVersion"] != 1
        || result["protected"] != true
        || result.to_string().len() > 256 * 1024
        || !confirms(&envelope, result)
    {
        return Err(unknown());
    }
    Ok(result.clone())
}

fn digest(value: &Value) -> bool {
    value.as_str().is_some_and(|s| hex(s, 64))
}

fn workflow(value: &Value) -> bool {
    serde_json::from_value::<zerus_extension_contract::Workflow>(value.clone())
        .is_ok_and(|w| w.validate().is_ok() && json!(w) == *value)
}

fn valid_transition(event: &Value) -> bool {
    if ["round", "nextRound", "nextStage", "escalated"]
        .iter()
        .all(|k| event.get(k).is_none())
    {
        return true;
    }
    let (Some(a @ 1..=12), Some(b @ 1..=12), Some(r @ 1..=8), Some(n @ 1..=8), Some(escalated)) = (
        event["stage"].as_u64(),
        event["nextStage"].as_u64(),
        event["round"].as_u64(),
        event["nextRound"].as_u64(),
        event["escalated"].as_bool(),
    ) else {
        return false;
    };
    match event["action"].as_str() {
        Some("return") if escalated => a == b && r == n,
        Some("return") => b <= a && n == r + 1,
        Some("reassign") => !escalated && ((b == 1 && n == 1) || (a == b && r == n)),
        Some("accept") => !escalated && r == n && (a == b || b == a + 1),
        Some("create") => !escalated && a == 1 && b == 1 && r == 1 && n == 1,
        Some("link" | "unlink") => a == b && r == n,
        Some("start" | "submit") => !escalated && a == b && r == n,
        _ => false,
    }
}

fn principal(req: &Value, reply: &Value) -> bool {
    if req.get("token").is_some() {
        return reply["protected"] == true
            && reply["actor"].as_str().is_some_and(uuid)
            && matches!(reply["role"].as_str(), Some("lead" | "member"))
            && digest(&reply["epoch"]);
    }
    // The local CLI has no owner entry point. The original, unprotected
    // protocol omits all four fields. Protect describes its initiating actor.
    if req["action"] == "protect" {
        return reply["protected"] == true
            && reply["actor"] == "local"
            && reply["role"] == "local"
            && digest(&reply["epoch"]);
    }
    reply.get("protected").is_none_or(|v| v == false)
        && reply.get("actor").is_none_or(|v| v == "local")
        && reply.get("role").is_none_or(|v| v == "local")
        && reply.get("epoch").is_none_or(digest)
}

fn confirms_task(req: &Value, reply: &Value) -> bool {
    let event = &reply["receipt"];
    let action = req["action"].as_str();
    if event.get("actor") != reply.get("actor")
        || event
            .get("memberId")
            .is_some_and(|id| !id.as_str().is_some_and(uuid))
        || (matches!(action, Some("create" | "reassign"))
            && req.get("memberId") != event.get("memberId"))
        || (matches!(action, Some("create" | "link" | "unlink"))
            && req.get("link") != event.get("link"))
        || (reply["role"] == "member"
            && (!matches!(action, Some("start" | "submit")) || event["memberId"] != reply["actor"]))
    {
        return false;
    }
    if action == Some("create") {
        return event["attempt"] == 0
            && (event["stage"] == 1
                || (event.get("stage").is_none()
                    && req.get("stages").is_none()
                    && reply.get("actor").is_none()))
            && event.get("stageName") == req["stages"].get(0);
    }
    // Acceptance records the reviewed stage even if the task has advanced.
    // A start increments the attempt. Other decisions keep the original pin.
    req.get("stage")
        .is_none_or(|stage| event["stage"] == *stage)
        && req["attempt"].as_u64().is_none_or(|n| {
            n.checked_add(u64::from(action == Some("start"))) == event["attempt"].as_u64()
        })
}

fn confirms_job(req: &Value, reply: &Value) -> bool {
    let cmd = &req["job"];
    let item = &reply["job"];
    if item.is_null() {
        return req["action"] == "jobs" && cmd["op"] == "latest" && reply.get("job").is_some();
    }
    let (Some(rev @ 1..=5), Some(receipts)) =
        (item["revision"].as_u64(), item["receipts"].as_array())
    else {
        return false;
    };
    let last = &item["receipts"][(rev - 1) as usize];
    let state = item["state"].as_str();
    let leased = matches!(state, Some("claimed" | "running" | "draining" | "unknown"));
    if receipts.len() as u64 != rev
        || receipts[0]["requestId"] != item["id"]
        || receipts[0]["state"] != "queued"
        || !receipts.iter().enumerate().all(|(i, r)| {
            r["revision"] == (i + 1) as u64
                && r["requestId"].as_str().is_some_and(uuid)
                && r["actor"]
                    .as_str()
                    .is_some_and(|s| matches!(s, "local" | "owner") || uuid(s))
        })
        || item["requestId"] != last["requestId"]
        || (if state == Some("unknown") {
            !matches!(
                last["state"].as_str(),
                Some("claimed" | "running" | "draining")
            )
        } else {
            item["state"] != last["state"]
        })
        || (!leased
            && !matches!(
                state,
                Some("queued" | "passed" | "failed" | "cancelled" | "abandoned")
            ))
        || item.get("leaseUntil").is_some() != leased
        || (leased && !item["leaseUntil"].is_u64())
        || item.get("digest").is_some() != (state == Some("passed"))
        || item.get("digest").is_some_and(|v| !digest(v))
        || item["task"] != req["task"]
        || item["recipe"] != RECIPE
        || !digest(&item["sha256"])
        || !["id", "sha256", "digest"]
            .iter()
            .all(|k| cmd.get(*k).is_none_or(|v| item[*k] == *v))
        || !["stage", "attempt"].iter().all(|k| {
            item[*k].as_u64().is_some_and(|v| v > 0) && req.get(*k).is_none_or(|v| item[*k] == *v)
        })
    {
        return false;
    }
    if req["action"] == "jobs" {
        return true;
    }
    if last["actor"] != reply["actor"]
        || item["requestId"] != req["requestId"]
        || reply["revision"] != req["revision"]
        || (cmd["op"] != "enqueue" && cmd["revision"].as_u64() != Some(rev - 1))
    {
        return false;
    }
    match (cmd["op"].as_str(), rev, state) {
        (Some("enqueue"), 1, Some("queued")) => item["id"] == req["requestId"],
        (Some("finish"), 4, Some("passed" | "failed")) => item["state"] == cmd["result"],
        (Some("claim"), 2, Some("claimed"))
        | (Some("admit"), 3, Some("running"))
        | (Some("cancel"), 2 | 3, Some("cancelled"))
        | (Some("cancel"), 4, Some("draining"))
        | (Some("drain"), 5, Some("cancelled"))
        | (Some("resolve"), 3..=5, Some("abandoned")) => true,
        _ => false,
    }
}

pub(super) fn confirms(request: &Value, response: &Value) -> bool {
    let Some(text) = request["text"].as_str() else {
        return false;
    };
    let Ok(req) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    if !principal(&req, response)
        || req.get("epoch").is_some_and(|e| response["epoch"] != *e)
        || response.get("token").is_some()
        || (response.get("credential").is_some()
            && !matches!(req["action"].as_str(), Some("protect" | "grant")))
        || response["kind"] != "zerus-board"
        || response.get("error").is_some()
        || ![
            "api",
            "id",
            "digest",
            "action",
            "packageRevision",
            "binding",
            "task",
            "requestId",
        ]
        .iter()
        .all(|k| req.get(*k) == response.get(*k))
    {
        return false;
    }
    let Some(rev) = response["revision"].as_u64().filter(|n| *n < 1 << 53) else {
        return false;
    };
    let next = response.get("next");
    let older =
        |n: u64| n > 0 && n <= rev && req["cursor"].as_u64().is_none_or(|cursor| n < cursor);
    let valid_receipt = |event: &Value| {
        valid_transition(event)
            && event["task"].as_str().is_some_and(|s| !s.is_empty())
            && matches!(
                event["action"].as_str(),
                Some(
                    "create"
                        | "start"
                        | "submit"
                        | "return"
                        | "accept"
                        | "reassign"
                        | "link"
                        | "unlink"
                )
            )
            && event["attempt"].as_u64().is_some_and(|n| n <= rev)
            && event["assignee"].as_str().is_some_and(|s| !s.is_empty())
            && event["requestId"]
                .as_str()
                .is_some_and(zerus_extension_contract::board::uuid)
    };
    match req["action"].as_str() {
        Some("plan" | "journal") => engine::confirms(&req, response, rev),
        Some("list") => response["tasks"].as_array().is_some_and(|p| {
            p.len() <= PAGE_SIZE
                && response.get("workflow").is_none_or(workflow)
                && next.is_none_or(|v| p.len() == PAGE_SIZE && v.as_u64().is_some_and(older))
                && p.iter().all(|t| {
                    t["task"].is_string()
                        && zerus_extension_contract::board::process::Process::from_task(t).is_ok()
                        && t["title"].is_string()
                        && t["assignee"].is_string()
                        && t["attempt"].is_u64()
                        && matches!(
                            t["status"].as_str(),
                            Some("todo" | "working" | "review" | "accepted")
                        )
                        && (req.get("binding").is_none() || t["binding"] == req["binding"])
                })
        }),
        Some("members") => response["members"].as_array().is_some_and(|m| {
            m.len() <= 128
                && m.iter().all(|v| {
                    v["memberId"]
                        .as_str()
                        .is_some_and(zerus_extension_contract::board::uuid)
                        && matches!(v["role"].as_str(), Some("lead" | "member"))
                        && v.get("token").is_none()
                })
        }),
        Some("grant" | "protect" | "revoke") => {
            let r = &response["receipt"];
            let credential = &response["credential"];
            req["revision"].as_u64().and_then(|n| n.checked_add(1)) == Some(rev)
                && r["revision"] == rev
                && r["action"] == req["action"]
                && r["actor"] == response["actor"]
                && (req["action"] == "protect" || response["role"] == "lead")
                && r["requestId"] == req["requestId"]
                && r["memberId"]
                    .as_str()
                    .is_some_and(zerus_extension_contract::board::uuid)
                && if req["action"] == "revoke" {
                    r["memberId"] == req["memberId"] && response.get("credential").is_none()
                } else {
                    r["memberId"] == credential["memberId"]
                        && credential["role"] == r["role"]
                        && credential["role"] == req["role"].as_str().unwrap_or("lead")
                        && digest(&credential["token"])
                }
        }
        Some("job" | "jobs") => confirms_job(&req, response),
        Some("history" | "events" | "sync") => response["events"].as_array().is_some_and(|p| {
            let history = req["action"] == "history";
            let mut last = if history {
                req["cursor"].as_u64().unwrap_or(rev + 1)
            } else {
                req["after"].as_u64().unwrap_or(0)
            };
            (req["action"] != "sync" || replica::valid(&req, response))
                && p.len() <= PAGE_SIZE
                && p.iter().all(|e| {
                    let Some(n) = e["revision"].as_u64() else {
                        return false;
                    };
                    let valid = valid_receipt(e)
                        && n > 0
                        && n <= rev
                        && if history {
                            n < last && e["task"] == req["task"]
                        } else {
                            n > last
                        };
                    last = n;
                    valid
                })
                && next.is_none_or(|v| p.len() == PAGE_SIZE && *v == last)
        }),
        Some("watch") => response["changed"] == json!(req["revision"].as_u64() != Some(rev)),
        Some("receipt") => {
            (valid_receipt(&response["receipt"])
                || (req["api"] == "board.tasks/1"
                    && response["protected"] == true
                    && zerus_extension_contract::board::engine::receipt(&response["receipt"]))
                || (matches!(
                    response["receipt"]["action"].as_str(),
                    Some("protect" | "grant" | "revoke")
                ) && response["receipt"]["memberId"]
                    .as_str()
                    .is_some_and(zerus_extension_contract::board::uuid)))
                && response["receipt"]["requestId"] == req["requestId"]
                && response["receipt"]["revision"]
                    .as_u64()
                    .is_some_and(|n| n > 0 && n <= rev)
        }
        Some(
            "create" | "start" | "submit" | "return" | "accept" | "reassign" | "link" | "unlink",
        ) => {
            confirms_task(&req, response)
                && ["note", "assignee"]
                    .iter()
                    .all(|k| req.get(*k).is_none_or(|v| response["receipt"][*k] == *v))
                && valid_receipt(&response["receipt"])
                && req["revision"].as_u64().and_then(|v| v.checked_add(1)) == Some(rev)
                && response["receipt"]["revision"] == rev
                && ["requestId", "task", "action"]
                    .iter()
                    .all(|k| response["receipt"][*k] == req[*k])
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ACTOR: &str = "64a16552-2381-47af-b4aa-7fc274150045";

    fn envelope(req: &Value) -> Value {
        Request::parse(&req.to_string()).unwrap();
        json!({"action":"board","text":req.to_string()})
    }

    fn reply(req: &Value) -> Value {
        let mut reply = json!({"apiVersion":1,"kind":"zerus-board"});
        for key in [
            "api",
            "id",
            "action",
            "packageRevision",
            "digest",
            "task",
            "requestId",
        ] {
            if let Some(v) = req.get(key) {
                reply[key] = v.clone();
            }
        }
        reply
    }

    #[test]
    fn sync_accepts_routing_only_with_consistent_closed_projections() {
        let package: Value = serde_json::from_str(include_str!(
            "../../crates/extension-contract/examples/workflow.json"
        ))
        .unwrap();
        let policy = package["contributes"][0]["workflow"].clone();
        let mut req = describe()["example"].clone();
        req["action"] = json!("sync");
        req["after"] = json!(0);
        let mut page = reply(&req);
        page["epoch"] = json!("a".repeat(64));
        page["revision"] = json!(7);
        page["resume"] = json!({"epoch":page["epoch"],"after":7});
        page["tasks"] = json!([{"workflow":policy,"task":"ship","stage":1,"stages":["implement","verify"],
            "round":2,"escalated":false,"title":"Ship","assignee":"Taylor","status":"todo","attempt":2}]);
        page["events"] = json!([{"task":"ship","stage":2,"stageName":"verify","round":1,"nextStage":1,"nextRound":2,
            "escalated":false,"revision":7,"requestId":ACTOR,"action":"return","assignee":"Taylor","attempt":2}]);
        let request = envelope(&req);
        assert!(confirms(&request, &page));
        let mut missing = page.clone();
        for field in ["workflow", "round", "escalated"] {
            missing["tasks"][0].as_object_mut().unwrap().remove(field);
        }
        assert!(!confirms(&request, &missing));
        for (path, bad) in [
            (
                "/tasks/0/workflow/stages/1",
                json!({"id":"verify","onReturn":"verify","token":"hidden"}),
            ),
            ("/tasks/0/workflow/stages/0/onReturn", json!("verify")),
            ("/tasks/0/workflow/api", json!("board.workflow/2")),
            ("/tasks/0/round", json!(3)),
            ("/tasks/0/stages/0", json!("another")),
            ("/tasks/0/escalated", json!(true)),
            ("/tasks/0/status", json!("accepted")),
            ("/events/0/nextStage", json!(2)),
            ("/events/0/nextStage", json!(3)),
            ("/events/0/nextRound", json!(1)),
            ("/events/0/escalated", json!(true)),
        ] {
            let mut changed = page.clone();
            *changed.pointer_mut(path).unwrap() = bad;
            assert!(!confirms(&request, &changed), "{path}");
        }
    }

    #[test]
    fn legacy_create_and_protected_receipts_match_the_reviewed_stage() {
        let mut request = describe()["examples"]["create"].clone();
        let mut old = reply(&request);
        old["revision"] = json!(1);
        old["receipt"] = describe()["examples"]["receiptEvent"].clone();
        assert!(confirms(&envelope(&request), &old));

        request["token"] = json!("a".repeat(64));
        request["memberId"] = json!(ACTOR);
        request["stages"] = json!(["Build", "Review"]);
        request["link"] = json!({"project":"fixture","machine":ACTOR,"task":ACTOR});
        assert!(!confirms(&envelope(&request), &old));
        let mut new = old;
        new["protected"] = json!(true);
        new["actor"] = json!("c4721c71-f000-4a43-8136-1715e51d1491");
        new["role"] = json!("lead");
        new["epoch"] = json!("b".repeat(64));
        new["receipt"]["actor"] = new["actor"].clone();
        new["receipt"]["memberId"] = json!(ACTOR);
        new["receipt"]["stage"] = json!(1);
        new["receipt"]["stageName"] = json!("Build");
        new["receipt"]["link"] = request["link"].clone();
        assert!(confirms(&envelope(&request), &new));
        for key in ["epoch", "role", "actor", "protected"] {
            let mut bad = new.clone();
            bad.as_object_mut().unwrap().remove(key);
            assert!(!confirms(&envelope(&request), &bad));
        }
        for key in ["memberId", "link", "stageName"] {
            let mut bad = new.clone();
            bad["receipt"].as_object_mut().unwrap().remove(key);
            assert!(!confirms(&envelope(&request), &bad));
        }
        for key in ["stages", "memberId", "link", "title", "assignee"] {
            request.as_object_mut().unwrap().remove(key);
        }
        for (verb, attempt) in [("accept", 1), ("start", 2)] {
            request["action"] = json!(verb);
            request["stage"] = json!(1);
            request["attempt"] = json!(1);
            request["revision"] = json!(3);
            new["action"] = json!(verb);
            new["revision"] = json!(4);
            new["receipt"]["action"] = json!(verb);
            new["receipt"]["attempt"] = json!(attempt);
            new["receipt"]["revision"] = json!(4);
            new["receipt"]["stage"] = json!(1);
            assert!(confirms(&envelope(&request), &new));
            new["receipt"]["stage"] = json!(2);
            assert!(!confirms(&envelope(&request), &new));
            new["receipt"]["stage"] = json!(1);
            new["receipt"]["attempt"] = json!(3);
            assert!(!confirms(&envelope(&request), &new));
        }
    }

    #[test]
    fn require_exact_build_and_result_receipts() {
        let mut req = describe()["example"].clone();
        req["action"] = json!("job");
        req["revision"] = json!(2);
        req["task"] = json!("release");
        req["stage"] = json!(1);
        req["attempt"] = json!(1);
        req["requestId"] = json!(ACTOR);
        req["job"] = json!({"op":"enqueue","recipe":RECIPE,"sha256":"a".repeat(64)});
        let mut got = reply(&req);
        got["revision"] = json!(2);
        got["actor"] = json!("local");
        got["job"] = json!({"task":"release","attempt":1,"stage":1,"recipe":RECIPE,"sha256":"a".repeat(64),
            "id":ACTOR,"requestId":ACTOR,"revision":1,"state":"queued",
            "receipts":[{"revision":1,"state":"queued","requestId":ACTOR,"actor":"local"}]});
        assert!(confirms(&envelope(&req), &got));
        for (key, bad) in [
            ("id", json!("bad")),
            ("sha256", json!("e".repeat(64))),
            ("state", json!("failed")),
            ("revision", json!(2)),
            ("attempt", json!(2)),
            ("receipts", json!([])),
        ] {
            let mut changed = got.clone();
            changed["job"][key] = bad;
            assert!(!confirms(&envelope(&req), &changed));
        }
        for (revision, state) in [(2, "claimed"), (3, "running"), (4, "passed")] {
            let id = json!(format!("00000000-1111-4444-aaaa-{revision:012}"));
            got["job"]["receipts"].as_array_mut().unwrap().push(json!({
                "revision":revision,"state":state,"actor":"local","requestId":id
            }));
            got["job"]["state"] = json!(state);
            got["job"]["revision"] = json!(revision);
            got["job"]["requestId"] = id.clone();
            got["requestId"] = id.clone();
            req["requestId"] = id;
        }
        req["job"] = json!({"op":"finish","id":ACTOR,"revision":3,"result":"passed","digest":"f".repeat(64)});
        got["job"]["digest"] = req["job"]["digest"].clone();
        assert!(confirms(&envelope(&req), &got));
        got["job"]["digest"] = json!("b".repeat(64));
        assert!(!confirms(&envelope(&req), &got));
    }
}
