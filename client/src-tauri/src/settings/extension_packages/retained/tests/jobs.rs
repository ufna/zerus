use super::*;

const MARKER: &[u8] = b"hgs analytics --json --activity-summary --job (activity-package-jobs-v1)";

fn request(input: &Value, action: &str) -> Value {
    let mut value = input.clone();
    value["action"] = json!(action);
    if action != "inspect" {
        value["token"] = json!("d".repeat(64));
    }
    value
}

fn report(input: &Value) -> Value {
    let mut value = response(input);
    value.as_object_mut().unwrap().remove("checkpoint");
    value["token"] = json!("e".repeat(64));
    value["status"] = json!("paused");
    value["reason"] = json!("budget");
    value["pages"] = json!(1);
    value
}

#[test]
fn all_job_commands_pin_the_selected_view_and_use_only_the_installed_manifest() {
    let (_dir, store, input) = fixture(GROUPED);
    for action in ["inspect", "start", "resume", "pause"] {
        let value = request(&input, action);
        let (selection, op) = Operation::job(value.clone()).unwrap();
        let mut output = report(&input);
        if action == "pause" {
            output["status"] = json!("pausing");
            output["reason"] = Value::Null;
        }
        let mut calls = 0;
        let result = execute(&store, selection, op, |call, cap| {
            calls += 1;
            if calls == 1 {
                assert_eq!(call.args, ["--help"]);
                assert!(call.stdin.is_none());
                return Ok(child(0, MARKER));
            }
            assert_eq!(
                call.args,
                ["analytics", "--json", "--activity-summary", "--job", action]
            );
            assert_eq!(cap, LIMIT);
            let mut view = json!({"run_id":"run","conversation_id":"active"});
            if action != "inspect" {
                view["expected"] = value["token"].clone();
            }
            let body = call.stdin.as_ref().unwrap();
            assert!(body.len() <= LIMIT);
            assert_eq!(
                serde_json::from_slice::<Value>(body).unwrap(),
                json!({
                    "schema":2, "name":input["name"], "session_id":input["session_id"], "view":view,
                    "package_json":serde_json::to_string(&Preview::parse(GROUPED).unwrap().manifest).unwrap()
                })
            );
            Ok(child(0, output.to_string().as_bytes()))
        });
        assert_eq!(result, Ok(output));
        assert_eq!(calls, 2);
    }
}

#[test]
fn page_and_mutations_are_separate_and_only_start_can_expect_idle() {
    let (_dir, _store, input) = fixture(GROUPED);
    for action in ["inspect", "start", "resume", "pause", "delete"] {
        let mut value = request(&input, action);
        assert!(Operation::page(value.clone()).is_err());
        value["token"] = json!("idle");
        assert_eq!(Operation::job(value.clone()).is_ok(), action == "start");
        value.as_object_mut().unwrap().remove("token");
        assert_eq!(Operation::job(value.clone()).is_ok(), action == "inspect");
        for token in [Value::Null, json!("A".repeat(64)), json!(1), json!("")] {
            value["token"] = token;
            assert!(Operation::job(value.clone()).is_err());
        }
    }
    for key in [
        "checkpoint",
        "package_json",
        "view",
        "job_id",
        "max_pages",
        "host",
    ] {
        let mut value = request(&input, "inspect");
        value[key] = Value::Null;
        assert!(Operation::job(value).is_err(), "{key}");
    }
}

#[test]
fn control_slot_stays_available_while_a_report_or_page_owns_the_data_slot() {
    let (_dir, _store, input) = fixture(GROUPED);
    let slot = |action| Operation::job(request(&input, action)).unwrap().1.slot();
    let data = reserve(slot("start"), false, false).unwrap();
    assert_eq!(reserve(slot("resume"), false, false).unwrap_err(), "busy");
    let (_, page) = Operation::page(input.clone()).unwrap();
    assert_eq!(reserve(page.slot(), false, false).unwrap_err(), "busy");
    let inspecting = reserve(slot("inspect"), false, false).unwrap();
    assert_eq!(reserve(slot("pause"), false, false).unwrap_err(), "busy");
    drop(inspecting);
    assert!(reserve(slot("pause"), false, false).is_ok());
    drop(data);
    assert!(reserve(page.slot(), false, false).is_ok());
}

