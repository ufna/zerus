//! Native approval for one session operator. The display bridge is not a
//! scheduler. Each tick is a separate, bounded exchange on a blocking worker.
use super::*;
use std::collections::BTreeSet;
use std::sync::Mutex;
use tauri::Manager;
use zerus_client_core::{ComputerId, MachineMeta};

mod targets;

const MAX_TARGETS: usize = 16;
const RESULT_TEXT_BYTES: u64 = 384;
const DOCUMENT_BYTES: u64 = 65_536;
const DEFAULT_OPERATION_LIMIT: u64 = 128;

// Use the pinned inventory for both the dialog and the operator's acknowledgement.
// The management channel carries numbers as strings. Keep legacy requests exact.
fn acknowledge_operations(request: &mut Value, session: &Value) -> Result<u64> {
    let Some(value) = session.get("operationLimit") else {
        return Ok(DEFAULT_OPERATION_LIMIT);
    };
    let limit = value
        .as_u64()
        .filter(|n| (1..=10_000).contains(n))
        .ok_or("invalid")?;
    if limit != DEFAULT_OPERATION_LIMIT {
        request["operationLimit"] = json!(limit.to_string());
    }
    Ok(limit)
}

// Only the inventory for the pinned program can request this disclosure.
// The renderer supplies neither the limit nor its acknowledgement.
fn result_notice(session: &Value) -> Result<Option<String>> {
    let Some(value) = session.get("resultTextBytes") else {
        return Ok(None);
    };
    if value.as_u64() != Some(RESULT_TEXT_BYTES) {
        return Err("invalid");
    }
    Ok(Some(render(&text!(
        "Agents can include a short note (up to %1 bytes) with a result. This provider can save these notes and forward them to other agents without asking again.",
        RESULT_TEXT_BYTES.to_string()
    ))))
}

// Only an accepted review sends this request. Notes keep their original
// enable-only acknowledgement. Documents and interrupts require one on
// each renewal too, including a retry of an interrupted renewal.
fn acknowledge_permissions(request: &mut Value, session: &Value) -> Result<Option<String>> {
    let mut notice = result_notice(session)?;
    let notes = notice.is_some();
    let interrupt = session.get("interrupt");
    if let Some(value) = interrupt {
        let authorizing = matches!(request["op"].as_str(), Some("enable" | "renew"));
        if !authorizing || value.as_u64() != Some(1) {
            return Err("invalid");
        }
    }
    if let Some(value) = session.get("documentBytes") {
        if value.as_u64() != Some(DOCUMENT_BYTES) {
            return Err("invalid");
        }
        let documents = render(&text!(
            "Assignments and replies can each include up to %1 KiB of text. This provider can save the text and share it with other agents without asking again.",
            (DOCUMENT_BYTES / 1024).to_string()
        ));
        notice = Some(with_notice(documents, notice.as_deref()));
        request["documentBytes"] = json!(DOCUMENT_BYTES.to_string());
    }
    if notes && request["op"] == "enable" {
        request["resultTextBytes"] = json!(RESULT_TEXT_BYTES.to_string());
    }
    if interrupt.is_some() {
        let warning = render(&text!("This provider can request an interruption without asking again. Zerus checks that its message started the current Codex turn and sends Escape at most once to that terminal. New input just after the check can change which turn receives it. Each attempt uses one operation. The session stays open."));
        notice = Some(with_notice(warning, notice.as_deref()));
        request["interrupt"] = json!("1");
    }
    Ok(notice)
}

pub(super) fn valid_selection(value: &Value) -> bool {
    targets::parse(value).is_ok()
}

pub(super) fn check_renewable(row: &Value) -> Result<()> {
    match (row["session"]["phase"].as_str(), row["enabled"].as_bool()) {
        (Some("active"), Some(true)) | (Some("renewing"), Some(false)) => Ok(()),
        _ => Err("stale"),
    }
}

