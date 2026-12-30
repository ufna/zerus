//! An installed live desktop owns the profile, migration and package writer.
//! Delegate only one exact action and never retry an uncertain write.
use super::{
    delivery::{hex, issue, number, sha, string, usage, Result},
    input,
};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;
use zerus_client_core::{
    actions::{Exit, Invocation},
    run::run_isolated_limited,
};
use zerus_extension_contract::{MAX_BYTES, MAX_CATALOG_BYTES, MAX_ID_BYTES};

fn missing() -> Value {
    issue(
        "desktop",
        "Install a matching Zerus desktop with extension operation API 1 on this computer.",
    )
}

fn unknown(request: &Value) -> Value {
    if request["action"] == "board" {
        return super::board::recovery("unknown", request);
    }
    issue(
        "unknown",
        "The desktop did not confirm the result. Inspect installed packages before any retry.",
    )
}

fn desktop() -> Result<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = crate::platform::home()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        #[cfg(target_os = "macos")]
        for root in [home.join("Applications"), PathBuf::from("/Applications")] {
            for bundle in ["hgs-tray.app", "Zerus.app"] {
                paths.push(root.join(bundle).join("Contents/MacOS/hgs-tray"));
            }
        }
        #[cfg(windows)]
        paths.push(
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join("AppData/Local"))
                .join("Programs/Zerus/hgs-tray.exe"),
        );
        #[cfg(not(any(windows, target_os = "macos")))]
        paths.push(home.join(".local/bin/hgs-tray"));
    }
    if let Ok(cli) = std::env::current_exe() {
        paths.push(cli.with_file_name(if cfg!(windows) {
            "hgs-tray.exe"
        } else {
            "hgs-tray"
        }));
    }
    #[cfg(target_os = "linux")]
    paths.push(PathBuf::from("/usr/bin/hgs-tray"));
    paths
        .into_iter()
        .find(|p| p.is_absolute() && p.is_file())
        .ok_or_else(missing)
}

fn request(args: &[OsString]) -> Result<Value> {
    let [cmd, rest @ ..] = args else {
        return Err(usage());
    };
    let cmd = string(cmd)?;
    if cmd == "installed" && rest.is_empty() {
        return Ok(json!({"action":"list"}));
    }
    let (path, rest) = match (cmd, rest) {
        ("install" | "update", [path, rest @ ..]) => (Some(path), rest),
        ("enable" | "disable", rest) => (None, rest),
        _ => return Err(usage()),
    };
    let [id, d, digest, r, revision, extra @ ..] = rest else {
        return Err(usage());
    };
    let (id, digest) = (string(id)?, string(digest)?);
    let revision: u64 = number(revision)?;
    if d != "--digest"
        || r != "--revision"
        || !hex(digest, 64)
        || id.is_empty()
        || id.len() > MAX_ID_BYTES
        || revision >= (1u64 << 53)
    {
        return Err(usage());
    }
    let mut request = json!({"action":cmd,"id":id,"digest":digest,"revision":revision});
    let extra = if cmd == "update" {
        let [c, current, extra @ ..] = extra else {
            return Err(usage());
        };
        let current = string(current)?;
        if c != "--current" || !hex(current, 64) {
            return Err(usage());
        }
        request["current"] = json!(current);
        extra
    } else {
        extra
    };
    let Some(path) = path else {
        return if extra.is_empty() {
            Ok(request)
        } else {
            Err(usage())
        };
    };
    let proof = match extra {
        [] => None,
        [k, key, s, expected]
            if k == "--key"
                && s == "--expect-sha256"
                && hex(string(key)?, 64)
                && hex(string(expected)?, 64) =>
        {
            Some((string(key)?, string(expected)?))
        }
        _ => return Err(usage()),
    };
    let cap = if proof.is_some() {
        MAX_CATALOG_BYTES
    } else {
        MAX_BYTES
    };
    let text = input::file(path, cap).map_err(|_| {
        issue(
            "input",
            "Supply a UTF-8 manifest or a signed catalog with its key and file digest.",
        )
    })?;
    if let Some((key, pin)) = proof {
        if sha(&text) != pin {
            return Err(issue(
                "digest_mismatch",
                "The signed file has changed since review.",
            ));
        }
        request["publicKey"] = json!(key);
    }
    request["text"] = json!(text);
    Ok(request)
}