#[test]
fn inspection_alone_can_see_idle_or_anonymous_foreign_status() {
    let (_dir, store, input) = fixture(GROUPED);
    let selection = Request::parse(input).unwrap();
    let manifest = selection.granted(&store).unwrap();
    let idle = json!({"schema":2,"scope":"retained_activity","status":"idle","token":"idle"});
    let other = json!({"schema":2,"scope":"retained_activity","status":"other","token":"a".repeat(64),"active":true});
    let check =
        |job: Job, data: &Value| job.project(&selection, &manifest, data.to_string().as_bytes());
    for safe in [idle, other] {
        assert_eq!(check(Job::Inspect, &safe), Ok(safe.clone()));
        assert_eq!(check(Job::Start("idle".into()), &safe), Err(UNAVAILABLE));
        assert_eq!(check(Job::Pause("a".repeat(64)), &safe), Err(UNAVAILABLE));
        for key in [
            "job_id",
            "name",
            "groups",
            "rows",
            "package_digest",
            "checkpoint",
        ] {
            let mut leak = safe.clone();
            leak[key] = json!("private");
            assert_eq!(check(Job::Inspect, &leak), Err(UNAVAILABLE));
        }
    }
}

#[test]
fn saved_totals_can_span_batches_but_must_match_known_phases_and_safe_counts() {
    let (_dir, store, input) = fixture(GROUPED);
    let mut result = report(&input);
    let selection = Request::parse(input).unwrap();
    let manifest = selection.granted(&store).unwrap();
    let check =
        |data: &Value| Job::Inspect.project(&selection, &manifest, data.to_string().as_bytes());
    result["pages"] = json!(10);
    result["rows"] = json!(1200);
    result["groups"]["messages"] = json!(1191);
    assert_eq!(check(&result), Ok(result.clone()));
    for (field, refused) in [
        ("rows", json!(SEQ)),
        ("pages", json!(SEQ)),
        ("pages", json!(9)),
        ("token", json!("idle")),
        ("package_digest", json!("a".repeat(64))),
        ("reason", json!("source_changed")),
        ("reason", json!("private")),
        ("reason", Value::Null),
        ("status", json!("complete")),
        ("job_id", json!("private")),
        ("checkpoint", Value::Null),
        ("ungrouped", json!(0)),
        ("counts", json!({})),
    ] {
        let mut invalid = result.clone();
        invalid[field] = refused;
        assert_eq!(check(&invalid), Err(UNAVAILABLE), "{field}");
    }
    for key in ["rows", "malformed", "oversized", "excluded", "ungrouped"] {
        result[key] = json!(0);
    }
    result["groups"] = json!({"messages":0,"tools":0,"errors":0});
    result["partial"] = json!(false);
    result["pages"] = json!(0);
    result["status"] = json!("invalid");
    result["reason"] = json!("retention_gap");
    assert_eq!(check(&result), Ok(result.clone()));
    result["pages"] = json!(1);
    result["status"] = json!("complete");
    result["reason"] = Value::Null;
    assert_eq!(check(&result), Ok(result.clone()));
}

#[test]
fn old_cli_exit_codes_and_mid_call_revocation_are_distinct() {
    let (_dir, store, input) = fixture(GROUPED);
    let read = |marker: &[u8], code, bytes: &[u8], revoke| {
        let (selection, op) = Operation::job(request(&input, "resume")).unwrap();
        execute(&store, selection, op, |call, _| {
            if call.stdin.is_none() {
                return Ok(child(0, marker));
            }
            if revoke {
                control(&store, &input, Action::Disable);
            }
            Ok(child(code, bytes))
        })
    };
    assert_eq!(read(HELP, 0, b"", false), Err("unsupported"));
    assert_eq!(read(MARKER, 75, b"", false), Err("busy"));
    assert_eq!(read(MARKER, 75, b"private", false), Err(UNAVAILABLE));
    assert_eq!(read(MARKER, 76, b"", false), Err(STALE));
    assert_eq!(read(MARKER, 1, b"", false), Err(UNAVAILABLE));
    assert_eq!(
        read(MARKER, 0, report(&input).to_string().as_bytes(), true),
        Err(STALE)
    );
    assert_eq!(read(MARKER, 0, b"", false), Err(STALE));
}