fn renewal_slots(session: &Value) -> Result<Vec<String>> {
    let count = session["targets"]
        .as_u64()
        .filter(|n| (1..=MAX_TARGETS as u64).contains(n))
        .ok_or("store")? as usize;
    let here = render(&text!("This computer"));
    // Older single-computer approvals have no placement array. The operator
    // verifies that every such slot belongs to a local Codex session.
    let Some(placements) = session.get("placements") else {
        let label = render(&text!("Agent sessions (%1)", count.to_string()));
        return Ok(vec![format!("{label} — Codex — {here}")]);
    };
    let rows = placements
        .as_array()
        .filter(|v| v.len() == count)
        .ok_or("store")?;
    let mut computers = BTreeSet::new();
    let mut slots = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let fields = row.as_object().ok_or("store")?;
        let existing = fields.get("name");
        if fields.len() != 2 + usize::from(existing.is_some()) {
            return Err("store");
        }
        let agent = match row["agent"].as_str() {
            Some("codex") => "Codex",
            Some("claude") => "Claude",
            Some("kimi") if existing.is_some() => "Kimi",
            _ => return Err("store"),
        };
        let alias = row["computer"].as_str().ok_or("store")?;
        if !alias.is_empty()
            && (alias.len() > 63
                || !alias.as_bytes()[0].is_ascii_alphanumeric()
                || !alias
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')))
        {
            return Err("store");
        }
        computers.insert(alias);
        if computers.len() > 4 {
            return Err("store");
        }
        let computer = if alias.is_empty() {
            here.as_str()
        } else {
            alias
        };
        let mut line = format!("{}. {agent} — {computer}", index + 1);
        if let Some(name) = existing {
            let prefix = format!("{}/", row["agent"].as_str().ok_or("store")?);
            let name = name
                .as_str()
                .filter(|s| {
                    s.starts_with(&prefix)
                        && s.len() <= 512
                        && !s.chars().any(crate::provider_views::forbidden)
                })
                .ok_or("store")?;
            line.push_str(&format!(
                " — {}\n{name}",
                render(&text!("Existing session"))
            ));
        }
        slots.push(line);
    }
    Ok(slots)
}

fn deadline(timestamp: i64) -> Result<String> {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S %:z")
                .to_string()
        })
        .ok_or("store")
}

// Only the embedded operator supplies access state. Retrying a partially
// extended grant always reviews the same deadline, including after restart.
fn renewal(request: &mut Value, session: &Value, now: i64) -> Result<Vec<String>> {
    let previous = session["expires"]
        .as_i64()
        .filter(|end| *end > now)
        .ok_or("stale")?;
    let latest = now.checked_add(86400).ok_or("stale")?;
    let expires = match (session["phase"].as_str(), session.get("renewUntil")) {
        (Some("active"), None) => latest,
        (Some("renewing"), Some(until)) => until.as_i64().ok_or("store")?,
        _ => return Err("stale"),
    };
    if expires <= previous || expires > latest {
        return Err("stale");
    }
    let slots = renewal_slots(session)?;
    let current = render(&text!("Current deadline %1", deadline(previous)?));
    let proposed = render(&text!("Proposed deadline %1", deadline(expires)?));
    let notice = acknowledge_permissions(request, session)?;
    let limit = acknowledge_operations(request, session)?;
    let scope = render(&text!("Only the deadline changes. The same sessions, computers and permissions stay in place. The combined limit of %1 for launches and messages does not reset.", limit.to_string()));
    let risk = render(&text!("This provider can start agents and send instructions without asking again. Agents use normal account permissions and can act outside the selected folders."));
    let servers = render(&text!(
        "If you selected a model server, prompts and project data can still go to that server."
    ));
    let partial = render(&text!("If the extension is interrupted, new work pauses. Some computers may already allow access until the new deadline. Finish the extension or disable access."));
    let context = with_notice(
        format!("{current}\n{proposed}\n\n{scope}\n\n{risk}\n{servers}\n\n{partial}"),
        notice.as_deref(),
    );
    let mut pages = Vec::new();
    let mut lines = String::new();
    let mut count = 0;
    for slot in slots {
        if count == 4 || (!lines.is_empty() && lines.chars().count() + slot.chars().count() > 640) {
            pages.push(format!("{lines}\n{context}"));
            lines.clear();
            count = 0;
        }
        lines.push_str(&slot);
        lines.push('\n');
        count += 1;
    }
    pages.push(format!("{lines}\n{context}"));
    request["previous"] = json!(previous.to_string());
    request["expires"] = json!(expires.to_string());
    Ok(pages)
}

