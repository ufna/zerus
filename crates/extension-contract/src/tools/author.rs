//! Offline author commands shared by hgs and the standalone Cargo example.
use serde_json::{json, Value};
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::process::ExitCode;
use zerus_extension_contract::{
    requirements, slot_contracts, ActivityRules, Contribution, Engine, Error, Manifest, Preview,
    SlotRequirement, Widget, Workflow, ACTIVITY_KINDS, MAX_BYTES, MAX_CONTRIBUTIONS, MAX_ID_BYTES,
};

#[path = "author_api.rs"]
mod api;
#[path = "compose.rs"]
mod compose;

const USAGE: &str = "describe\n\
                     compose DRAFT\n\
                     draft FILE\n\
                     review [OLD] NEW\n\
                     init ID overview|background|inspector|teams|board|workflow\n\
                     preview FILE\n\
                     diff OLD NEW\n\
                     Use a publisher ID such as example.review and local JSON files.\n\
                     Use - for one input from stdin. Preview uses synthetic data only.";
const ID_HINT: &str = "Use a publisher and package such as example.review (up to 96 bytes). Each label starts with a lowercase ASCII letter and allows digits and internal hyphens, up to 40 bytes. The studio, zerus and review namespaces are reserved.";
const MINIMUM_HINT: &str =
    "List only slots needing an explicit floor, at most once in first-use order with minor 1 to 65535, or omit minimum.";
const WORKFLOW_HINT: &str =
    "Only board.tasks/1 accepts workflow. Set api to board.workflow/1 and maxRounds to 1–8. Give 1–12 stages unique id labels. Set each onReturn to its own or an earlier stage ID.";
const ENGINE_HINT: &str =
    "This legacy planner is read-only. Use a board or workflow for a new extension. Keep the original manifest to verify its digest.";
const WIDGET_HINT: &str =
    "Only activity.counts/1 takes widget. Supply title, distinct placements (inspector or tab) and 1–4 uniquely named views with 1–4 uniquely labelled rows each. Use 1–64 visible characters per text. In count and optional of use 1–8 distinct activity kinds. Include every count kind in of.";

type Result<T> = std::result::Result<T, Value>;

fn issue(code: &str, path: &str, hint: &str) -> Value {
    json!({"error":code, "path":path, "hint":hint})
}

fn usage() -> Value {
    issue("usage", "$", USAGE)
}

fn io_issue() -> Value {
    issue("io", "$", "Use a readable local file or - for stdin.")
}

fn id_issue() -> Value {
    issue("invalid", "$.id", ID_HINT)
}

fn malformed_workflow(item: &Value) -> bool {
    item.get("workflow").is_some_and(|value| {
        serde_json::from_value::<Workflow>(value.clone())
            .map_or(true, |workflow| json!(workflow) != *value)
    })
}

fn malformed_widget(item: &Value) -> bool {
    item.get("widget").is_some_and(|value| {
        serde_json::from_value::<Widget>(value.clone())
            .map_or(true, |widget| json!(widget) != *value)
    })
}

fn malformed_engine(item: &Value) -> bool {
    item.get("engine").is_some_and(|value| {
        serde_json::from_value::<Engine>(value.clone())
            .map_or(true, |engine| json!(engine) != *value)
    })
}

