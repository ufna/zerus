//! Versioned discovery and review for offline authoring clients.
use super::{
    preview, slot_contracts, synthetic_sample, Preview, Result, ACTIVITY_KINDS, ID_HINT, MAX_BYTES,
    MAX_CONTRIBUTIONS, MAX_ID_BYTES,
};
use serde_json::{json, Value};
use zerus_extension_contract::{
    board, ActivityGroup, ActivityRules, Widget, Workflow, BOARD_WORKFLOW_SINCE, MAX_CATALOG_BYTES,
    MAX_CATALOG_PACKAGES, MAX_WITHDRAWALS, TOOL_PERCENTAGE_SINCE,
};

const VERSION: u32 = 1;

fn sdk() -> Value {
    json!({
        "apiVersion":1,"offline":true,"writesFiles":false,
        "starters":["overview","background","inspector","teams","board","workflow"],"defaultStarter":"overview",
        "board":{
            "describe":["hgs","extension","board","--describe"],
            "workflowVersion":1,"runner":["hgs","extension","runner","--describe"],
            "workflow":{
                "api":Workflow::API,"query":board::WORKSPACE,"since":BOARD_WORKFLOW_SINCE,
                "maxRounds":{"minimum":1,"maximum":Workflow::MAX_ROUNDS},
                "stages":{"minItems":1,"maxItems":Workflow::MAX_STAGES,
                    "id":"Unique label using the contribution ID syntax.",
                    "onReturn":"This stage ID or an earlier stage ID. Only acceptance advances work."},
                "example":"examples.workflow",
                "preview":"example.returnAtFinalStage shows one return from the last stage in round one. A null destination means the round limit requires the lead to reassign.",
                "scope":"Optional policy on the workspace contribution. Applies to new tasks on this board. Grants no command access."
            },
            "sync":["hgs","extension","board","--remote","ALIAS","--replica","NAME","-"],
            "offline":["hgs","extension","board","--offline","NAME"],
            "check":["hgs","extension","board","--check","FILE"],
            "args":["hgs","extension","board","FILE"],"stdin":"-",
            "offline":false,"writes":true,
            "scope":"Separate local command. Review the request before use. It can change a provider's board. Render permissions grant no command access."
        },
        "teamPlan":{"api":"teams.plan/1","describe":["hgs","extension","plan","--describe"],"writes":false},
        "teamProposal":{"api":"teams.proposal/1","describe":["hgs","extension","propose","--describe"],"writes":false,"requiresReview":true},
        "executableMetrics":{
            "describe":["hgs","extension","run","--describe"],
            "localPackages":["hgs","extension","wasm","--describe"],
            "offline":true,"automaticReads":false,
            "availability":"Check supported in the run description before using a local module."
        },
        "commands":{
            "create":{"args":["create","ID"],"optional":["STARTER"],"result":"manifest"},
            "dev":{"args":["dev","FILE"],"result":"preview"},
            "validate":{"args":["validate","FILE"],"result":"review"},
            "submit":{"args":["submit","FILE"],"optional":["--previous","OLD"],"result":"proposal"}
        },
        "proposal":{
            "apiVersion":1,"kind":"zerus-extension-proposal",
            "namespace":"First label of manifest.id. Keep all remaining labels in PACKAGE.",
            "manifestPath":"catalog/NAMESPACE/manifests/PACKAGE-VERSION.json",
            "manifest":"Validated manifest. Its canonical digest is review.preview.digest.",
            "review":"Same result as review [OLD] NEW, including update and handoff.grants.",
            "previous":"null for a first release. For updates supply the published manifest with --previous to include its version and digest.",
            "exit3":"Review only. No proposal. Stop before submitting."
        }
    })
}

pub(super) fn limits() -> Value {
    json!({
        "manifestBytes":MAX_BYTES,"idBytes":MAX_ID_BYTES,"contributions":MAX_CONTRIBUTIONS,
        "groups":4,"kindsPerGroup":8,"activityEntries":256,"planItems":100,
    })
}