fn live_peer(app: &AppHandle, alias: &str) -> Option<MachineMeta> {
    app.try_state::<crate::commands::AppState>()?
        .pump()
        .live_machine(&ComputerId::from(alias))
}

static RUNNING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn folder(path: PathBuf) -> Result<(Value, fs::File)> {
    let dir = path.to_str().ok_or("invalid")?;
    if !path.is_absolute() || dir.chars().any(|c| {
        c.is_control() || (c != ' ' && c.is_whitespace()) || matches!(c, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    }) || dir.len() > 4096 || path.canonicalize().map_err(|_| "invalid")?.as_os_str() != path.as_os_str() {
        return Err("invalid");
    }
    // Keep the selected object alive through owner admission. A new
    // directory at the same name cannot reuse its inode during review.
    let handle = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|_| "invalid")?;
    let info = handle.metadata().map_err(|_| "invalid")?;
    if path.canonicalize().map_err(|_| "invalid")?.as_os_str() != path.as_os_str() {
        return Err("invalid");
    }
    Ok((
        json!({"folder":dir, "device":info.dev().to_string(), "inode":info.ino().to_string()}),
        handle,
    ))
}

fn operation_notice(limit: u64) -> String {
    render(&text!("The combined limit for launches and messages is %1 over 24 hours. Disable the extension to stop new work. Existing sessions stay open.", limit.to_string()))
}

fn local_review(count: u64, folder: &str, limit: u64, notice: Option<&str>) -> String {
    let line = render(&text!("New local Codex sessions"));
    let risk = render(&text!("This Python extension can start agents and send them instructions without asking again. Agents use your current defaults and normal account permissions. They can act outside this folder."));
    let limit = operation_notice(limit);
    with_notice(
        format!("{line} — {count}\n{folder}\n\n{risk}\n\n{limit}"),
        notice,
    )
}