// Only known field names and decimal indices may enter a diagnostic path.
fn malformed_path(text: &str) -> Option<String> {
    let value = serde_json::from_str::<Value>(text).ok()?;
    let fields = value.as_object()?;
    for (field, correct) in [
        ("schema", value["schema"].is_u64()),
        ("id", value["id"].is_string()),
        ("version", value["version"].is_string()),
        ("requires", value["requires"].is_object()),
        (
            "requires.extensions",
            value["requires"]["extensions"].is_u64(),
        ),
        (
            "requires.features",
            value["requires"]["features"].is_array(),
        ),
        ("contributes", value["contributes"].is_array()),
        ("permissions", value["permissions"].is_array()),
    ] {
        if !correct {
            return Some(format!("$.{field}"));
        }
    }
    for (field, entries) in [
        ("permissions", &value["permissions"]),
        ("requires.features", &value["requires"]["features"]),
    ] {
        if let Some(i) = entries.as_array()?.iter().position(|v| !v.is_string()) {
            return Some(format!("$.{field}[{i}]"));
        }
    }
    if let Some(minimum) = value["requires"].get("minimum") {
        if !minimum.as_array().is_some_and(|rows| {
            rows.iter().all(|row| {
                row["slot"].is_string()
                    && row["minor"].as_u64().is_some_and(|n| n <= u16::MAX as u64)
            })
        }) {
            return Some("$.requires.minimum".into());
        }
    }
    for (i, item) in fields["contributes"]
        .as_array()?
        .iter()
        .enumerate()
        .take(MAX_CONTRIBUTIONS)
    {
        for field in ["id", "slot", "query", "scope"] {
            if !item[field].is_string() {
                return Some(format!("$.contributes[{i}].{field}"));
            }
        }
        if item.get("rules").is_some_and(|rules| {
            serde_json::from_value::<zerus_extension_contract::ActivityRules>(rules.clone())
                .is_err()
        }) {
            return Some(format!("$.contributes[{i}].rules"));
        }
        if malformed_workflow(item) {
            return Some(format!("$.contributes[{i}].workflow"));
        }
        if malformed_widget(item) {
            return Some(format!("$.contributes[{i}].widget"));
        }
        if malformed_engine(item) {
            return Some(format!("$.contributes[{i}].engine"));
        }
    }
    None
}

fn contribution_issue(items: &[Contribution]) -> Option<Value> {
    if items.is_empty() || items.len() > MAX_CONTRIBUTIONS {
        return Some(issue(
            if items.is_empty() { "invalid" } else { "limit" },
            "$.contributes",
            "Declare one to four contributions.",
        ));
    }
    for (index, item) in items.iter().enumerate() {
        let Err(reason) = requirements(&items[..=index]) else {
            continue;
        };
        let field = |key: &str, hint: &str| json!({"error":reason, "path":format!("$.contributes[{index}].{key}"), "hint":hint});
        if item.scope != "selection" {
            return Some(field("scope", "Set scope to selection."));
        }
        let Some(slot) = slot_contracts().iter().find(|row| row.slot == item.slot) else {
            return Some(field("slot", "Choose a slot from check --contracts."));
        };
        if !slot.queries.iter().any(|q| q.query == item.query)
            || items[..index].iter().any(|p| p.query == item.query)
        {
            return Some(field(
                "query",
                "Choose a query from check --contracts for this slot. Use each query only once.",
            ));
        }
        let mut probe = item.clone();
        probe.id = "example".into();
        if requirements(&[probe]).is_err() {
            if item.workflow.as_ref().is_some_and(|w| {
                item.query != zerus_extension_contract::board::WORKSPACE || w.validate().is_err()
            }) {
                return Some(field("workflow", WORKFLOW_HINT));
            }
            if item.engine.as_ref().is_some_and(|e| {
                item.workflow
                    .as_ref()
                    .is_none_or(|w| e.validate(w).is_err())
            }) {
                return Some(field("engine", ENGINE_HINT));
            }
            if item.widget.is_some() != (item.query == Widget::QUERY)
                || item.widget.as_ref().is_some_and(|w| w.validate().is_err())
            {
                let mut issue = field("widget", WIDGET_HINT);
                issue["allowedKinds"] = json!(ACTIVITY_KINDS);
                return Some(issue);
            }
            if item.query == "activity.groups/1"
                && item
                    .rules
                    .as_ref()
                    .is_some_and(|r| r.display == "percentage")
            {
                return Some(field("rules.groups", "For percentage on inspector 1.3, use two distinct groups. Put PostToolUse alone in one and PostToolUseFailure alone in the other."));
            }
            let mut issue = field("rules", "Only activity.groups/1 takes rules. For bars or counts, use 1 to 4 distinct groups with 1 to 8 kinds each. Use each kind only once. For percentage, group PostToolUse and PostToolUseFailure separately.");
            issue["allowedKinds"] = json!(ACTIVITY_KINDS);
            return Some(issue);
        }
        return Some(field("id", "Use a unique lowercase label of up to 40 bytes, starting with a letter, with digits and internal hyphens allowed."));
    }
    None
}

