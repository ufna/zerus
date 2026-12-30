//! Only historical records are fixtures. The package store, ledger, export
//! and checks use the production paths. No test can offer a native action.
use super::super::Preview;
use super::*;
use ledger::fixture::{home, insert};
use rusqlite::Connection;

fn check(record: &Record) -> Operation {
    Operation::Check {
        request_id: record.original.plan.request_id.clone(),
    }
}

fn history_page() -> Operation {
    Operation::History { before: None }
}

#[cfg(not(feature = "bundled-workflows"))]
#[test]
fn archived_handoffs_remain_readable_without_a_native_check_or_write() {
    let dir = home();
    let row = test_record();
    insert(dir.path(), &row).unwrap();
    let store = Packages::new(dir.path(), false);
    assert_eq!(archived(&store, check(&row)), Err("unavailable".into()));
    assert_eq!(
        archived(&store, history_page()).unwrap(),
        json!({"items":[row.public()]})
    );
    assert_eq!(
        ledger::get(dir.path(), &row.original.plan.request_id).unwrap(),
        row
    );
}

#[test]
fn old_board_requests_and_supplied_evidence_are_rejected_at_decode() {
    let row = test_record();
    let id = row.original.plan.request_id;
    for request in [
        json!({"op":"send","source":row.source}),
        json!({"op":"lookup","source":row.source}),
        json!({"op":"work","requestId":id}),
        json!({"op":"share","requestId":id,"fingerprint":"f".repeat(64),"source":row.source}),
        json!({"op":"check","requestId":id,"intent":row.original.intent}),
        json!({"op":"check","requestId":id,"source":row.source}),
        json!({"op":"history","token":"a".repeat(64)}),
    ] {
        assert!(
            serde_json::from_value::<Operation>(request.clone()).is_err(),
            "{request}"
        );
    }
    for request in [
        json!({"op":"history"}),
        json!({"op":"check","requestId":id}),
    ] {
        assert!(serde_json::from_value::<Operation>(request).is_ok());
    }
}

#[test]
fn only_unknown_receipts_query_the_exact_original_after_rollback_and_uninstall() {
    let home = home();
    let dir = home.path();
    let mut row = test_record();
    let draft: wire::TaskDraft = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/extension-team-intake.json"
    ))
    .unwrap();
    row.source.team = draft.team.clone();
    row.source.project = "example-project".into();
    row.original.plan = draft.plan(3).unwrap();
    row.original.intent.plan = row.original.plan.reference().unwrap();

    // A package can retain its board while dropping the planner. Its
    // present-day manifest supplies no authority over the old receipt.
    let board = include_str!("../../../../../../crates/extension-contract/examples/board.json")
        .replace("ember.board", &row.source.id);
    let next = board.replace("1.0.0", "1.1.0");
    let digest = Preview::parse(&board).unwrap().digest;
    let updated = Preview::parse(&next).unwrap().digest;
    let change = |request| {
        Packages::new(dir, false)
            .change(serde_json::from_value(request).unwrap())
            .unwrap()
    };
    let installed = change(
        json!({"action":"install","id":row.source.id,"revision":0,"text":board,"digest":digest}),
    );
    row.installation = installed.packages[0].board_key.clone().unwrap();
    change(json!({"action":"enable","id":row.source.id,"revision":1,"current":digest}));
    insert(dir, &row).unwrap();
    change(
        json!({"action":"update","id":row.source.id,"revision":2,"current":digest,"text":next,"digest":updated}),
    );
    change(json!({"action":"rollback","id":row.source.id,"revision":3,"current":updated}));
    let store = || Packages::new(dir, false);
    assert_eq!(
        operate(&store(), history_page(), |_| panic!(
            "history cannot query Teams"
        ))
        .unwrap(),
        json!({"items":[row.public()]})
    );
    let pending = operate(&store(), check(&row), |original| {
        assert_eq!(original, &row.original);
        Status::Unknown
    })
    .unwrap();
    assert_eq!(pending, row.public());
    change(json!({"action":"remove","id":row.source.id,"revision":4,"current":digest}));

    let result = operate(&store(), check(&row), |original| {
        assert_eq!(original, &row.original);
        Status::Created
    })
    .unwrap();
    assert_eq!(result["status"], "created");
    assert_eq!(result["requestId"], draft.request_id);
    assert_eq!(
        operate(&store(), check(&row), |_| panic!("terminal receipt")).unwrap(),
        result
    );
    assert_eq!(
        operate(&Packages::new(dir, true), check(&row), |_| panic!(
            "replay profile"
        )),
        Err(Error::Permissions)
    );
}