pub(super) fn review(
    app: &AppHandle,
    mut request: Value,
    digest: &str,
    session: &Value,
    remove: bool,
) -> Result<Option<(Value, Vec<fs::File>)>> {
    let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
    let id = request["id"].as_str().ok_or("invalid")?.to_owned();
    let mut held = Vec::new();
    let lookup = |alias: &str, session: &str| {
        app.try_state::<crate::commands::AppState>()?
            .pump()
            .row_for_session(alias, session)
    };
    let mut selection = None;
    let renew = request["op"] == "renew";
    let (title, pages, accept) = if remove {
        if !matches!(session["phase"].as_str(), Some("ready" | "ended")) {
            return Err("stale");
        }
        (text!("Uninstall this session provider?"),
         vec![render(&text!("Zerus removes this program, its tool connection and the last tool action shown here. Check any unknown result first. Private session records, agent conversations and the original file stay on this computer."))],
         text!("Uninstall"))
    } else if renew {
        let pages = renewal(&mut request, session, chrono::Utc::now().timestamp())?;
        (
            text!("Extend session access?"),
            pages,
            text!("Extend access"),
        )
    } else {
        if session["phase"] != "ready" {
            return Err("stale");
        }
        let notice = acknowledge_permissions(&mut request, session)?;
        let limit = acknowledge_operations(&mut request, session)?;
        let count = session["targets"]
            .as_u64()
            .filter(|n| (1..=MAX_TARGETS as u64).contains(n))
            .ok_or("invalid")?;
        if let Some(raw) = request
            .as_object_mut()
            .and_then(|body| body.remove("targets"))
        {
            let mut plan = targets::parse(&raw)?;
            if plan.len() as u64 != count {
                return Err("invalid");
            }
            targets::verify(&plan, |alias| live_peer(app, alias))?;
            targets::verify_servers(&plan)?;
            targets::bind(&mut plan, lookup, &mut held)?;
            selection = Some(plan);
        }
        let local = if selection
            .as_ref()
            .is_none_or(|plan| plan.iter().any(targets::Target::shared_local))
        {
            let prompt = if selection
                .as_ref()
                .is_some_and(|plan| plan.iter().any(|t| t.local() && !t.shared_local()))
            {
                text!("Choose the shared folder on this computer")
            } else if selection.is_some() {
                text!("Choose a working folder on this computer")
            } else {
                text!("Choose a working folder for new sessions")
            };
            let Some(file) = app
                .dialog()
                .file()
                .set_title(render(&prompt))
                .set_parent(&window)
                .blocking_pick_folder()
            else {
                return Ok(None);
            };
            let (scope, handle) = folder(file.into_path().map_err(|_| "invalid")?)?;
            held.push(handle);
            Some(scope)
        } else {
            None
        };
        let (scope, pages) = if let Some(plan) = &mut selection {
            let pick = |number: usize| {
                let prompt = text!("Choose a folder for session %1", number.to_string());
                app.dialog()
                    .file()
                    .set_title(render(&prompt))
                    .set_parent(&window)
                    .blocking_pick_folder()
                    .map(|file| file.into_path().map_err(|_| "invalid"))
                    .transpose()
            };
            if !targets::pick_individual(plan, pick, &mut held)? {
                return Ok(None);
            }
            targets::confirmed_scope(plan, local.as_ref(), limit, notice.as_deref())?
        } else {
            let scope = local.ok_or("invalid")?;
            let folder = scope["folder"].as_str().ok_or("invalid")?;
            let page = local_review(count, folder, limit, notice.as_deref());
            (scope, vec![page])
        };
        request["scope"] = scope;
        (
            if selection
                .as_ref()
                .is_some_and(|p| p.iter().any(targets::Target::reusing))
            {
                text!("Allow this extension to use the selected sessions?")
            } else {
                text!("Allow this extension to use new sessions?")
            },
            pages,
            text!("Trust and enable"),
        )
    };
    // Keep every selected session visible. Only the last page can grant
    // access, and all identities are checked again after that decision.
    for (index, message) in pages.iter().enumerate() {
        let last = index + 1 == pages.len();
        let page = if pages.len() == 1 {
            String::new()
        } else {
            format!("  ({}/{})", index + 1, pages.len())
        };
        let confirmed = app
            .dialog()
            .message(format!("{id}{page}\n\n{message}\n\nSHA-256\n{digest}"))
            .title(render(&title))
            .parent(&window)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                if last {
                    render(&accept)
                } else {
                    render(&text!("Next"))
                },
                render(&text!("Cancel")),
            ))
            .blocking_show();
        if !confirmed || crate::main_window(app).is_none() {
            return Ok(None);
        }
    }
    if let Some(plan) = &mut selection {
        targets::verify(plan, |alias| live_peer(app, alias))?;
        targets::verify_servers(plan)?;
        targets::bind(plan, lookup, &mut Vec::new())?;
    }
    Ok(Some((request, held)))
}

fn with_notice(message: String, notice: Option<&str>) -> String {
    match notice {
        Some(text) => format!("{text}\n\n{message}"),
        None => message,
    }
}

#[test]
fn renewal_shows_original_scope_and_retries_the_exact_deadline() {
    let now = 1_800_000_000_i64;
    let previous = now + 600;
    let next = now + 86400;
    let mut row = json!({"enabled":true, "session":{
        "targets":3, "phase":"active", "expires":previous, "resultTextBytes":384,
        "placements":[{"agent":"codex","computer":""},{"agent":"claude","computer":"desktop"},
          {"agent":"kimi","computer":"work","name":"kimi/existing"}]
    }});
    let base = json!({"op":"renew","id":"example.renew","generation":"a".repeat(32),"digest":"b".repeat(64)});
    let mut request = base.clone();
    assert_eq!(check_renewable(&row), Ok(()));
    let pages = renewal(&mut request, &row["session"], now).unwrap();
    assert_eq!(pages.len(), 1);
    assert!(pages[0].contains(&render(&text!(
        "If you selected a model server, prompts and project data can still go to that server."
    ))));
    for label in [
        "Codex",
        "Claude",
        "desktop",
        "work",
        "kimi/existing",
        "128",
        "384",
    ] {
        assert!(pages[0].contains(label));
    }
    for stamp in [previous, next] {
        assert!(pages[0].contains(&deadline(stamp).unwrap()));
    }
    assert_eq!(
        request,
        json!({"op":"renew","id":"example.renew","generation":"a".repeat(32),
        "digest":"b".repeat(64),"previous":previous.to_string(),"expires":next.to_string()})
    );
    row["session"]["phase"] = json!("renewing");
    row["session"]["renewUntil"] = json!(next);
    assert_eq!(check_renewable(&row), Err("stale"));
    row["enabled"] = json!(false);
    assert_eq!(check_renewable(&row), Ok(()));
    let mut retry = base;
    assert_eq!(
        renewal(&mut retry, &row["session"], now + 120).unwrap(),
        pages
    );
    assert_eq!(retry, request);
    assert_eq!(renewal(&mut retry, &row["session"], previous), Err("stale"));
}

