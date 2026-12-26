//! Editor assistance only. The native validator enforces canonical ordering,
//! cross-item uniqueness, byte and integer limits and API compatibility.
use serde_json::{json, Value};
use zerus_extension_contract::{slot_contracts, ACTIVITY_KINDS, MAX_CONTRIBUTIONS, MAX_ID_BYTES};

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type":"object", "additionalProperties":false,
        "properties":properties, "required":required
    })
}

pub fn manifest(draft: bool) -> Value {
    let label = "[a-z](?:[a-z0-9-]{0,38}[a-z0-9])?";
    let id = json!({"type":"string","pattern":format!("^{label}$")});
    let slot_names: Vec<_> = slot_contracts().iter().map(|s| s.slot).collect();
    let mut features = Vec::new();
    let mut permissions = Vec::new();
    let mut options = Vec::new();
    for slot in slot_contracts() {
        features.push(slot.slot);
        for query in slot.queries {
            features.push(query.query);
            if !permissions.contains(&query.permission) {
                permissions.push(query.permission);
            }
            let mut props = json!({
                "id":id, "query":{"const":query.query}
            });
            let mut required = vec!["id", "query"];
            if !draft {
                props["scope"] = json!({"const":"selection"});
                props["slot"] = json!({"const":slot.slot});
                required = vec!["id", "scope", "slot", "query"];
            }
            if query.query == "activity.groups/1" {
                props["rules"] = json!({"$ref":"#/definitions/rules"});
                required.push("rules");
            }
            options.push(object(props, &required));
        }
    }
    let mut rules = object(
        json!({
            "display":{"enum":["bars","counts","percentage"]},
            "groups":{"type":"array","minItems":1,"maxItems":4,"items":object(json!({
                "id":id,
                "kinds":{"type":"array","uniqueItems":true,"minItems":1,"maxItems":8,
                         "items":{"enum":ACTIVITY_KINDS}}
            }), &["id","kinds"])}
        }),
        &["display", "groups"],
    );
    rules["if"] = json!({"properties":{"display":{"const":"percentage"}}});
    rules["then"] = json!({"properties":{"groups":{
        "description":"Inspector 1.3. Show failed tool outcomes as a share of all tool outcomes.",
        "minItems":2, "maxItems":2,
        "allOf":[
            {"contains":{"properties":{"kinds":{"const":["PostToolUse"]}}}},
            {"contains":{"properties":{"kinds":{"const":["PostToolUseFailure"]}}}}
        ]
    }}});
    let requires = object(
        json!({
            "extensions":{"const":1},
            "features":{"type":"array","uniqueItems":true,"minItems":2,
                "items":{"enum":features},"description":"Slots and queries in first-use order."},
            "minimum":{"type":"array","minItems":1,"maxItems":slot_names.len(),
                "items":object(json!({
                    "slot":{"enum":slot_names},
                    "minor":{"type":"integer","minimum":1,"maximum":65535}
                }), &["slot","minor"])}
        }),
        &["extensions", "features"],
    );
    let mut schema = object(
        json!({
            "schema":{"const":1},
            "id":{"type":"string","maxLength":MAX_ID_BYTES,"pattern":format!(r"^{label}(\.{label})+$")},
            "version":{"type":"string","pattern":r"^(0|[1-9][0-9]{0,9})(\.(0|[1-9][0-9]{0,9})){2}$"},
            "requires":requires,
            "contributes":{"type":"array","minItems":1,"maxItems":MAX_CONTRIBUTIONS,
                "items":{"oneOf":options}},
            "permissions":{"type":"array","uniqueItems":true,"minItems":1,
                "maxItems":MAX_CONTRIBUTIONS,"items":{"enum":permissions},
                "description":"Exactly the permissions in first-use order. Run hgs extension preview to check."}
        }),
        &[
            "schema",
            "id",
            "version",
            "requires",
            "contributes",
            "permissions",
        ],
    );
    if draft {
        schema = object(
            json!({
                "id":schema["properties"]["id"],
                "version":schema["properties"]["version"],
                "contributes":schema["properties"]["contributes"],
                "minimum":schema["properties"]["requires"]["properties"]["minimum"],
            }),
            &["id", "version", "contributes"],
        );
    }
    schema["$schema"] = json!("http://json-schema.org/draft-07/schema#");
    schema["title"] = if draft {
        json!("Zerus extension author draft v1")
    } else {
        json!("Zerus extension manifest v1")
    };
    schema["definitions"] = json!({"rules":rules});
    schema
}