// The contract alone admits packages. On failure, point to a known field
// without emitting raw serde errors, OS messages or arbitrary input keys.
fn diagnose(text: &str, error: Error) -> Value {
    let manifest = match serde_json::from_str::<Manifest>(text) {
        Ok(value) => value,
        Err(err) => {
            let path = malformed_path(text);
            let path = path.as_deref().unwrap_or("$");
            let hint = if path.ends_with(".workflow") {
                WORKFLOW_HINT
            } else if path.ends_with(".widget") {
                WIDGET_HINT
            } else if path.ends_with(".engine") {
                ENGINE_HINT
            } else {
                "Check JSON syntax, field types, missing fields, duplicate keys and unknown fields."
            };
            let mut issue = issue("invalid", path, hint);
            issue["line"] = json!(err.line());
            issue["column"] = json!(err.column());
            return issue;
        }
    };
    let value = json!(manifest);
    if serde_json::from_str::<Value>(text).ok().as_ref() != Some(&value) {
        return issue(
            "invalid",
            "$",
            "Use JSON objects for the manifest, requirements, contributions, rules, groups, workflows, stages, engines, widgets, views and rows.",
        );
    }
    if value["schema"] != 1 {
        return issue("incompatible", "$.schema", "Use schema 1.");
    }
    if value["requires"]["extensions"] != 1 {
        return issue("incompatible", "$.requires.extensions", "Use extensions 1.");
    }
    if error == Error::Version {
        return issue(
            "version",
            "$.version",
            "Use three decimal numbers from 0 to 4294967295 without leading zeros, such as 1.0.0.",
        );
    }
    let items = manifest.contributions();
    if let Some(error) = contribution_issue(items) {
        return error;
    }
    if let Ok(derived) = requirements(items) {
        if value["requires"]["features"] != json!(derived.features) {
            return json!({"error":"incompatible","path":"$.requires.features","hint":"List distinct slots in first-use order, then queries in contribution order.","expected":derived.features});
        }
        if error == Error::Permissions {
            return json!({"error":error,"path":"$.permissions","hint":"Use exactly the permissions derived from contributions in first-use order.","expected":derived.permissions});
        }
    }
    if value["requires"].get("minimum").is_some() {
        // Distinguish an invalid minimum from an invalid ID that also has
        // an explicit minimum. The modified declaration is never accepted.
        let mut probe = value;
        probe["id"] = json!("example.qa");
        if Preview::for_catalog(&probe.to_string()).is_err() {
            return issue("invalid", "$.requires.minimum", MINIMUM_HINT);
        }
    }
    id_issue()
}

fn parse(text: &str) -> Result<Preview> {
    let package = Preview::for_catalog(text).map_err(|error| diagnose(text, error))?;
    if matches!(
        package.manifest.id().split('.').next(),
        Some("studio" | "zerus" | "review")
    ) {
        return Err(id_issue());
    }
    Ok(package)
}

fn load_text(path: &OsStr) -> Result<String> {
    use super::input::{self, Failure};
    if path == "-" {
        input::read(io::stdin().lock(), MAX_BYTES)
    } else {
        input::file(path, MAX_BYTES)
    }
    .map_err(|error| match error {
        Failure::Usage => usage(),
        Failure::Io => io_issue(),
        Failure::Contract(Error::Limit) => issue(
            "limit",
            "$",
            "Keep each draft or manifest at or below 65536 bytes.",
        ),
        Failure::DigestMismatch | Failure::Contract(_) => issue("invalid", "$", "Use UTF-8 JSON."),
    })
}

fn load(path: &OsStr) -> Result<Preview> {
    parse(&load_text(path)?)
}

// Legacy manifests remain inspectable, including as the previous version
// of a proposal. Never silently strip a planner when producing a new draft.
pub(super) fn authorable(manifest: &Manifest) -> Result<()> {
    if let Some(index) = manifest
        .contributions()
        .iter()
        .position(|c| c.engine.is_some())
    {
        return Err(issue(
            "incompatible",
            &format!("$.contributes[{index}].engine"),
            ENGINE_HINT,
        ));
    }
    Ok(())
}