#[test]
fn partial_history_never_recreates_a_ledger_or_retargets_a_check() {
    let home = home();
    let dir = home.path();
    let store = Packages::new(dir, false);
    let row = test_record();
    // A reservation can outlive its board or precede the board-side witness.
    insert(dir, &row).unwrap();
    let file = dir.join("extension-handoffs-v1/ledger.sqlite");
    let ok = operate(&store, check(&row), |_| {
        std::fs::rename(&file, dir.join("prior.sqlite")).unwrap();
        Status::Queued
    });
    assert_eq!(ok, Err(Error::Storage));
    assert!(!file.exists());
    assert_eq!(
        operate(&store, history_page(), |_| panic!()),
        Err(Error::Storage)
    );
    assert_eq!(
        operate(&store, check(&row), |_| panic!()),
        Err(Error::Storage)
    );
    assert!(!file.exists());
    std::fs::rename(dir.join("prior.sqlite"), &file).unwrap();
    assert_eq!(
        ledger::get(dir, &row.original.plan.request_id).unwrap(),
        row
    );
    for queued in [Value::Null, json!(1), json!("yes")] {
        let reply = json!({"team":{"queued":queued}});
        assert_eq!(classified(reply.as_object().unwrap()), Status::Unknown);
    }
}

#[test]
fn export_is_read_only_ordered_and_does_not_expose_private_evidence() {
    let home = home();
    let dir = home.path();
    let old = test_record();
    let mut latest = test_record();
    latest.status = Status::Queued;
    insert(dir, &old).unwrap();
    insert(dir, &latest).unwrap();
    let db = Connection::open(dir.join("extension-handoffs-v1/ledger.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE work_pins(request TEXT PRIMARY KEY, holder TEXT, revision INTEGER, changed INTEGER, checksum TEXT);
                      INSERT INTO work_pins VALUES('retained','private holder',41,1,'opaque');
                      PRAGMA query_only=ON;").unwrap();
    let mut output = Vec::new();
    assert_eq!(export(&db, &mut output).unwrap(), 2);
    let lines = String::from_utf8(output).unwrap();
    let items = lines
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    for (item, record) in items.iter().zip([&latest, &old]) {
        let board = super::super::board::archive_id(&record.installation).unwrap();
        assert_eq!(
            *item,
            json!({"kind":"handoff","board":board,"requestId":record.original.plan.request_id,
            "source":record.source,"title":record.title,"status":record.status})
        );
        let witnessed = |request: &str, installation: &str, task: &str, attempt| {
            witness_exists(&db, request, installation, task, attempt).unwrap()
        };
        let request = &record.original.plan.request_id;
        let installation = &record.installation;
        let task = &record.source.task;
        let attempt = record.source.attempt;
        assert!(witnessed(request, installation, task, attempt));
        assert!(!witnessed(
            &uuid::Uuid::new_v4().to_string(),
            installation,
            task,
            attempt
        ));
        assert!(!witnessed(
            request,
            &uuid::Uuid::new_v4().to_string(),
            task,
            attempt
        ));
        assert!(!witnessed(request, installation, "other", attempt));
        assert!(!witnessed(request, installation, task, attempt + 1));
    }
    assert_eq!(items.len(), 2);
    assert!(lines.ends_with('\n'));
    assert_eq!(export(&db, &mut &mut [0u8; 1][..]), Err(Error::Storage));
    db.execute_batch(
        "PRAGMA query_only=OFF; UPDATE handoffs SET checksum='damaged'; PRAGMA query_only=ON;",
    )
    .unwrap();
    assert_eq!(export(&db, &mut Vec::new()), Err(Error::Storage));
}