// Manifest scope is always "selection". Describe the host's actual selection
// here without changing the manifest, the proposal or any digest.
fn query_usage(query: &str) -> Result<(&'static str, &'static str)> {
    Ok(match query {
        "overview.attention/1" => (
            "allComputers",
            "Counts sessions needing attention across all computers in Overview, including local Review later marks.",
        ),
        "overview.offline/1" => (
            "allComputers",
            "Counts sessions across all computers whose status data is missing or stale. Freshness depends on the computer's status feed, independent of session idle time.",
        ),
        "overview.active/1" => (
            "allComputers",
            "Counts active sessions across all computers in Overview, including sessions with local drafts.",
        ),
        "overview.all/1" => (
            "allComputers",
            "Counts all sessions known to Overview across all computers, including sessions without fresh status data.",
        ),
        "sessions.background/1" => (
            "filteredSessions",
            "Filters Sessions to show current background work within the existing machine, project and other filters.",
        ),
        "teams.progress/1" => (
            "selectedTeamPhase",
            "Counts accepted, remaining and cancelled tasks and checks in the selected phase's complete live snapshot. Excludes pipeline stages. Requires Agent Teams preview.",
        ),
        "board.tasks/1" => (
            "localProviderBoard",
            "Zerus lets you create and review tasks on this provider's local board. The package cannot read records or session data.",
        ),
        "board.assigned/1" => (
            "linkedConversation",
            "Zerus shows this provider's local board tasks explicitly linked to the exact machine and conversation. An assignee match alone never qualifies. The package cannot read records or session data.",
        ),
        "session.progress/1" => (
            "selectedSession",
            "Shows progress from the selected session's loaded plan.",
        ),
        "session.subagents/1" => (
            "selectedSession",
            "Counts subagents and their activity in the selected session.",
        ),
        "activity.breakdown/1" => (
            "selectedSession",
            "Counts events by type in the selected session's bounded, already loaded Activity window.",
        ),
        "activity.groups/1" => (
            "selectedSession",
            "Groups events in the selected session's bounded, already loaded Activity window. No fixed time range is guaranteed.",
        ),
        Widget::QUERY => (
            "selectedSession",
            "Shows counts and shares from the selected session's bounded, already loaded Activity window. The package receives no events or session data.",
        ),
        _ => return Err(super::usage()),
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
    let sample_widget = super::parse(include_str!("../../examples/widget.json"))?.manifest;
    let widget = sample_widget.contributions()[0].widget.as_ref();
    let mut queries = Vec::new();
    for slot in slot_contracts() {
        for entry in slot.queries {
            let grouped = entry.query == "activity.groups/1";
            let counts = entry.query == Widget::QUERY;
            let (label, sample) = synthetic_sample(entry.query, grouped.then_some(&rules), widget)?;
            let (coverage, data_use) = query_usage(entry.query)?;
            queries.push(json!({
                "slot":slot.slot,"supported":slot.minor,"query":entry.query,
                "permission":entry.permission,"since":entry.since,"label":label,
                "coverage":coverage,"dataUse":data_use,
                "exampleSince":if grouped {TOOL_PERCENTAGE_SINCE} else {entry.since},
                "rules":if grouped {"required"} else {"forbidden"},
                "widget":if counts {"required"} else {"forbidden"}, "syntheticExample":sample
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
    let board = super::compose::draft(&super::init("ember.board".as_ref(), "board".as_ref())?);
    let workflow = super::compose::draft(&super::init(
        "ember.workflow".as_ref(),
        "workflow".as_ref(),
    )?);
    let mut report = json!({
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
            "percentage":{"legacy":true,"since":TOOL_PERCENTAGE_SINCE,"numerator":"PostToolUseFailure",
                "denominator":["PostToolUse","PostToolUseFailure"],"empty":null,
                "groups":"Exactly two single-kind groups, one per outcome."}
        },
        "examples":{"first":first,"update":update,"board":board,"workflow":workflow,"widget":super::compose::draft(&sample_widget)},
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
        "sdk":sdk(),
        "submission":{
            "apiVersion":1,"guide":["hgs","guide","extension-submit"],
            "repository":"ufna/zerus-extensions","registry":"catalog/publishers.json",
            "registration":"A new publisher needs a separate namespace grant PR before submitting a package.",
            "listing":"catalog/NAMESPACE/listings/PACKAGE.json",
            "listingGuide":"catalog/LISTINGS.md",
            "listingFields":{
                "schema":1,"id":"manifest.id","version":"manifest.version",
                "defaultLocale":"One key from locales","locales":"Map locale to name, description and dataUse.",
                "license":"Actual license identifier","support":"Public HTTPS support URL",
                "history":"Newest first. Prepend version and summary. Keep at most 16 entries."
            },
            "prepare":["python3","-B","tools/submit.py","../proposal.json","../listing.json"],
            "prepareFrom":"Clean trusted checkout of the catalog repository. Keep both inputs outside it.",
            "withdraw":["python3","-B","tools/withdraw.py","PACKAGE_ID","--digest","CURRENT_DIGEST"],
            "withdrawGuide":"WITHDRAW.md",
            "withdrawal":"From a clean trusted catalog checkout, pin the current offered package digest. Prepare a PR withdrawing all offered versions of that ID and removing its listing. Preserve other packages.",
            "preflight":["python3","-B","catalog/review.py","--head","SHA","--actor","LOGIN","--actor-id","ID","--hgs","ABS"],
            "verify":["python3","-B","catalog/review.py","--pr","NUMBER","--hgs","ABS"],
            "trust":"Run from trusted upstream main with the proposal commit fetched. Preflight cannot grant approval.",
            "independentReview":true
        },
        "fleet":{
            "apiVersion":1,"guide":["hgs","guide","extension-fleet"],"readOnly":true,"compatibilityOnly":true,
            "snapshot":"fleet snapshot DEVICE","profileSchema":2,
            "compare":"fleet compare PROFILE FLEET [--page N SHA]",
            "plan":"fleet plan PROFILE FLEET GROUP",
            "maxDevices":256,"pageSize":16,"maxPilot":16,"maxAgeSeconds":86400,
        },
        "index":{
            "apiVersion":1,"guide":["hgs","guide","extension-index"],"repository":"ufna/zerus",
            "reviewedPublication":"catalog/publish.py","operator":"catalog/pages.py",
            "sign":"index sign ROOT --key INDEX_PUB --expect-sha256 ROOT_SHA --signer ABS",
            "verify":"index verify FILE INDEX_PUB [PREVIOUS_SEQUENCE PREVIOUS_SHA]",
            "prior":"index prior FILE INDEX_PUB SEQUENCE SHA",
            "historyOnly":"An exact prior checkpoint can be expired. Never use it to authorize an install.",
            "page":"index page FILE INDEX_PUB SEQUENCE SHA SECTION PAGE",
            "sections":["offers","withdrawals","history"],"firstPage":1,"pageSize":zerus_extension_contract::INDEX_PAGE_SIZE,
            "maxPublishers":zerus_extension_contract::MAX_INDEX_PUBLISHERS,"maxItemsPerSection":zerus_extension_contract::MAX_INDEX_ITEMS,
            "checkpoint":"Keep one exact signed file hash and sequence per trusted source and key. Never advance on a partial read.",
            "authority":"Publisher keys are independently trusted. Frozen and retired listings are for audit only."
        },
        "incidents":{
            "apiVersion":1,"help":["hgs","extension","incidents","--help"],
            "actions":["status","sign","seal","review","apply"],"maxEvents":128,
            "root":"two independently trusted operator and reviewer keys",
            "commit":"reviewed file SHA-256 and exact package revision",
            "recovery":"read status after an uncertain result, never replay"
        },
        "delivery":{
            "apiVersion":1,"guide":["hgs","guide","extension-delivery"],
            "prefix":["hgs","extension"],
            "fixedArgumentOrder":true,
            "fileDigest":"digest FILE",
            "sign":"sign CATALOG --namespace NS --key PUB --sequence N --issued-at START --expires-at END --expect-sha256 SHA --signer ABS",
            "publish":"publish SIGNED DIR --namespace NS --key PUB --expect-sha256 SHA",
            "upload":"publish SIGNED --publisher ABS --namespace NS --key PUB --expect-sha256 SHA",
            "desktop":["installed","install FILE ID --digest HEX --revision R","update FILE ID --digest HEX --revision R --current OLD_HEX","enable ID --digest HEX --revision R","disable ID --digest HEX --revision R"],
            "signedInput":"Append --key PUB --expect-sha256 SHA for a numbered signed catalog instead of a manifest.",
            "signedUpdate":"update SIGNED ID --digest HEX --revision R --current OLD_HEX --key PUB --expect-sha256 SHA",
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
    });
    report["widget"] = json!({
        "query":Widget::QUERY, "placements":Widget::PLACEMENTS,
        "layout":"Choose one or both placements once each. The inspector shows the first row and the tab shows all rows. The contribution ID is a local command that cycles views in order.",
        "text":"Use trimmed, nonblank Unicode for title, view name and row label. Exclude controls, U+200B–200F, U+2028–202E, U+2060–206F and U+FEFF.",
        "maxTextChars":Widget::MAX_TEXT_CHARS,"maxViews":Widget::MAX_VIEWS,
        "maxRowsPerView":Widget::MAX_ROWS,"maxKindsPerList":Widget::MAX_KINDS,
        "views":"Use distinct names and distinct row labels within each view. All arrays must be nonempty.",
        "count":"Sum a list of distinct activity.kinds. Kinds may recur in different rows.",
        "of":"Optional list of distinct activity.kinds containing every count kind. Show count as a percentage of the total of this list. A zero denominator gives null percent.",
        "example":"examples.widget"
    });
    Ok(report)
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