fn init(id: &OsStr, template: &OsStr) -> Result<Manifest> {
    let id = id.to_str().ok_or_else(id_issue)?;
    let items = match template.to_str() {
        Some("overview") => json!([
            {"id":"pending","slot":"overview.metric/1","query":"overview.attention/1","scope":"selection"},
            {"id":"unavailable","slot":"overview.metric/1","query":"overview.offline/1","scope":"selection"}
        ]),
        Some("background") => json!([
            {"id":"jobs","slot":"sessions.view/1","query":"sessions.background/1","scope":"selection"}
        ]),
        Some("teams") => json!([
            {"id":"progress","slot":"teams.phase/1","query":"teams.progress/1","scope":"selection"}
        ]),
        Some("board") => json!([
            {"id":"tasks","slot":"workspace.page/1","query":"board.tasks/1","scope":"selection"},
            {"id":"assigned","slot":"session.tab/1","query":"board.assigned/1","scope":"selection"}
        ]),
        Some("workflow") => {
            serde_json::from_str::<Value>(include_str!("../../examples/workflow.json"))
                .map_err(|_| usage())?["contributes"]
                .take()
        }
        Some("inspector") => json!([
            {"id":"tools","slot":"session.inspector/1","query":"activity.groups/1","scope":"selection",
             "rules":{"display":"bars","groups":[
                 {"id":"finished","kinds":["PostToolUse"]},
                 {"id":"failed","kinds":["PostToolUseFailure"]}
             ]}},
            {"id":"progress","slot":"session.inspector/1","query":"session.progress/1","scope":"selection"}
        ]),
        _ => return Err(usage()),
    };
    let items: Vec<Contribution> = serde_json::from_value(items).map_err(|_| usage())?;
    let grants = requirements(&items).map_err(|_| usage())?;
    let manifest = json!({
        "schema":1,"id":id,"version":"1.0.0",
        "requires":{"extensions":1,"features":grants.features},
        "contributes":items,"permissions":grants.permissions
    });
    Ok(parse(&manifest.to_string())?.manifest)
}

// A single bounded fixture makes a change to an author's group rules visible.
// There is no host connection or dynamic event source.
const EVENTS: &[&str] = &[
    "UserPromptSubmit",
    "TurnStarted",
    "PreToolUse",
    "PostToolUse",
    "PreToolUse",
    "PostToolUse",
    "PreToolUse",
    "PostToolUseFailure",
    "AgentMessage",
    "Interrupt",
];

// Round percentages for the bounded fixture to tenths, with ties rounded up.
fn percentage(count: usize, total: usize) -> Option<f64> {
    (total != 0).then(|| ((count * 1000 + total / 2) / total) as f64 / 10.0)
}

fn widget_example(widget: &Widget) -> Value {
    let sum = |kinds: &[String]| {
        EVENTS
            .iter()
            .filter(|event| kinds.iter().any(|kind| kind == **event))
            .count()
    };
    let views = widget
        .views
        .iter()
        .map(|view| {
            let rows = view
                .rows
                .iter()
                .map(|row| {
                    let count = sum(&row.count);
                    let mut result = json!({"label":row.label,"count":count});
                    if let Some(of) = &row.of {
                        let total = sum(of);
                        result["of"] = json!(total);
                        result["percent"] = json!(percentage(count, total));
                    }
                    result
                })
                .collect::<Vec<_>>();
            json!({"name":view.name,"rows":rows})
        })
        .collect::<Vec<_>>();
    json!({"title":widget.title,"placements":widget.placements,"views":views})
}

