//! Offline author commands shared by hgs and the standalone Cargo example.
use serde_json::{json, Value};
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::process::ExitCode;
use zerus_extension_contract::{
    requirements, slot_contracts, ActivityRules, Contribution, Error, Manifest, Preview,
    SlotRequirement, ACTIVITY_KINDS, MAX_BYTES, MAX_CONTRIBUTIONS, MAX_ID_BYTES,
};

#[path = "author_api.rs"]
mod api;
#[path = "compose.rs"]
mod compose;

const USAGE: &str = "describe\n\
                     compose DRAFT\n\
                     draft FILE\n\
                     review [OLD] NEW\n\
                     init ID overview|background|inspector\n\
                     preview FILE\n\
                     diff OLD NEW\n\
                     Use a publisher ID such as example.review and local JSON files.\n\
                     Use - for one input from stdin. Preview uses synthetic data only.";
const ID_HINT: &str = "Use a publisher and package such as example.review (up to 96 bytes). Each label starts with a lowercase ASCII letter and allows digits and internal hyphens, up to 40 bytes. The studio, zerus and review namespaces are reserved.";
const MINIMUM_HINT: &str =
    "List only slots needing an explicit floor, at most once in first-use order with minor 1 to 65535, or omit minimum.";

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
            let mut issue = issue("invalid", path.as_deref().unwrap_or("$"), "Check JSON syntax, field types, missing fields, duplicate keys and unknown fields.");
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
            "Use JSON objects for the manifest, requirements, contributions, rules and groups.",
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
        // Round the bounded fixture to tenths, with ties rounded up.
        let percent =
            (matched != 0).then(|| ((failed * 1000 + matched / 2) / matched) as f64 / 10.0);
        sample["failurePercent"] = json!(percent);
    }
    sample
}

fn synthetic_sample(query: &str, rules: Option<&ActivityRules>) -> Result<(&'static str, Value)> {
    Ok(match query {
        "overview.attention/1" => ("Needs attention", json!(2)),
        "overview.offline/1" => ("Sessions without current data", json!(1)),
        "overview.active/1" => ("Active", json!(5)),
        "overview.all/1" => ("All sessions", json!(12)),
        "sessions.background/1" => ("Background sessions", json!({"matching":2})),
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
    let (label, sample) = synthetic_sample(&item.query, item.rules.as_ref())?;
    Ok(
        json!({"id":item.id, "slot":item.slot, "query":item.query,"scope":item.scope, "label":label, "example":sample}),
    )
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
    let report = json!({
        "id":new.manifest.id(), "old":old_report, "new":new_report,
        "permissionsAdded":difference(&new_perms, &old_perms), "permissionsRemoved":difference(&old_perms,&new_perms),
        "requirementsChanged":changed, "contributionsChanged":json!(old_items) != json!(new_items),
    });
    Ok(report)
}

fn evaluate(args: &[OsString]) -> Result<(String, bool)> {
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
        [command, file] if matches!(command.to_str(), Some("draft" | "preview" | "review")) => {
            let new = load(file)?;
            let report = if command == "draft" {
                compose::draft(&new.manifest)
            } else if command == "preview" {
                preview(&new)?
            } else {
                api::review(&new, Value::Null)?
            };
            Ok((format!("{report:#}"), summary(&new)?.compatible))
        }
        [command, old, new]
            if (command == "diff" || command == "review") && !(old == "-" && new == "-") =>
        {
            let input = |name: &str, mut error: Value| {
                error["input"] = json!(name);
                error
            };
            let old = load(old).map_err(|err| input("old", err))?;
            let new = load(new).map_err(|err| input("new", err))?;
            let changes = diff(&old, &new).map_err(|err| input("new", err))?;
            let report = if command == "review" {
                api::review(&new, changes)?
            } else {
                changes
            };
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
    match evaluate(args) {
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
