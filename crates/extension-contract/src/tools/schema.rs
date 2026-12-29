//! Editor assistance only. The native validator enforces canonical ordering,
//! cross-item uniqueness, byte and integer limits and API compatibility.
use serde_json::{json, Value};
use zerus_extension_contract::{
    board, slot_contracts, Engine, Widget, Workflow, ACTIVITY_KINDS, MAX_CONTRIBUTIONS,
    MAX_ID_BYTES,
};

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type":"object", "additionalProperties":false,
        "properties":properties, "required":required
    })
}

fn widget() -> Value {
    let text = json!({
        "type":"string","minLength":1,"maxLength":Widget::MAX_TEXT_CHARS,
        "not":{"pattern":r"^\s|\s$|[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]"}
    });
    let kinds = json!({"type":"array","minItems":1,"maxItems":Widget::MAX_KINDS,
        "uniqueItems":true,"items":{"enum":ACTIVITY_KINDS}});
    let row = object(
        json!({"label":text,"count":kinds,"of":kinds}),
        &["label", "count"],
    );
    let view = object(
        json!({
            "name":text,
            "rows":{"type":"array","minItems":1,"maxItems":Widget::MAX_ROWS,
                "uniqueItems":true,"items":row,
                "description":"Use unique labels. For a percentage, include every count kind in of. Omit of for raw counts."}
        }),
        &["name", "rows"],
    );
    object(
        json!({
            "title":text,
            "placements":{"type":"array","minItems":1,"maxItems":Widget::PLACEMENTS.len(),
                "uniqueItems":true,"items":{"enum":Widget::PLACEMENTS}},
            "views":{"type":"array","minItems":1,"maxItems":Widget::MAX_VIEWS,
                "uniqueItems":true,"items":view,"description":"Use a distinct name per view."}
        }),
        &["title", "placements", "views"],
    )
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
            } else if query.query == Widget::QUERY {
                props["widget"] = json!({"$ref":"#/definitions/widget"});
                required.push("widget");
            } else if query.query == board::WORKSPACE {
                props["workflow"] = json!({"$ref":"#/definitions/workflow"});
                if !draft {
                    props["engine"] = json!({"$ref":"#/definitions/engine"});
                }
            }
            let mut option = object(props, &required);
            if !draft && query.query == board::WORKSPACE {
                option["dependencies"] = json!({"engine":["workflow"]});
            }
            options.push(option);
        }
    }
    let workflow = object(
        json!({
            "api":{"const":Workflow::API},
            "maxRounds":{"type":"integer","minimum":1,"maximum":Workflow::MAX_ROUNDS},
            "stages":{"type":"array","minItems":1,"maxItems":Workflow::MAX_STAGES,
                "uniqueItems":true,
                "description":"Give every stage a unique id. Set onReturn to its own or an earlier id.",
                "items":object(json!({"id":id,"onReturn":id}), &["id","onReturn"])}
        }),
        &["api", "maxRounds", "stages"],
    );
    let mut engine = object(
        json!({
            "api":{"const":Engine::API},
            "roles":{"type":"array","minItems":2,"maxItems":Workflow::MAX_STAGES,
                "items":{"enum":Engine::ROLES},
                "description":"One role per stage in workflow order. Start with developer and finish with reviewer."},
            "strategy":{"enum":Engine::strategies(),
                "description":"Use fifo, lifo or up to three distinct priorities in order. Resolve priority ties with fifo."},
            "views":{"type":"array","minItems":1,"maxItems":Engine::KINDS.len(),
                "description":"Use a distinct id and kind for each view.",
                "items":object(json!({
                    "id":id, "kind":{"enum":Engine::KINDS},
                    "title":{"type":"string","minLength":1,"maxLength":Engine::MAX_TITLE_BYTES,
                        "description":"At most 40 UTF-8 bytes. Letters and digits with internal ASCII spaces or hyphens."}
                }), &["id","title","kind"])}
        }),
        &["api", "roles", "strategy", "views"],
    );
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
        "description":"Legacy inspector 1.3 tool failure percentage. Use activity.counts/1 for custom shares.",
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
            "minimum":{"type":"array","minItems":1,"maxItems":slot_names.len().min(MAX_CONTRIBUTIONS),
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
    schema["definitions"] = json!({"rules":rules,"workflow":workflow,"widget":widget()});
    if !draft {
        engine["description"] = json!("Legacy planner. Read-only for existing manifests.");
        engine["deprecated"] = json!(true);
        schema["definitions"]["engine"] = engine;
    }
    schema
}