fn grouped_example(rules: &ActivityRules, events: &[&str]) -> Value {
    let mut matched = 0;
    let mut failed = 0;
    let mut groups = Vec::new();
    for group in &rules.groups {
        let count = events
            .iter()
            .filter(|event| group.kinds.iter().any(|kind| kind == **event))
            .count();
        matched += count;
        if group.kinds == ["PostToolUseFailure"] {
            failed = count;
        }
        groups.push(json!({"id":group.id,"kinds":group.kinds,"count":count}));
    }
    let mut sample =
        json!({"display":rules.display, "groups":groups, "ungrouped":events.len() - matched});
    if rules.display == "percentage" {
        // The validator guarantees exactly two single-kind outcome groups.
        sample["failurePercent"] = json!(percentage(failed, matched));
    }
    sample
}

fn synthetic_sample(
    query: &str,
    rules: Option<&ActivityRules>,
    widget: Option<&Widget>,
) -> Result<(&'static str, Value)> {
    Ok(match query {
        "overview.attention/1" => ("Needs attention", json!(2)),
        "overview.offline/1" => ("Sessions without current data", json!(1)),
        "overview.active/1" => ("Active", json!(5)),
        "overview.all/1" => ("All sessions", json!(12)),
        "sessions.background/1" => ("Background sessions", json!({"matching":2})),
        "teams.progress/1" => (
            "Phase progress",
            json!({"accepted":3,"remaining":2,"cancelled":1}),
        ),
        "board.tasks/1" => ("Local task board", json!({"tasks":4})),
        "board.assigned/1" => ("Linked board tasks", json!({"matching":2})),
        "session.progress/1" => (
            "Plan progress",
            json!({"done":3,"working":1,"pending":2,"total":6,"partial":false}),
        ),
        "session.subagents/1" => (
            "Subagent activity",
            json!({"working":2,"attention":1,"total":4}),
        ),
        "activity.breakdown/1" => {
            let count = |kinds: &[&str]| EVENTS.iter().filter(|kind| kinds.contains(kind)).count();
            let prompts = count(&["UserPromptSubmit"]);
            let replies = count(&["AgentMessage"]);
            let tools = count(&["PreToolUse", "PostToolUse", "PostToolUseFailure"]);
            (
                "Activity breakdown",
                json!({"prompts":prompts,"replies":replies,"tools":tools,"other":EVENTS.len()-prompts-replies-tools,"truncated":false}),
            )
        }
        "activity.groups/1" if let Some(rules) = rules => {
            ("Activity groups", grouped_example(rules, EVENTS))
        }
        Widget::QUERY if let Some(widget) = widget => ("Activity counts", widget_example(widget)),
        _ => {
            return Err(issue(
                "incompatible",
                "$.contributes",
                "This tool has no example for this query.",
            ))
        }
    })
}

fn example(item: &Contribution) -> Result<Value> {
    let (label, sample) = synthetic_sample(&item.query, item.rules.as_ref(), item.widget.as_ref())?;
    let mut output = json!({"id":item.id, "slot":item.slot, "query":item.query,"scope":item.scope, "label":label, "example":sample});
    if let Some(widget) = &item.widget {
        output["widget"] = json!(widget);
    }
    if let Some(workflow) = &item.workflow {
        use zerus_extension_contract::board::{process::Process, Action};
        // Simulate one return using the same evaluator as a real board. A
        // workflow with a single round escalates instead of choosing a target.
        let last = workflow.stages.len();
        let step = Process::new(workflow.clone())
            .route(last as u32, Action::Return)
            .map_err(|_| usage())?;
        let target = (!step.escalated).then(|| &workflow.stages[step.next_stage as usize - 1].id);
        output["workflow"] = json!(workflow);
        output["example"]["returnAtFinalStage"] = json!({
            "from":workflow.stages[last - 1].id, "to":target,
            "round":step.round, "nextRound":step.next_round, "escalated":step.escalated
        });
        if let Some(engine) = &item.engine {
            output["engine"] = json!(engine);
            output["example"]["stageRoles"] = Value::Array(
                workflow
                    .stages
                    .iter()
                    .zip(&engine.roles)
                    .map(|(stage, role)| json!({"stage":stage.id, "role":role}))
                    .collect(),
            );
        }
    }
    Ok(output)
}

#[derive(serde::Serialize)]
struct Summary<'a> {
    version: String,
    #[serde(skip)]
    number: [u32; 3],
    digest: &'a str,
    requirements: Vec<SlotRequirement>,
    compatible: bool,
}