#[test]
fn renewal_refuses_inactive_invalid_and_nonextending_approvals() {
    let now = 1_800_000_000_i64;
    for row in [
        json!({"enabled":true}),
        json!({"enabled":false,"session":{"phase":"active"}}),
        json!({"enabled":false,"session":{"phase":"expired"}}),
        json!({"enabled":false,"session":{"phase":"closing"}}),
    ] {
        assert_eq!(check_renewable(&row), Err("stale"));
    }
    for session in [
        json!({"targets":1,"phase":"active","expires":now}),
        json!({"targets":1,"phase":"active","expires":now+86400}),
        json!({"targets":1,"phase":"active","expires":now+2,"renewUntil":now+5}),
        json!({"targets":1,"phase":"renewing","expires":now+2}),
        json!({"targets":1,"phase":"renewing","expires":now+2,"renewUntil":now+2}),
        json!({"targets":1,"phase":"renewing","expires":now+2,"renewUntil":now+86401}),
        json!({"targets":2,"phase":"active","expires":now+2,"placements":[]}),
        json!({"targets":1,"phase":"active","expires":now+2,"placements":[
            {"agent":"codex","computer":"","name":"codex/bad\u{202e}"}]}),
    ] {
        let mut request = json!({"op":"renew"});
        assert!(renewal(&mut request, &session, now).is_err());
        assert_eq!(request, json!({"op":"renew"}));
    }
    let legacy = json!({"targets":3,"phase":"active","expires":now+2});
    let pages = renewal(&mut json!({}), &legacy, now).unwrap();
    assert!(pages[0].contains("Codex") && pages[0].contains("(3)"));
    let slots: Vec<_> = (1..=16)
        .map(|i| {
            let name = format!("codex/{}-{i}", "x".repeat(500));
            json!({"agent":"codex", "computer":"desk", "name":name})
        })
        .collect();
    let session = json!({"targets":16,"phase":"active","expires":now+2,"placements":slots});
    let pages = renewal(&mut json!({}), &session, now).unwrap();
    assert_eq!(pages.len(), 16);
    assert!(pages[15].contains(slots[15]["name"].as_str().unwrap()));
}

#[test]
fn operation_limits_match_the_inventory_on_enable_and_renewal() {
    let now = 1_800_000_000;
    for (limit, value) in [
        (128, None),
        (128, Some(128)),
        (1, Some(1)),
        (512, Some(512)),
        (10_000, Some(10_000)),
    ] {
        let mut session = json!({"phase":"active","targets":3,"expires":now+30});
        if let Some(value) = value {
            session["operationLimit"] = json!(value);
        }
        let mut enable = json!({"op":"enable"});
        let approved = acknowledge_operations(&mut enable, &session).unwrap();
        assert_eq!(approved, limit);
        let local = local_review(3, "/example", approved, None);
        let mut renew = json!({"op":"renew"});
        let pages = renewal(&mut renew, &session, now).unwrap();
        for request in [&enable, &renew] {
            let expected = (limit != 128).then(|| json!(limit.to_string()));
            assert_eq!(request.get("operationLimit"), expected.as_ref());
        }
        for text in pages.iter().chain([&local]) {
            assert!(text.contains(&limit.to_string()) && !text.contains("%1"));
            assert_eq!(text.contains("128"), limit == 128);
        }
        session["phase"] = json!("renewing");
        session["renewUntil"] = json!(now + 86400);
        let mut retry = json!({"op":"renew"});
        assert_eq!(renewal(&mut retry, &session, now + 1).unwrap(), pages);
        assert_eq!(retry, renew);
    }
}