// A zero exit or a valid list from an older writer is insufficient.
// Check the requested postcondition before telling an agent it succeeded.
fn confirms(request: &Value, reply: &Value) -> bool {
    if request["action"] == "board" {
        return super::board::confirms(request, reply);
    }
    let (Some(revision), Some(rows)) = (reply["revision"].as_u64(), reply["packages"].as_array())
    else {
        return false;
    };
    let mut ids = std::collections::BTreeSet::new();
    if revision >= (1u64 << 53)
        || reply.get("error").is_some()
        || rows.iter().any(|row| {
            !row["id"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && ids.insert(id))
                || !row["digest"].as_str().is_some_and(|digest| hex(digest, 64))
                || !row["enabled"].is_boolean()
                || !row["compatible"].is_boolean()
                || !row["withdrawn"].is_boolean()
                || !row["permissions"].is_array()
                || !row["version"].is_string()
        })
    {
        return false;
    }
    if matches!(
        request["action"].as_str(),
        Some("incidents" | "incidentstatus")
    ) {
        return super::incidents::confirms(request, reply);
    }
    if request["action"] == "list" {
        return true;
    }
    let Some(row) = rows.iter().find(|row| row["id"] == request["id"]) else {
        return false;
    };
    if revision.checked_sub(1) != request["revision"].as_u64()
        || row["digest"] != request["digest"]
        || row["enabled"] != (request["action"] == "enable")
    {
        return false;
    }
    if request["action"] == "disable" {
        return true;
    }
    if row["compatible"] != true || row["withdrawn"] != false {
        return false;
    }
    if request["action"] == "enable" {
        return true;
    }
    if let Some(key) = request.get("publicKey") {
        let sequence = request["text"]
            .as_str()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .and_then(|edition| edition["sequence"].as_u64());
        &row["publisherKey"] == key
            && sequence.is_some()
            && row["publisherSequence"].as_u64() == sequence
    } else {
        row.get("publisherKey").is_none() && row.get("publisherSequence").is_none()
    }
}

pub(super) fn run(args: &[OsString]) -> Result<Value> {
    dispatch(request(args)?)
}

