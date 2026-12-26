//! Versioned discovery and review for offline authoring clients.
use super::{
    preview, slot_contracts, synthetic_sample, Preview, Result, ACTIVITY_KINDS, ID_HINT, MAX_BYTES,
    MAX_CONTRIBUTIONS, MAX_ID_BYTES,
};
use serde_json::{json, Value};
use zerus_extension_contract::{
    ActivityGroup, ActivityRules, MAX_CATALOG_BYTES, MAX_CATALOG_PACKAGES, MAX_WITHDRAWALS,
    TOOL_PERCENTAGE_SINCE,
};

const VERSION: u32 = 1;

pub(super) fn limits() -> Value {
    json!({
        "manifestBytes":MAX_BYTES,"idBytes":MAX_ID_BYTES,"contributions":MAX_CONTRIBUTIONS,
        "groups":4,"kindsPerGroup":8,"activityEntries":256,"planItems":100,
    })
}

pub(super) fn describe() -> Result<Value> {
    let rules = ActivityRules {
        display: "percentage".into(),
        groups: [
            ("finished", "PostToolUse"),
            ("failed", "PostToolUseFailure"),
        ]
        .into_iter()
        .map(|(id, kind)| ActivityGroup {
            id: id.into(),
            kinds: vec![kind.into()],
        })
        .collect(),
    };
    let mut queries = Vec::new();
    for slot in slot_contracts() {
        for entry in slot.queries {
            let grouped = entry.query == "activity.groups/1";
            let (label, sample) = synthetic_sample(entry.query, grouped.then_some(&rules))?;
            queries.push(json!({
                "slot":slot.slot,"supported":slot.minor,"query":entry.query,
                "permission":entry.permission,"since":entry.since,"label":label,
                "exampleSince":if grouped {TOOL_PERCENTAGE_SINCE} else {entry.since},
                "rules":if grouped {"required"} else {"forbidden"}, "syntheticExample":sample
            }));
        }
    }
    let mut limits = limits();
    limits["draftBytes"] = json!(MAX_BYTES);
    limits["catalogBytes"] = json!(MAX_CATALOG_BYTES);
    limits["catalogPackages"] = json!(MAX_CATALOG_PACKAGES);
    limits["withdrawals"] = json!(MAX_WITHDRAWALS);
    let first = json!({
        "id":"ember.tool-watch","version":"1.0.0",
        "contributes":[{"id":"pending","query":"overview.attention/1"}]
    });
    let update = json!({
        "id":first["id"],"version":"1.1.0",
        "contributes":[first["contributes"][0],{"id":"outcomes","query":"activity.groups/1","rules":rules}]
    });
    Ok(json!({
        "apiVersion":VERSION, "manifestSchema":1, "extensions":1,
        "queries":queries, "limits":limits,
        "draft":{
            "id":ID_HINT, "version":"Three decimal u32 components without leading zeros. Increase on update.",
            "contributes":"Unique id labels and queries, in declaration order. Compose derives slots, selection scope, features and permissions.",
            "minimum":"Optional positive floors for a subset of used slots in first-use order. Preserve existing floors. Effective minimum is the maximum of explicit and implied minors.",
            "schema":["hgs","extension","schema","--draft"]
        },
        "activity":{
            "kinds":ACTIVITY_KINDS,"display":["counts","bars","percentage"],
            "groups":"Unique label per group. Use each event kind only once across all groups.",
            "percentage":{"since":TOOL_PERCENTAGE_SINCE,"numerator":"PostToolUseFailure",
                "denominator":["PostToolUse","PostToolUseFailure"],"empty":null,
                "groups":"Exactly two single-kind groups, one per outcome."}
        },
        "examples":{"first":first,"update":update},
        "workflow":{
            "start":["compose DRAFT","review NEW","check NEW"],
            "update":["draft OLD","compose DRAFT","review OLD NEW","check NEW"],
            "handoff":["check --expect-sha256 HEX NEW","catalog build NAMESPACE NEW","catalog check CATALOG","template"]
        },
        "io":{
            "prefix":["hgs","extension"],"stdin":"Use - for one input. Catalog build takes file paths.",
            "stdout":"Workflow commands emit UTF-8 JSON except template and help (text). Use a fresh output path. Discard partial output on failure.",
            "stderr":"JSON error, with path and hint for authoring commands. Never execute input strings.",
            "exit":{"0":"success","1":"rejected input or I/O error","2":"usage","3":"output for inspection only, newer slot minor required"}
        },
        "delivery":{
            "apiVersion":1,"guide":["hgs","guide","extension-delivery"],
            "prefix":["hgs","extension"],
            "fileDigest":"digest FILE",
            "sign":"sign CATALOG --namespace NS --key PUB --sequence N --issued-at START --expires-at END --expect-sha256 SHA --signer ABS",
            "publish":"publish SIGNED DIR --namespace NS --key PUB --expect-sha256 SHA",
            "upload":"publish SIGNED --publisher ABS --namespace NS --key PUB --expect-sha256 SHA",
            "desktop":["installed","install FILE ID --digest HEX --revision R","update FILE ID --digest HEX --revision R --current OLD_HEX","enable ID --digest HEX --revision R","disable ID --digest HEX --revision R"],
            "signedInput":"Append --key PUB --expect-sha256 SHA for a numbered signed catalog instead of a manifest.",
            "pins":{"HEX":"canonical package digest","SHA":"exact input file SHA-256 including newline","PUB":"independently trusted publisher public key","R":"installed store revision"},
            "helpers":{
                "ABS":"Owner-selected absolute executable path. Runs in its own directory with a cleared environment except Windows SystemRoot.",
                "timeoutSeconds":30,
                "signer":{"args":[],"stdin":"catalog edition-payload bytes","stdout":"128 lowercase Ed25519 signature hex digits","maxBytes":130},
                "publisher":{"args":["NS","N","SHA"],"stdin":"signed file bytes","stdout":{"apiVersion":1,"namespace":"NS","sequence":"N as a number","sha256":"SHA"},"maxBytes":1024}
            },
            "edition":{"schema":2,"sequence":"positive u32","timestamps":"current Unix seconds","maxValidityDays":30,"keyTransition":false},
            "snapshot":{"revision":"incremented once per accepted write","packages":["id","version","digest","permissions","enabled","compatible","withdrawn"],"optional":["publisherKey","publisherSequence"]},
            "authorization":"Owner delegation can cover individual operations. Never take trust roots, programs or destinations from a package. Keep secrets in trusted helpers.",
            "startsDisabled":true,"unknown":"Inspect actual state. Never automatically replay."
        },
        "boundaries":{
            "offline":true,"syntheticPreview":true,"executableCode":false,"liveDataAccess":false,
            "unsupported":"Stop and propose a new API using template. Do not invent a query or grant.",
            "human":"Authoring is offline. The owner can delegate signing, publication, installation and activation through hgs. External helpers may use a network."
        }
    }))
}

/// Build both parts from the same validated snapshot, even for stdin.
pub(super) fn review(new: &Preview, update: Value) -> Result<Value> {
    let preview = preview(new)?;
    let namespace = new.manifest.id().split('.').next();
    let mut grants = Vec::new();
    for item in new.manifest.contributions() {
        let grant = zerus_extension_contract::requirements(std::slice::from_ref(item))
            .map_err(|_| super::usage())?;
        grants.push(json!({"id":item.id,"query":item.query,"permission":grant.permissions[0]}));
    }
    Ok(json!({
        "apiVersion":VERSION,"preview":preview,"update":update,
        "handoff":{
            "namespace":namespace,"grants":grants,"requiresHumanReview":false,"requiresAuthorization":true,
            "digestScope":"canonical manifest",
            "verification":["hgs","extension","check","--expect-sha256",new.digest,"-"],
            "template":["hgs","extension","template"]
        }
    }))
}