fn summary(package: &Preview) -> Result<Summary<'_>> {
    let manifest = &package.manifest;
    let rows = manifest
        .slot_requirements()
        .map_err(|_| issue("invalid", "$.requires.minimum", MINIMUM_HINT))?;
    let number = manifest
        .version()
        .map_err(|_| issue("version", "$.version", "Use a version such as 1.0.0."))?;
    let [major, minor, patch] = number;
    Ok(Summary {
        version: format!("{major}.{minor}.{patch}"),
        number,
        digest: &package.digest,
        compatible: rows.iter().all(SlotRequirement::compatible),
        requirements: rows,
    })
}

fn preview(package: &Preview) -> Result<Value> {
    let release = summary(package)?;
    let mut report = json!(release);
    let items = package.manifest.contributions();
    let grants = requirements(items).map_err(|_| usage())?;
    report["id"] = json!(package.manifest.id());
    report["features"] = json!(grants.features);
    report["permissions"] = json!(grants.permissions);
    report["synthetic"] = json!(true);
    report["contributions"] = Value::Array(items.iter().map(example).collect::<Result<_>>()?);
    report["limits"] = api::limits();
    Ok(report)
}

fn diff(old: &Preview, new: &Preview) -> Result<Value> {
    if old.manifest.id() != new.manifest.id() {
        return Err(issue(
            "invalid",
            "$.id",
            "Compare two releases with the same package ID.",
        ));
    }
    let old_report = summary(old)?;
    let new_report = summary(new)?;
    if new_report.number <= old_report.number {
        return Err(issue(
            "version",
            "$.version",
            "Increase the package version in the new manifest.",
        ));
    }
    let mut changed = Vec::new();
    for contract in slot_contracts() {
        let required = |report: &Summary| {
            report
                .requirements
                .iter()
                .find(|row| row.slot == contract.slot)
                .map(|row| row.required)
        };
        let before = required(&old_report);
        let after = required(&new_report);
        if before != after {
            changed.push(json!({"slot":contract.slot,"old":before,"new":after}));
        }
    }
    let old_items = old.manifest.contributions();
    let new_items = new.manifest.contributions();
    let old_perms = requirements(old_items).map_err(|_| usage())?.permissions;
    let new_perms = requirements(new_items).map_err(|_| usage())?.permissions;
    let difference = |a: &[&'static str], b: &[&str]| {
        a.iter()
            .copied()
            .filter(|p| !b.contains(p))
            .collect::<Vec<_>>()
    };
    let mut report = json!({
        "id":new.manifest.id(), "old":old_report, "new":new_report,
        "permissionsAdded":difference(&new_perms, &old_perms), "permissionsRemoved":difference(&old_perms,&new_perms),
        "requirementsChanged":changed, "contributionsChanged":json!(old_items) != json!(new_items),
    });
    let before = old_items.iter().find_map(|item| item.workflow.as_ref());
    let after = new_items.iter().find_map(|item| item.workflow.as_ref());
    if before != after {
        report["workflowChanged"] = json!({"old":before, "new":after});
    }
    let before = old_items.iter().find_map(|item| item.engine.as_ref());
    let after = new_items.iter().find_map(|item| item.engine.as_ref());
    if before != after {
        report["engineChanged"] = json!({"old":before, "new":after});
    }
    let before = old_items.iter().find_map(|item| item.widget.as_ref());
    let after = new_items.iter().find_map(|item| item.widget.as_ref());
    if before != after {
        report["widgetChanged"] = json!({"old":before, "new":after});
    }
    Ok(report)
}

fn update(old: &OsStr, new: &OsStr) -> Result<(Preview, Value)> {
    if old == "-" && new == "-" {
        return Err(usage());
    }
    let input = |name: &str, mut error: Value| {
        error["input"] = json!(name);
        error
    };
    let old = load(old).map_err(|err| input("old", err))?;
    let new = load(new).map_err(|err| input("new", err))?;
    let changes = diff(&old, &new).map_err(|err| input("new", err))?;
    Ok((new, changes))
}