pub(super) fn dispatch(value: Value) -> Result<Value> {
    let program = desktop();
    #[cfg(windows)]
    let portable = if program.is_err() {
        crate::desktop::portable_frontend::PortableScope::extension_helper()
    } else {
        None
    };
    #[cfg(windows)]
    let program = program.or_else(|_| {
        portable
            .as_ref()
            .map(|pin| pin.path().to_owned())
            .ok_or_else(missing)
    });
    let program = program?;
    // Pass profile selectors, including replay refusals, without unrelated
    // session secrets or terminal configuration. Never substitute a home.
    let mut env = Vec::new();
    for k in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_DATA_HOME",
        // The qualification client also refuses implicit CLI profiles.
        #[cfg(not(feature = "bundled-workflows"))]
        "HGS_CONFIG_DIR",
        #[cfg(not(feature = "bundled-workflows"))]
        "HGS_STATE_DIR",
        "SystemRoot",
        "ZERUS_CLIENT_REPLAY",
    ] {
        match std::env::var(k) {
            Ok(v) => env.push((k, v)),
            Err(std::env::VarError::NotPresent) => {}
            Err(_) => return Err(missing()),
        }
    }
    let env = env
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect::<Vec<_>>();
    let call = Invocation {
        args: vec!["--extension-operation-v1".into()],
        stdin: Some(value.to_string().into_bytes()),
        timeout: Duration::from_secs(15),
        request_id: None,
    };
    // A synchronization page can contain 20 events and 20 projections,
    // including 12 stage labels in each. All other protocols keep their cap.
    let cap = if value["action"] == "board" {
        256 * 1024
    } else {
        64 * 1024
    };
    let (code, stdout) = match run_isolated_limited(&program, &call, &env, cap) {
        Ok(Exit::Code { code, stdout, .. }) => (code, stdout),
        Ok(Exit::StartFailed(_)) => return Err(missing()),
        _ => return Err(unknown(&value)),
    };
    let reply: Value = serde_json::from_slice(&stdout).map_err(|_| unknown(&value))?;
    if reply["apiVersion"] != 1 {
        return Err(unknown(&value));
    }
    match (code, reply["error"].as_str()) {
        (0, None) if confirms(&value, &reply) => Ok(reply),
        (1, Some(error)) => {
            let hint = match error {
                "busy" if value["action"] == "board" => "The package store is busy. This request did not reach the board. Read list again and review both revisions before a new decision.",
                "stale" if value["action"] == "board" => "Re-read installed and board list. Review both revisions and the active digest.",
                "conflict" if value["action"] == "board" => "Check task status, open builds and exact session binding. Inspect jobs by build ID or task receipts by requestId.",
                "permissions" if value["action"] == "board" => "Check the package, contribution, board credential and current role. Reviewers cannot approve their own reports.",
                "invalid" if value["action"] == "board" => "Check action, pins and required fields with hgs extension board --describe.",
                "stale" => "Run installed and review the current revision, version and digest.",
                "publisher" => "Check the trusted publisher key and signed edition. Never replace a different publisher.",
                "blocked" => "This exact copy is blocked by a safety decision. Read incidents status and choose a different release.",
                "withdrawn" => "This copy was withdrawn. Choose a safe update or review the notice in Zerus.",
                "sequence" | "version" => "Use a newer package version and, for signed updates, a newer edition.",
                "expired" => "Request a current signed edition.",
                "storage" if value["action"]=="board"=>return Err(super::board::recovery(error,&value)),
                "limit" if value["action"]=="board"=>"Check board capacity and current job limits before creating new work.",
                "storage" => "Read installed again. Check profile storage before any retry.",
                "invalid" | "incompatible" | "limit" | "permissions" => "Review the selected manifest, digest and APIs with this desktop.",
                _ => return Err(unknown(&value)),
            };
            Err(issue(error, hint))
        }
        _ => Err(unknown(&value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_board_outcomes_select_recovery_without_returning_secrets() {
        let id = "64a16552-2381-47af-b4aa-7fc274150045";
        let mut req = json!({"api":"board.tasks/1","id":"ember.board","packageRevision":2,
            "digest":"b".repeat(64),"action":"protect","requestId":id,"revision":0});
        let hint = |r: &Value| unknown(&json!({"action":"board","text":r.to_string()}));
        assert!(hint(&req)["hint"]
            .as_str()
            .unwrap()
            .contains("Board access"));
        req["action"] = json!("grant");
        req["role"] = json!("member");
        req["token"] = json!("d".repeat(64));
        let grant = hint(&req);
        assert!(grant["hint"].as_str().unwrap().contains("revoke"));
        assert!(!grant.to_string().contains(&"d".repeat(64)));
        req.as_object_mut().unwrap().remove("role");
        req["action"] = json!("job");
        req["task"] = json!("release");
        req["attempt"] = json!(1);
        req["stage"] = json!(1);
        req["job"] = json!({"op":"enqueue","recipe":"manifest/1","sha256":"c".repeat(64)});
        assert_eq!(hint(&req)["jobId"], id);
        req["job"] = json!({"op":"admit","revision":2,"id":"c4721c71-f000-4a43-8136-1715e51d1491"});
        let job = hint(&req);
        assert_eq!(job["jobId"], req["job"]["id"]);
        assert_eq!(job["requestId"], id);
        assert!(job["hint"].as_str().unwrap().contains("jobs"));
        assert!(!job.to_string().contains(&"d".repeat(64)));
    }

    #[test]
    fn only_a_matching_committed_package_confirms_a_write() {
        let key = "a".repeat(64);
        let digest = "f".repeat(64);
        let mut request = json!({"action":"install","id":"acme.focus","digest":digest,"revision":3,
            "publicKey":key,"text":r#"{"sequence":12}"#});
        let row = json!({"id":"acme.focus","digest":digest,"enabled":false,"permissions":[],
            "version":"1.0.0","compatible":true,"withdrawn":false,"publisherKey":key,"publisherSequence":12});
        let mut reply = json!({"revision":4,"packages":[row]});
        assert!(confirms(&request, &reply));
        for (field, invalid) in [
            ("id", json!("acme.other")),
            ("digest", json!("9".repeat(64))),
            ("enabled", json!(true)),
            ("publisherSequence", json!(11)),
            ("publisherKey", json!("b".repeat(64))),
            ("compatible", json!(false)),
            ("withdrawn", json!(true)),
        ] {
            let mut other = reply.clone();
            other["packages"][0][field] = invalid;
            assert!(!confirms(&request, &other), "{field}");
        }
        request["action"] = json!("enable");
        assert!(!confirms(&request, &reply));
        reply["packages"][0]["enabled"] = json!(true);
        assert!(confirms(&request, &reply));
        for stale in [
            json!({"revision":3,"packages":reply["packages"]}),
            json!({"revision":4,"packages":[]}),
            json!({"revision":4,"packages":[row,row]}),
        ] {
            assert!(!confirms(&request, &stale));
        }
    }
}
