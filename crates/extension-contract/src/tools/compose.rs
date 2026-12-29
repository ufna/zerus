//! A draft declares intent only. The installed contract derives all grants.
use super::{contribution_issue, issue, parse, Result, MINIMUM_HINT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zerus_extension_contract::{
    requirements, slot_contracts, ActivityRules, Contribution, Manifest, Widget, Workflow,
    MAX_BYTES, MAX_CONTRIBUTIONS,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    id: String,
    version: String,
    contributes: Vec<Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    minimum: Option<Vec<Floor>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: String,
    query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    rules: Option<ActivityRules>,
    #[serde(skip_serializing_if = "Option::is_none")]
    workflow: Option<Workflow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    widget: Option<Widget>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Floor {
    slot: String,
    minor: u16,
}

// Only known field names and numeric indexes may enter diagnostic paths.
fn malformed(value: &Value) -> Value {
    if value.is_object() {
        for key in ["schema", "requires", "permissions"] {
            if value.get(key).is_some() {
                return issue("invalid", &format!("$.{key}"), "Use draft on a manifest. Compose derives schema, features and permissions. Put optional minimum at the top level.");
            }
        }
        if !value["id"].is_string() {
            return super::id_issue();
        }
        if !value["version"].is_string() {
            return issue("invalid", "$.version", "Use a string such as 1.0.0.");
        }
        let Some(items) = value["contributes"].as_array() else {
            return issue(
                "invalid",
                "$.contributes",
                "Supply an array of contributions.",
            );
        };
        for (index, item) in items.iter().take(MAX_CONTRIBUTIONS).enumerate() {
            let path = format!("$.contributes[{index}]");
            for key in ["id", "query"] {
                if !item[key].is_string() {
                    return issue(
                        "invalid",
                        &format!("{path}.{key}"),
                        "Each contribution needs a string id and query.",
                    );
                }
            }
            if let Some(rules) = item.get("rules") {
                if !rules.is_object()
                    || serde_json::from_value::<ActivityRules>(rules.clone()).is_err()
                {
                    return issue("invalid", &format!("{path}.rules"), "Use an object with display and groups for activity.groups/1. Omit rules elsewhere.");
                }
            }
            if super::malformed_workflow(item) {
                return issue("invalid", &format!("{path}.workflow"), super::WORKFLOW_HINT);
            }
            if super::malformed_widget(item) {
                return issue("invalid", &format!("{path}.widget"), super::WIDGET_HINT);
            }
            if item.get("engine").is_some() {
                return issue(
                    "incompatible",
                    &format!("{path}.engine"),
                    super::ENGINE_HINT,
                );
            }
            if serde_json::from_value::<Item>(item.clone()).is_err() {
                return issue("invalid", &path, "Use id, query and only the rules, workflow or widget supported by that query. Compose derives slot and scope.");
            }
        }
        if let Some(minimum) = value.get("minimum") {
            if serde_json::from_value::<Vec<Floor>>(minimum.clone()).is_err() {
                return issue("invalid", "$.minimum", MINIMUM_HINT);
            }
        }
    }
    issue("invalid", "$", "Use JSON objects with unique, known fields. A draft takes id, version, contributes and optional minimum. Omit unused fields instead of passing null.")
}

pub(super) fn compose(text: &str) -> Result<Manifest> {
    if text.len() > MAX_BYTES {
        return Err(issue(
            "limit",
            "$",
            "Keep each draft at or below 65536 bytes.",
        ));
    }
    // Decode the original bytes to catch duplicate fields even inside rules.
    // The second pass rejects positional arrays for structs and explicit nulls.
    let decoded = serde_json::from_str::<Draft>(text);
    let value = serde_json::from_str::<Value>(text).unwrap_or_default();
    let input = decoded.map_err(|error| {
        let mut report = malformed(&value);
        report["line"] = json!(error.line());
        report["column"] = json!(error.column());
        report
    })?;
    if value != json!(input) {
        return Err(malformed(&value));
    }
    if input.contributes.len() > MAX_CONTRIBUTIONS {
        return Err(issue(
            "limit",
            "$.contributes",
            "Declare one to four contributions.",
        ));
    }
    let mut items = Vec::new();
    for (index, item) in input.contributes.into_iter().enumerate() {
        let mut slots = slot_contracts()
            .iter()
            .filter(|row| row.queries.iter().any(|q| q.query == item.query));
        let (Some(row), None) = (slots.next(), slots.next()) else {
            let mut error = issue(
                "incompatible",
                &format!("$.contributes[{index}].query"),
                "Choose a supported query from describe. If none matches the requested result, propose the missing API.",
            );
            error["allowedQueries"] = json!(slot_contracts()
                .iter()
                .flat_map(|slot| slot.queries.iter().map(|q| q.query))
                .collect::<Vec<_>>());
            return Err(error);
        };
        items.push(Contribution {
            id: item.id,
            query: item.query,
            rules: item.rules,
            workflow: item.workflow,
            widget: item.widget,
            engine: None,
            slot: row.slot.into(),
            scope: "selection".into(),
        });
    }
    let grants = requirements(&items).map_err(|_| {
        contribution_issue(&items).unwrap_or_else(|| {
            issue(
                "invalid",
                "$.contributes",
                "Check the selected queries and their rules.",
            )
        })
    })?;
    let mut manifest = json!({
        "schema":1,"id":input.id,"version":input.version,
        "requires":{"extensions":1,"features":grants.features},
        "contributes":items,"permissions":grants.permissions
    });
    if let Some(minimum) = input.minimum {
        manifest["requires"]["minimum"] = json!(minimum);
    }
    parse(&manifest.to_string())
        .map(|p| p.manifest)
        .map_err(|mut report| {
            if report["path"] == "$.requires.minimum" {
                report["path"] = json!("$.minimum");
            }
            report
        })
}

pub(super) fn draft(manifest: &Manifest) -> Value {
    let source = json!(manifest);
    let items = manifest
        .contributions()
        .iter()
        .map(|item| Item {
            id: item.id.clone(),
            query: item.query.clone(),
            rules: item.rules.clone(),
            workflow: item.workflow.clone(),
            widget: item.widget.clone(),
        })
        .collect::<Vec<_>>();
    let mut output = json!({"id":manifest.id(),"version":source["version"],"contributes":items});
    if let Some(minimum) = source["requires"].get("minimum") {
        output["minimum"] = minimum.clone();
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Value {
        let package = parse(include_str!("../../examples/tool-outcomes.json")).unwrap();
        draft(&package.manifest)
    }

    #[test]
    fn compose_derives_distinct_slots_and_exact_grants_in_first_use_order() {
        let mut input = example();
        let items = input["contributes"].as_array_mut().unwrap();
        items.push(json!({"id":"jobs","query":"sessions.background/1"}));
        items.push(json!({"id":"plan","query":"session.progress/1"}));
        let manifest = compose(&input.to_string()).unwrap();
        let output = json!(manifest);
        assert_eq!(
            output["requires"],
            json!({"extensions":1,"features":[
                "session.inspector/1","sessions.view/1","activity.groups/1","sessions.background/1","session.progress/1"
            ]})
        );
        assert_eq!(
            output["permissions"],
            json!([
                "activity.groups.render/1",
                "sessions.view.render/1",
                "session.progress.render/1"
            ])
        );
        assert_eq!(manifest.slot_requirements().unwrap()[0].required, 3);
        assert_eq!(draft(&manifest), input);
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn preserves_implicit_and_explicit_floors_even_when_unsupported() {
        let mut original: Value =
            serde_json::from_str(include_str!("../../examples/tool-outcomes.json")).unwrap();
        for minor in [None, Some(1), Some(u16::MAX)] {
            if let Some(minor) = minor {
                original["requires"]["minimum"] =
                    json!([{"slot":"session.inspector/1","minor":minor}]);
            }
            let package = parse(&original.to_string()).unwrap();
            let manifest = compose(&draft(&package.manifest).to_string()).unwrap();
            assert_eq!(manifest.declared_digest().unwrap(), package.digest);
            assert_eq!(manifest.validate().is_ok(), minor != Some(u16::MAX));
        }
    }

    #[test]
    fn targets_draft_fields_without_echoing_bad_input() {
        let bad = "private-input";
        for (path, replacement, expected) in [
            ("/version", json!("1.2"), "$.version"),
            ("/id", json!("studio.example"), "$.id"),
            ("/contributes/0/id", json!("123"), "$.contributes[0].id"),
            ("/contributes/0/query", json!(bad), "$.contributes[0].query"),
            (
                "/contributes/0/query",
                Value::Null,
                "$.contributes[0].query",
            ),
            (
                "/contributes/0/rules",
                Value::Null,
                "$.contributes[0].rules",
            ),
            (
                "/contributes/0/rules/groups/1/kinds",
                json!([bad]),
                "$.contributes[0].rules.groups",
            ),
        ] {
            let mut input = example();
            *input.pointer_mut(path).unwrap() = replacement;
            let error = compose(&input.to_string()).unwrap_err();
            assert_eq!(error["path"], expected);
            assert!(!error.to_string().contains(bad));
        }
        for floor in [
            Value::Null,
            json!([]),
            json!([{"slot":"session.inspector/1","minor":0}]),
        ] {
            let mut input = example();
            input["minimum"] = floor;
            assert_eq!(
                compose(&input.to_string()).unwrap_err()["path"],
                "$.minimum"
            );
        }
    }

    #[test]
    fn rejects_duplicates_unknown_fields_and_positional_objects() {
        let mut input = example();
        input["minimum"] = json!([{"slot":"session.inspector/1","minor":1}]);
        let text = input.to_string();
        for (key, extra) in [
            ("version", r#""version":"1.0.0""#),
            ("query", r#""query":"activity.groups/1""#),
            ("display", r#""display":"bars""#),
            ("kinds", r#""kinds":["Stop"]"#),
            ("minor", r#""minor":2"#),
            ("version", r#""permissions":[]"#),
            ("query", r#""scope":"selection""#),
            ("kinds", r#""private-input":"secret""#),
        ] {
            let changed =
                text.replacen(&format!(r#""{key}":"#), &format!(r#"{extra},"{key}":"#), 1);
            let error = compose(&changed).unwrap_err();
            assert!(!error.to_string().contains("private-input"));
            assert!(error["column"].is_number());
        }
        for (path, positional) in [
            ("/contributes/0", json!(["jobs", "sessions.background/1"])),
            (
                "/contributes/0/rules/groups/0",
                json!(["finished", ["PostToolUse"]]),
            ),
            ("/minimum/0", json!(["session.inspector/1", 1])),
        ] {
            let mut invalid = input.clone();
            *invalid.pointer_mut(path).unwrap() = positional;
            assert!(compose(&invalid.to_string()).is_err());
        }
        let positional = json!([
            input["id"],
            input["version"],
            input["contributes"],
            input["minimum"]
        ]);
        assert!(compose(&positional.to_string()).is_err());
    }
}