/// Keep the same validated manifest for review and proposal generation.
/// Reading the input a second time could describe a different package.
pub(super) fn reviewed(file: &OsStr, previous: Option<&OsStr>) -> Result<(Preview, Value)> {
    let (new, changes) = match previous {
        Some(old) => update(old, file)?,
        None => (load(file)?, Value::Null),
    };
    let report = api::review(&new, changes)?;
    Ok((new, report))
}

pub(super) fn evaluate(args: &[OsString]) -> Result<(String, bool)> {
    if args.iter().take(3).any(|arg| arg.len() > 4096) {
        return Err(usage());
    }
    match args {
        [flag] if flag == "--help" => Ok((USAGE.into(), true)),
        [command, id, template] if command == "init" => {
            let manifest = init(id, template)?;
            Ok((
                serde_json::to_string_pretty(&manifest).map_err(|_| io_issue())?,
                true,
            ))
        }
        [command] if command == "describe" => Ok((api::describe()?.to_string(), true)),
        [command, file] if command == "compose" => {
            let manifest = compose::compose(&load_text(file)?)?;
            let slots = manifest.slot_requirements().map_err(|_| usage())?;
            Ok((
                serde_json::to_string_pretty(&manifest).map_err(|_| io_issue())?,
                slots.iter().all(SlotRequirement::compatible),
            ))
        }
        [command, file] if matches!(command.to_str(), Some("draft" | "preview")) => {
            let new = load(file)?;
            let report = if command == "draft" {
                authorable(&new.manifest)?;
                compose::draft(&new.manifest)
            } else {
                preview(&new)?
            };
            Ok((format!("{report:#}"), summary(&new)?.compatible))
        }
        [command, previous @ .., file] if command == "review" && previous.len() <= 1 => {
            let (new, report) = reviewed(file, previous.first().map(OsString::as_os_str))?;
            Ok((format!("{report:#}"), summary(&new)?.compatible))
        }
        [command, old, new] if command == "diff" => {
            let (new, report) = update(old, new)?;
            Ok((format!("{report:#}"), summary(&new)?.compatible))
        }
        _ => Err(usage()),
    }
}

pub fn print_output(report: &str, compatible: bool) -> ExitCode {
    if writeln!(io::stdout().lock(), "{report}").is_err() {
        let error = issue(
            "io",
            "$",
            "Could not write stdout. Discard partial output and check the destination.",
        );
        let _ = writeln!(io::stderr().lock(), "{error}");
        ExitCode::FAILURE
    } else if compatible {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

pub fn run(args: &[OsString]) -> ExitCode {
    print_result(evaluate(args))
}

pub(super) fn print_result(result: Result<(String, bool)>) -> ExitCode {
    match result {
        Ok((report, compatible)) => print_output(&report, compatible),
        Err(error) => {
            let _ = writeln!(io::stderr().lock(), "{error}");
            if error["error"] == "usage" {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_percentage_counts_only_outcomes_and_handles_no_data() {
        let manifest = parse(include_str!("../../examples/tool-outcomes.json"))
            .unwrap()
            .manifest;
        let rules = manifest.contributions()[0].rules.as_ref().unwrap();
        for (ok, failed, other, expected) in [
            (2, 1, 7, json!(33.3)),
            (7, 2, 17, json!(22.2)),
            (15, 1, 0, json!(6.3)),
            (3, 0, 1, json!(0.0)),
            (0, 2, 0, json!(100.0)),
            (0, 0, 7, Value::Null),
            (0, 0, 0, Value::Null),
        ] {
            let mut events = vec!["PostToolUse"; ok];
            events.extend(std::iter::repeat_n("PostToolUseFailure", failed));
            events.extend(std::iter::repeat_n("PreToolUse", other));
            let sample = grouped_example(rules, &events);
            assert_eq!(sample.get("failurePercent"), Some(&expected));
            assert_eq!(sample["groups"][0]["count"], ok);
            assert_eq!(sample["groups"][1]["count"], failed);
            assert_eq!(sample["ungrouped"], other);
        }
    }
}
