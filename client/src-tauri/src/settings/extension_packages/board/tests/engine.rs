//! Use the retired schema on disk. No scheduler is linked to these tests.
use super::super::database;
use super::*;
use crate::settings::extension_packages::archive;
use rusqlite::{params, Connection};
use std::fs;

const STUDIO: &str =
    include_str!("../../../../../../../crates/extension-contract/examples/studio.json");
const NAME: &str = "ember.studio";
const V4: &str = "
    CREATE TABLE team_state(
        singleton INTEGER PRIMARY KEY CHECK(singleton=1), plan TEXT NOT NULL, package_revision INTEGER, sponsor TEXT, seen INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE team_keys(task TEXT PRIMARY KEY) STRICT;
    CREATE TABLE team_events(revision INTEGER PRIMARY KEY, request TEXT UNIQUE NOT NULL, receipt TEXT NOT NULL) STRICT;
    PRAGMA user_version=4;";

fn old() -> (Home, Value, Value) {
    let home = Home::new();
    home.install(STUDIO);
    home.change(NAME, "enable");
    let mut pin = home.pin(NAME);
    let lead = home.board(&pin, access(0, "protect")).unwrap()["credential"].clone();
    pin["token"] = lead["token"].clone();
    let mut grant = access(1, "grant");
    grant["role"] = json!("member");
    let member = home.board(&pin, grant).unwrap()["credential"]["memberId"].clone();
    let manifest: Value = serde_json::from_str(STUDIO).unwrap();
    let plan = json!({
        "tasks":[{"id":"one","title":"Render","dependsOn":[],
            "workflow":manifest["contributes"][0]["workflow"],"roles":["developer","reviewer"],
            "status":"assigned","stage":1,"role":"developer","round":1,"attempt":1,
            "memberId":member,"implementers":[]}],
        "members":[{"memberId":member,"roles":["developer"]}]
    });
    let db = Connection::open(path(&home)).unwrap();
    database::ensure_process(&db).unwrap();
    db.execute_batch(V4).unwrap();
    db.execute(
        "INSERT INTO team_state VALUES(1,?,?,?,3)",
        params![
            plan.to_string(),
            pin["packageRevision"].as_i64(),
            lead["memberId"].as_str()
        ],
    )
    .unwrap();
    db.execute("INSERT INTO team_keys VALUES('one')", [])
        .unwrap();
    let mut receipt = Value::Null;
    for revision in 3..=45 {
        let request = Uuid::new_v4().to_string();
        receipt = json!({"revision":revision,"requestId":request,"action":"engine","op":"tick",
            "background":true, "command":{"op":"tick"},"actor":lead["memberId"],
            "digest":pin["digest"],"assignments":[]});
        db.execute(
            "INSERT INTO team_events VALUES(?,?,?)",
            params![revision, request, receipt.to_string()],
        )
        .unwrap();
    }
    (home, pin, receipt)
}

fn state(home: &Home) -> (u32, bool, u32, u32) {
    let db = Connection::open(path(home)).unwrap();
    db.query_row(
        "SELECT user_version, sponsor IS NULL AND package_revision IS NULL, seen,
        (SELECT count(*) FROM team_events) FROM pragma_user_version, team_state",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .unwrap()
}

#[test]
fn startup_disarms_without_ticking_and_keeps_authorized_reads_and_identity() {
    let (home, pin, last) = old();
    assert_eq!(state(&home), (4, false, 3, 43));
    home.store().retire_planners().unwrap();
    assert_eq!(state(&home), (5, true, 3, 43));
    let before = fs::read(path(&home)).unwrap();
    home.store().retire_planners().unwrap();
    let plan = home.board(&pin, json!({"action":"plan"})).unwrap();
    assert_eq!(plan["revision"], 45);
    assert_eq!(plan["plan"]["tasks"][0]["attempt"], 1);
    assert_eq!(plan["scheduled"], false);
    assert_eq!(plan["readOnly"], true);
    let page = home
        .board(&pin, json!({"action":"journal","after":0}))
        .unwrap();
    assert_eq!(page["events"].as_array().unwrap().len(), 20);
    assert_eq!(page["next"], 22);
    let receipt = json!({"action":"receipt","requestId":last["requestId"]});
    assert_eq!(home.board(&pin, receipt.clone()).unwrap()["receipt"], last);
    assert_eq!(
        home.board(&home.pin(NAME), receipt.clone()),
        Err(Error::Permissions)
    );
    assert_eq!(
        home.board(&linked(&pin, 1, 2), receipt.clone()),
        Err(Error::Conflict)
    );
    for cmd in [
        json!({"op":"schedule","enabled":true}),
        json!({"op":"tick"}),
        json!({"op":"archive"}),
    ] {
        let mut req = access(45, "engine");
        req["engine"] = cmd;
        assert_eq!(home.board(&pin, req), Err(Error::Permissions));
    }
    let mut stolen = access(45, "grant");
    stolen["role"] = json!("member");
    stolen["requestId"] = last["requestId"].clone();
    assert_eq!(home.board(&pin, stolen), Err(Error::Conflict));
    assert_eq!(fs::read(path(&home)).unwrap(), before);
    home.install(&STUDIO.replace("1.0.0", "1.1.0"));
    home.change(NAME, "rollback");
    home.change(NAME, "enable");
    let mut restored = home.pin(NAME);
    restored["token"] = pin["token"].clone();
    assert_eq!(home.board(&restored, receipt).unwrap()["receipt"], last);
    assert_eq!(state(&home), (5, true, 3, 43));
}

#[test]
fn contention_and_interrupted_retirement_never_half_disarm() {
    let (home, pin, _) = old();
    let db = Connection::open(path(&home)).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(home.store().retire_planners(), Err(Error::Busy));
    db.execute_batch(
        "ROLLBACK; CREATE TRIGGER interrupt BEFORE UPDATE ON team_state
        BEGIN SELECT RAISE(ABORT,'stop'); END;",
    )
    .unwrap();
    assert!(home.store().retire_planners().is_err());
    assert_eq!(state(&home), (4, false, 3, 43));
    db.execute_batch("DROP TRIGGER interrupt;").unwrap();
    // A direct board request can arrive before the first background scan.
    home.list(&pin);
    assert_eq!(state(&home), (5, true, 3, 43));
}

fn exported(home: &Home, name: &str) -> Vec<Value> {
    let file = home.0.path().join(name);
    archive::save(&home.store(), &file).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn streaming_archive_precedes_migration_survives_removal_and_never_clobbers() {
    let (home, pin, last) = old();
    let db = path(&home);
    let bytes = fs::read(&db).unwrap();
    let rows = exported(&home, "before.jsonl");
    assert_eq!(fs::read(&db).unwrap(), bytes);
    assert_eq!(rows.len(), 46);
    assert_eq!(rows[1]["package"], NAME);
    assert_eq!(rows[1]["plan"]["tasks"][0]["title"], "Render");
    assert_eq!(rows[44]["receipt"], last);
    assert_eq!(rows[45]["counts"]["events"], 43);
    let text = json!(rows).to_string();
    assert!(!text.contains(pin["token"].as_str().unwrap()));
    assert!(!text.contains(&key(home.store().read().unwrap())));
    let file = home.0.path().join("before.jsonl");
    assert!(archive::save(&home.store(), &file).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(file.metadata().unwrap().mode() & 0o077, 0);
    }
    home.store().retire_planners().unwrap();
    assert_eq!(exported(&home, "after.jsonl"), rows);
    home.change(NAME, "disable");
    home.change(NAME, "remove");
    let removed = exported(&home, "removed.jsonl");
    assert!(removed[1]["package"].is_null());
    assert_eq!(removed[44]["receipt"], last);
}

#[test]
fn archive_rejects_bad_evidence_without_leaving_a_partial_file() {
    let (home, _, _) = old();
    let db = path(&home);
    let output = home.0.path().join("out.jsonl");
    let check = || {
        assert!(archive::save(&home.store(), &output).is_err());
        assert!(!output.exists());
    };
    Connection::open(&db)
        .unwrap()
        .execute("UPDATE team_events SET receipt='{}' WHERE revision=45", [])
        .unwrap();
    check();
    let moved = home.0.path().join("other.sqlite");
    fs::rename(&db, &moved).unwrap();
    check();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&moved, &db).unwrap();
        check();
        fs::remove_file(&db).unwrap();
    }
    fs::rename(moved, &db).unwrap();
    Connection::open(&db)
        .unwrap()
        .execute("UPDATE owner SET installation='other'", [])
        .unwrap();
    check();
}

#[test]
fn simple_boards_are_not_promoted_and_empty_archives_create_no_state() {
    let home = Home::new();
    assert_eq!(exported(&home, "empty.jsonl").len(), 2);
    assert_eq!(fs::read_dir(home.0.path()).unwrap().count(), 1);
    home.enabled();
    let db = path(&home);
    let before = fs::read(&db).unwrap();
    home.store().retire_planners().unwrap();
    assert_eq!(exported(&home, "simple.jsonl").len(), 2);
    assert_eq!(fs::read(&db).unwrap(), before);
}

#[test]
fn mixed_board_running_job_can_drain_after_retirement_but_never_readmit() {
    let home = Home::new();
    let pin = home.enabled();
    home.board(&pin, write(0, "release", "create")).unwrap();
    home.board(&pin, decision(1, "start", 1, 0)).unwrap();
    let job = |command: Value| {
        let mut req = decision(2, "job", 1, 1);
        req["job"] = command;
        home.board(&pin, req).map(|row| row["job"].clone())
    };
    let hash = "b".repeat(64);
    let queued = job(json!({"op":"enqueue","recipe":"manifest/1","sha256":hash})).unwrap();
    let id = queued["id"].clone();
    job(json!({"op":"claim","id":id,"revision":1,"sha256":hash})).unwrap();
    let admit = json!({"op":"admit","id":id,"revision":2});
    assert_eq!(job(admit.clone()).unwrap()["state"], "running");
    // A package can stop contributing a planner and keep its ordinary
    // board, job receipts and a previous armed plan in the same store.
    let db = Connection::open(path(&home)).unwrap();
    database::ensure_process(&db).unwrap();
    db.execute_batch(V4).unwrap();
    db.execute(
        "INSERT INTO team_state VALUES(1,?,1,'owner',0)",
        [json!({"tasks":[],"members":[]}).to_string()],
    )
    .unwrap();
    home.store().retire_planners().unwrap();
    assert_eq!(state(&home), (5, true, 0, 0));
    assert_eq!(job(admit), Err(Error::Stale));
    assert_eq!(
        job(json!({"op":"cancel","id":id,"revision":3})).unwrap()["state"],
        "draining"
    );
    let done = job(json!({"op":"drain","id":id,"revision":4})).unwrap();
    assert_eq!(done["state"], "cancelled");
    assert_eq!(done["receipts"].as_array().unwrap().len(), 5);
    home.change(ID, "disable");
}

#[test]
fn a_spent_handoff_without_its_ledger_is_not_a_clean_export() {
    let (home, _, _) = old();
    let db = Connection::open(path(&home)).unwrap();
    db.execute_batch("CREATE TABLE native_handoffs(task TEXT,attempt INTEGER,request TEXT,PRIMARY KEY(task,attempt)) STRICT;").unwrap();
    db.execute(
        "INSERT INTO native_handoffs VALUES('one',1,?)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    let output = home.0.path().join("broken.jsonl");
    assert_eq!(
        archive::save(&home.store(), &output).unwrap_err(),
        Error::Storage
    );
    assert!(!output.exists());
    home.store().retire_planners().unwrap();
    assert_eq!(state(&home), (5, true, 3, 43));
}