#[test]
fn malformed_inventory_limits_cannot_authorize_access() {
    for bad in [
        json!(null),
        json!(false),
        json!("512"),
        json!(0),
        json!(-1),
        json!(128.0),
        json!(10_001),
        json!([]),
        json!({}),
    ] {
        let session = json!({"phase":"active","targets":1,"expires":600,"operationLimit":bad});
        let mut enable = json!({"op":"enable"});
        assert_eq!(
            acknowledge_operations(&mut enable, &session),
            Err("invalid")
        );
        assert_eq!(enable, json!({"op":"enable"}));
        let mut renew = json!({"op":"renew"});
        assert_eq!(renewal(&mut renew, &session, 300), Err("invalid"));
        assert_eq!(renew, json!({"op":"renew"}));
    }
}

#[test]
fn notes_are_opt_in_by_exact_native_limit_only() {
    assert_eq!(result_notice(&json!({"targets": 3})), Ok(None));
    for bad in [
        json!("384"),
        json!(null),
        json!(false),
        json!(0),
        json!(384.0),
        json!(385),
    ] {
        assert_eq!(
            result_notice(&json!({"resultTextBytes": bad})),
            Err("invalid")
        );
    }
    let notice = result_notice(&json!({"resultTextBytes":384}))
        .unwrap()
        .unwrap();
    assert!(notice.contains("384") && !notice.contains("%1"));
    assert_eq!(with_notice("Folder".into(), None), "Folder");
    assert_eq!(
        with_notice("Folder".into(), Some(&notice)),
        format!("{notice}\n\nFolder")
    );
}

#[test]
fn document_review_and_acknowledgement_are_independent_of_result_notes() {
    for (documents, notes) in [(true, false), (true, true), (false, true), (false, false)] {
        let mut session = json!({"phase":"active","targets":1,"expires":600});
        if documents {
            session["documentBytes"] = json!(65536);
        }
        if notes {
            session["resultTextBytes"] = json!(384);
        }
        let mut enable = json!({"op":"enable"});
        let notice = acknowledge_permissions(&mut enable, &session).unwrap();
        let local = local_review(1, "/example", 128, notice.as_deref());
        let mut renew = json!({"op":"renew"});
        let pages = renewal(&mut renew, &session, 300).unwrap();
        for request in [&enable, &renew] {
            let expected = documents.then(|| json!("65536"));
            assert_eq!(request.get("documentBytes"), expected.as_ref());
        }
        assert_eq!(
            enable.get("resultTextBytes"),
            notes.then(|| json!("384")).as_ref()
        );
        assert!(renew.get("resultTextBytes").is_none());
        for page in pages.iter().chain([&local]) {
            assert_eq!(page.contains("384"), notes);
            assert_eq!(page.contains("64 "), documents);
            assert!(!page.contains("%1"));
        }
        session["phase"] = json!("renewing");
        session["renewUntil"] = json!(86700);
        let mut retry = json!({"op":"renew"});
        assert_eq!(renewal(&mut retry, &session, 301).unwrap(), pages);
        assert_eq!(retry, renew);
    }
}

#[test]
fn document_limits_must_come_from_the_checked_inventory() {
    for op in ["enable", "renew"] {
        for supplied in [json!("65536"), json!(65536)] {
            let forged = json!({"op":op,"id":"example.probe","generation":"c".repeat(32),
                "documentBytes":supplied});
            assert_eq!(super::validate(&forged), Err("invalid"));
        }
    }
    for bad in [
        json!("65536"),
        json!(null),
        json!(false),
        json!(0),
        json!(65535),
        json!(65536.0),
        json!(65537),
    ] {
        let session = json!({"phase":"active","targets":1,"expires":600,
            "resultTextBytes":384,"documentBytes":bad});
        let mut enable = json!({"op":"enable"});
        assert_eq!(
            acknowledge_permissions(&mut enable, &session),
            Err("invalid")
        );
        assert_eq!(enable, json!({"op":"enable"}));
        let mut renew = json!({"op":"renew"});
        assert_eq!(renewal(&mut renew, &session, 300), Err("invalid"));
        assert_eq!(renew, json!({"op":"renew"}));
    }
}

#[test]
fn interrupt_requires_the_pinned_permission_on_enable_and_every_renewal_page() {
    let mut session = json!({"phase":"active","targets":5,"expires":600,
        "operationLimit":512,"documentBytes":65536,"resultTextBytes":384,
        "placements":[{"agent":"codex","computer":"","name":"codex/one"},
                      {"agent":"claude","computer":""},{"agent":"codex","computer":"desk"},
                      {"agent":"codex","computer":""},{"agent":"codex","computer":""}]});
    for permitted in [false, true] {
        if permitted {
            session["interrupt"] = json!(1);
        }
        let mut enable = json!({"op":"enable"});
        let notice = acknowledge_permissions(&mut enable, &session).unwrap();
        let limit = acknowledge_operations(&mut enable, &session).unwrap();
        let local = local_review(5, "/example", limit, notice.as_deref());
        let mut renew = json!({"op":"renew"});
        let pages = renewal(&mut renew, &session, 300).unwrap();
        assert_eq!(pages.len(), 2);
        for request in [&enable, &renew] {
            assert_eq!(
                request.get("interrupt"),
                permitted.then(|| json!("1")).as_ref()
            );
        }
        for page in pages.iter().chain([&local]) {
            assert_eq!(page.contains("Escape"), permitted);
            assert!(page.contains("512") && page.contains("64 ") && page.contains("384"));
        }
        let mut partial = session.clone();
        partial["phase"] = json!("renewing");
        partial["renewUntil"] = json!(86700);
        let mut retry = json!({"op":"renew"});
        assert_eq!(renewal(&mut retry, &partial, 301).unwrap(), pages);
        assert_eq!(retry, renew);
    }
}

#[test]
fn only_the_inventory_can_request_interrupts() {
    for op in ["enable", "renew"] {
        for supplied in [json!(true), json!("1"), json!(1)] {
            let forged = json!({"op":op,"id":"example.probe","generation":"c".repeat(32),
                "interrupt":supplied});
            assert_eq!(super::validate(&forged), Err("invalid"));
        }
        for bad in [
            json!("1"),
            json!(true),
            json!(false),
            json!(null),
            json!(0),
            json!(1.0),
            json!(2),
            json!([]),
            json!({}),
        ] {
            let mut req = json!({"op":op});
            let session = json!({"interrupt":bad,"documentBytes":65536});
            assert_eq!(acknowledge_permissions(&mut req, &session), Err("invalid"));
            assert_eq!(req, json!({"op":op}));
        }
    }
    let forged = json!({"op":"enable","id":"example.probe","generation":"c".repeat(32),
        "targets":[{"agent":"codex","computer":"","interrupt":true}]});
    assert_eq!(super::validate(&forged), Err("invalid"));
}

#[test]
fn selected_directory_identity_survives_replacement() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("selected");
    fs::create_dir(&path).unwrap();
    let (scope, handle) = folder(path.clone()).unwrap();
    fs::remove_dir(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(scope["inode"], handle.metadata().unwrap().ino().to_string());
    assert_ne!(scope["inode"], path.metadata().unwrap().ino().to_string());
    let alias = temp.path().join("alias");
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    assert!(folder(alias).is_err());
}

struct Guard(String);
impl Drop for Guard {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

pub(super) fn supervise(root: &Path, list: &Value) {
    let Some(rows) = list["providers"].as_array() else {
        return;
    };
    for row in rows.iter().take(4) {
        if row["session"]["phase"] != "active" || row["enabled"] != true {
            continue;
        }
        let Some(pin) = row["generation"].as_str().filter(|s| hex(s, 32)) else {
            continue;
        };
        if !RUNNING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(pin.to_owned())
        {
            continue;
        }
        let guard = Guard(pin.to_owned());
        let tick = json!({"op":"tick","id":row["id"],"generation":pin});
        let root = root.to_path_buf();
        tauri::async_runtime::spawn(async move {
            let _guard = guard;
            let mut delay = 1;
            loop {
                // Yield to control and display requests. Never share their
                // semaphore with owner IO. The operator rechecks the grant
                // at reservation and again at the actual owner admission.
                let path = root.clone();
                let request = tick.clone();
                let outcome = tokio::task::spawn_blocking(move || exchange(&path, &request)).await;
                delay = match outcome {
                    Ok(Err("stale")) => break,
                    Ok(Ok(reply)) if reply["idle"] == false => 2,
                    Ok(Ok(_)) => 8,
                    _ => (delay * 2).min(60),
                };
                tokio::time::sleep(Duration::from_secs(delay)).await;
            }
        });
    }
}
