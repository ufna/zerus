//! Exercise the public operation envelope and reopen the same private store
//! on every call. No live desktop, agent, or ordinary Tasks workspace.
use super::super::{
    operation::execute, tests::ProfileDir, Error, Packages, Preview, Result, Snapshot,
};
use super::{SESSION, WORKSPACE};
use serde_json::{json, Value};
use uuid::Uuid;
mod engine;
mod workflow;

const BOARD: &str = include_str!("../../../../../../crates/extension-contract/examples/board.json");
const ID: &str = "ember.board";

struct Home(ProfileDir);

impl Home {
    fn new() -> Self {
        Self(ProfileDir::new())
    }

    fn store(&self) -> Packages {
        Packages::new(self.0.path(), false)
    }

    fn send(&self, request: Value) -> Result<Value> {
        execute(request.to_string().as_bytes(), self.0.path())
    }

    fn install(&self, text: &str) {
        let package = Preview::parse(text).unwrap();
        let previous = self.store().read().unwrap();
        let id = package.manifest.id();
        let mut request = json!({"action":"install","id":id,"text":text,
            "revision":previous.revision,"digest":package.digest});
        if let Some(old) = previous.packages.iter().find(|p| p.manifest.id() == id) {
            request["action"] = json!("update");
            request["current"] = json!(old.digest);
        }
        let result = self.send(request).unwrap();
        assert_eq!(result["revision"], previous.revision + 1);
        let row = result["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap();
        assert_eq!(row["enabled"], false);
        assert_eq!(row["digest"], package.digest);
    }

    fn change(&self, id: &str, action: &str) -> Snapshot {
        let pin = self.pin(id);
        let change = json!({"action":action,"id":id,"revision":pin["packageRevision"],"current":pin["digest"]});
        self.store()
            .change(serde_json::from_value(change).unwrap())
            .unwrap()
    }

    fn pin(&self, id: &str) -> Value {
        let current = self.send(json!({"action":"list"})).unwrap();
        let item = current["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap();
        json!({"api":WORKSPACE,"id":id,"digest":item["digest"],"packageRevision":current["revision"]})
    }

    fn enabled(&self) -> Value {
        self.install(BOARD);
        self.change(ID, "enable");
        self.pin(ID)
    }

    fn board(&self, pin: &Value, mut request: Value) -> Result<Value> {
        request
            .as_object_mut()
            .unwrap()
            .extend(pin.as_object().unwrap().clone());
        let reply = self.send(json!({"action":"board","text":request.to_string()}))?;
        assert_eq!(reply["apiVersion"], 1);
        assert_eq!(reply["kind"], "zerus-board");
        for field in [
            "api",
            "id",
            "digest",
            "packageRevision",
            "action",
            "binding",
            "task",
            "requestId",
        ] {
            assert_eq!(reply.get(field), request.get(field), "{field}");
        }
        Ok(reply)
    }

    fn list(&self, pin: &Value) -> Value {
        self.board(pin, json!({"action":"list"})).unwrap()
    }
}

fn write(revision: u64, task: &str, action: &str) -> Value {
    let mut request = json!({"revision":revision,"task":task,"action":action,"requestId":Uuid::new_v4().to_string()});
    match action {
        "create" => {
            request["title"] = json!("Check the queue");
            request["assignee"] = json!("Taylor");
        }
        "reassign" => request["assignee"] = json!("Jules"),
        "submit" | "return" => request["note"] = json!("First line\nSecond line"),
        _ => (),
    }
    request
}

fn linked(pin: &Value, machine: u128, conversation: u128) -> Value {
    let mut tab = pin.clone();
    tab["api"] = json!(SESSION);
    tab["binding"] = json!({"machine":Uuid::from_u128(machine).to_string(),
        "conversation":Uuid::from_u128(conversation).to_string()});
    tab
}

fn key(snapshot: Snapshot) -> String {
    let key = snapshot.packages[0].board_key.clone().unwrap();
    let row = &json!(snapshot.project().unwrap())["packages"][0];
    assert_eq!(row["boardAttached"], true);
    assert!(row.get("board_key").is_none() && row.get("boardKey").is_none());
    assert!(!row.to_string().contains(&key));
    key
}

#[test]
fn disable_update_and_rollback_preserve_the_board_but_reinstall_is_fresh() {
    let home = Home::new();
    home.install(BOARD);
    let initial = key(home.store().read().unwrap());
    let disabled = home.pin(ID);
    let refused = |pin: &Value, error| {
        assert_eq!(home.board(pin, json!({"action":"list"})), Err(error));
    };
    refused(&disabled, Error::Permissions);
    home.change(ID, "enable");
    refused(&disabled, Error::Stale);
    let first = home.pin(ID);
    let request = write(0, "job", "create");
    home.board(&first, request.clone()).unwrap();
    assert_eq!(key(home.change(ID, "disable")), initial);
    assert_eq!(
        home.board(&home.pin(ID), write(1, "job", "start")),
        Err(Error::Permissions)
    );
    home.change(ID, "enable");
    home.install(&BOARD.replace("1.0.0", "1.1.0"));
    refused(&home.pin(ID), Error::Permissions);
    assert_eq!(key(home.change(ID, "enable")), initial);
    let current = home.pin(ID);
    let mut wrong = current.clone();
    wrong["digest"] = first["digest"].clone();
    refused(&wrong, Error::Stale);
    assert_eq!(home.list(&current)["revision"], 1);
    home.board(&current, write(1, "job", "start")).unwrap();
    assert_eq!(key(home.change(ID, "rollback")), initial);
    refused(&home.pin(ID), Error::Permissions);
    home.change(ID, "enable");
    let restored = home.pin(ID);
    assert_eq!(restored["digest"], first["digest"]);
    assert_eq!(home.list(&restored)["tasks"][0]["status"], "working");
    assert!(home.change(ID, "remove").packages.is_empty());
    refused(&restored, Error::Stale);
    let fresh = home.enabled();
    assert_ne!(key(home.store().read().unwrap()), initial);
    refused(&first, Error::Stale);
    assert_eq!(home.list(&fresh)["tasks"], json!([]));
    assert_eq!(
        home.board(
            &fresh,
            json!({"action":"receipt","requestId":request["requestId"]})
        ),
        Err(Error::Conflict)
    );
}

#[test]
fn neither_a_hidden_board_nor_an_unrelated_render_grant_authorizes_commands() {
    let home = Home::new();
    let pin = home.enabled();
    home.board(&pin, write(0, "job", "create")).unwrap();
    let original = key(home.store().read().unwrap());
    let phase =
        include_str!("../../../../../../crates/extension-contract/examples/phase-progress.json");
    for version in ["2.0.0", "3.0.0"] {
        home.install(
            &phase
                .replace("ember.phase-progress", ID)
                .replace("1.0.0", version),
        );
        assert_eq!(key(home.change(ID, "enable")), original);
        assert_eq!(
            home.board(&home.pin(ID), json!({"action":"list"})),
            Err(Error::Permissions)
        );
    }
    home.install(&BOARD.replace("1.0.0", "4.0.0"));
    home.change(ID, "enable");
    assert_eq!(home.list(&home.pin(ID))["tasks"][0]["task"], "job");
}

#[test]
fn providers_have_independent_task_ids_requests_and_revisions() {
    let home = Home::new();
    let old = home.enabled();
    let other = "kiln.board";
    home.install(&BOARD.replace(ID, other));
    home.change(other, "enable");
    let a = home.pin(ID);
    let b = home.pin(other);
    let mut request = write(0, "shared", "create");
    assert_eq!(home.board(&old, request.clone()), Err(Error::Stale));
    home.board(&a, request.clone()).unwrap();
    assert_eq!(home.list(&b)["tasks"], json!([]));
    request["title"] = json!("Separate work");
    home.board(&b, request).unwrap();
    home.board(&a, write(1, "shared", "start")).unwrap();
    assert_eq!(home.list(&b)["revision"], 1);
    assert_eq!(home.list(&b)["tasks"][0]["title"], "Separate work");
    assert_eq!(home.list(&a)["tasks"][0]["title"], "Check the queue");
}

#[test]
fn duplicate_requests_rollback_task_writes_and_attempts_only_advance_on_start() {
    let home = Home::new();
    let pin = home.enabled();
    let send = |request| home.board(&pin, request);
    let create = write(0, "task", "create");
    let first = send(create.clone()).unwrap();
    assert_eq!(send(create.clone()), Err(Error::Stale));
    assert_eq!(send(write(1, "task", "create")), Err(Error::Conflict));
    let mut duplicate = write(1, "task", "start");
    duplicate["requestId"] = create["requestId"].clone();
    assert_eq!(send(duplicate), Err(Error::Conflict));
    assert_eq!(home.list(&pin)["tasks"][0]["status"], "todo");
    assert_eq!(
        send(json!({"action":"receipt","requestId":create["requestId"]})).unwrap()["receipt"],
        first["receipt"]
    );
    for action in ["submit", "return", "accept"] {
        assert_eq!(send(write(1, "task", action)), Err(Error::Conflict));
    }
    for (revision, action, attempt, status) in [
        (1, "start", 1, "working"),
        (2, "submit", 1, "review"),
        (3, "return", 1, "todo"),
        (4, "start", 2, "working"),
        (5, "reassign", 2, "todo"),
        (6, "start", 3, "working"),
        (7, "submit", 3, "review"),
        (8, "accept", 3, "accepted"),
    ] {
        if revision == 6 {
            assert_eq!(
                send(write(revision, "task", "reassign")),
                Err(Error::Conflict)
            );
        }
        let result = send(write(revision, "task", action)).unwrap();
        assert_eq!(result["revision"], revision + 1);
        assert_eq!(result["receipt"]["attempt"], attempt);
        assert_eq!(result["receipt"]["action"], action);
        let list = home.list(&pin);
        let row = &list["tasks"][0];
        assert_eq!(row["status"], status);
        assert_eq!(
            row["assignee"],
            if revision < 5 { "Taylor" } else { "Jules" }
        );
    }
    for action in ["start", "return", "reassign", "accept"] {
        assert_eq!(send(write(9, "task", action)), Err(Error::Conflict));
    }
    let history = send(json!({"action":"history","task":"task"})).unwrap();
    assert_eq!(history["events"].as_array().unwrap().len(), 9);
    assert_eq!(history["events"][0]["action"], "accept");
    assert_eq!(history["events"][1]["note"], "First line\nSecond line");
}

#[test]
fn session_scope_checks_both_uuids_for_rows_history_events_receipts_and_writes() {
    let home = Home::new();
    let page = home.enabled();
    let a = linked(&page, 1, 10);
    let b = linked(&page, 2, 10);
    let other = linked(&page, 1, 20);
    let created = home.board(&a, write(0, "a", "create")).unwrap();
    home.board(&b, write(1, "b", "create")).unwrap();
    home.board(&other, write(2, "c", "create")).unwrap();
    home.board(&page, write(3, "unbound", "create")).unwrap();
    // A workspace edit of a linked task must retain its binding in the journal.
    home.board(&page, write(4, "a", "start")).unwrap();
    let history = json!({"action":"history","task":"a"});
    let receipt = json!({"action":"receipt","requestId":created["requestId"]});
    let events = json!({"action":"events","after":0});
    for (pin, id) in [(&b, "b"), (&other, "c")] {
        let rows = home.list(pin);
        assert_eq!(rows["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(rows["tasks"][0]["task"], id);
        assert_eq!(rows["tasks"][0]["binding"], pin["binding"]);
        let log = home.board(pin, events.clone()).unwrap();
        assert_eq!(log["events"].as_array().unwrap().len(), 1);
        assert_eq!(log["events"][0]["task"], id);
        for operation in [history.clone(), receipt.clone(), write(5, "a", "submit")] {
            assert_eq!(home.board(pin, operation), Err(Error::Conflict));
        }
    }
    assert_eq!(
        home.board(&a, write(5, "unbound", "start")),
        Err(Error::Conflict)
    );
    assert_eq!(home.list(&page)["tasks"].as_array().unwrap().len(), 4);
    assert_eq!(
        home.board(&a, receipt).unwrap()["receipt"],
        created["receipt"]
    );
    home.board(&a, write(5, "a", "submit")).unwrap();
    let log = home.board(&a, events).unwrap();
    let ascending = log["events"].as_array().unwrap();
    assert_eq!(
        ascending
            .iter()
            .map(|e| e["revision"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [1, 5, 6]
    );
    let descending = home.board(&a, history).unwrap();
    assert_eq!(
        descending["events"],
        json!(ascending.iter().rev().collect::<Vec<_>>())
    );
}

#[test]
fn page_and_tab_require_their_own_contribution() {
    let home = Home::new();
    for index in 0..2 {
        let mut single: Value = serde_json::from_str(BOARD).unwrap();
        single["version"] = json!(format!("1.{index}.0"));
        let part = single["contributes"][index].clone();
        single["requires"]["features"] = json!([part["slot"], part["query"]]);
        single["contributes"] = json!([part]);
        single["permissions"] = json!([single["permissions"][index]]);
        home.install(&single.to_string());
        home.change(ID, "enable");
        let page = home.pin(ID);
        let pins = [&page, &linked(&page, 1, 10)];
        assert_eq!(home.list(pins[index])["revision"], 0);
        assert_eq!(
            home.board(pins[1 - index], write(0, "a", "create")),
            Err(Error::Permissions)
        );
    }
}

#[test]
fn descending_lists_and_ascending_events_resume_without_duplicates_during_inserts() {
    let home = Home::new();
    let page = home.enabled();
    let tab = linked(&page, 1, 10);
    let insert = |i| {
        home.board(&tab, write(i, &format!("job-{i}"), "create"))
            .unwrap()
    };
    for n in 0..43 {
        insert(n);
    }
    let first = home.list(&tab);
    let events = |after| {
        home.board(&tab, json!({"action":"events","after":after}))
            .unwrap()
    };
    let start = events(0);
    assert_eq!(
        home.board(&tab, json!({"action":"watch","revision":43}))
            .unwrap()["changed"],
        false
    );
    insert(43);
    assert_eq!(
        home.board(&tab, json!({"action":"watch","revision":43}))
            .unwrap()["changed"],
        true
    );
    let older = |cursor: &Value| {
        home.board(&tab, json!({"action":"list","cursor":cursor}))
            .unwrap()
    };
    let second = older(&first["next"]);
    let third = older(&second["next"]);
    let lists = [&first, &second, &third];
    assert_eq!(
        lists.map(|p| p["tasks"].as_array().unwrap().len()),
        [20, 20, 3]
    );
    assert!(third.get("next").is_none());
    let jobs: Vec<_> = lists
        .iter()
        .flat_map(|p| p["tasks"].as_array().unwrap())
        .map(|task| task["task"].as_str().unwrap())
        .collect();
    assert_eq!(
        jobs,
        (0..43)
            .rev()
            .map(|n| format!("job-{n}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(home.list(&page)["tasks"][0]["task"], "job-43");
    let middle = events(start["next"].as_u64().unwrap());
    let end = events(middle["next"].as_u64().unwrap());
    assert!(end.get("next").is_none());
    let pages = [&start, &middle, &end];
    assert_eq!(
        pages.map(|p| p["events"].as_array().unwrap().len()),
        [20, 20, 4]
    );
    let revisions: Vec<_> = pages
        .iter()
        .flat_map(|p| p["events"].as_array().unwrap())
        .map(|event| event["revision"].as_u64().unwrap())
        .collect();
    assert_eq!(revisions, (1..=44).collect::<Vec<_>>());
    assert_eq!(events(44)["events"], json!([]));
    assert_eq!(
        home.board(&tab, json!({"action":"events","after":45})),
        Err(Error::Stale)
    );
}

#[test]
fn history_cursor_stays_on_the_same_task_when_new_reports_arrive() {
    let home = Home::new();
    let pin = linked(&home.enabled(), 5, 6);
    home.board(&pin, write(0, "job", "create")).unwrap();
    // Seven attempts return the job for rework. Unrelated entries use the
    // same binding, creating gaps in the task's revision sequence.
    for round in 0..7 {
        let revision = 4 * round + 1;
        home.board(&pin, write(revision, "job", "start")).unwrap();
        home.board(&pin, write(revision + 1, "job", "submit"))
            .unwrap();
        home.board(&pin, write(revision + 2, "job", "return"))
            .unwrap();
        home.board(
            &pin,
            write(revision + 3, &format!("other-{round}"), "create"),
        )
        .unwrap();
    }
    let mut history = json!({"action":"history","task":"job"});
    let recent = home.board(&pin, history.clone()).unwrap();
    assert_eq!(recent["events"].as_array().unwrap().len(), 20);
    assert_eq!(recent["next"], 3);
    home.board(&pin, write(29, "job", "start")).unwrap();
    history["cursor"] = recent["next"].clone();
    let older = home.board(&pin, history).unwrap();
    assert!(older.get("next").is_none());
    assert_eq!(older["events"].as_array().unwrap().len(), 2);
    assert_eq!(older["events"][0]["revision"], 2);
    assert_eq!(older["events"][1]["revision"], 1);
}

#[test]
fn replay_profiles_reject_even_well_formed_requests() {
    let home = Home::new();
    let mut request = home.enabled();
    request["action"] = json!("list");
    let replay = Packages::new(home.0.path(), true);
    assert_eq!(replay.board(&request.to_string()), Err(Error::Permissions));
    assert_eq!(replay.read().unwrap().revision, 0);
}

#[test]
fn lost_preprovisioned_database_never_looks_like_an_empty_board() {
    for populated in [false, true] {
        let home = Home::new();
        let pin = home.enabled();
        let name = key(home.store().read().unwrap());
        let path = home
            .0
            .path()
            .join("extension-boards-v1")
            .join(format!("{name}.sqlite"));
        assert!(path.is_file());
        if populated {
            home.board(&pin, write(0, "job", "create")).unwrap();
        }
        std::fs::remove_file(&path).unwrap();
        for attempt in [json!({"action":"list"}), write(0, "job", "create")] {
            assert_eq!(home.board(&pin, attempt), Err(Error::Storage));
            assert!(!path.exists());
        }
    }
}

#[test]
fn replacing_a_board_with_a_different_providers_database_fails_closed() {
    let home = Home::new();
    home.enabled();
    home.install(&BOARD.replace(ID, "kiln.board"));
    home.change("kiln.board", "enable");
    let a = home.pin(ID);
    let b = home.pin("kiln.board");
    home.board(&b, write(0, "secret", "create")).unwrap();
    let path = |id: &str| {
        let snapshot = home.store().read().unwrap();
        let package = snapshot
            .packages
            .iter()
            .find(|p| p.manifest.id() == id)
            .unwrap();
        home.0
            .path()
            .join("extension-boards-v1")
            .join(format!("{}.sqlite", package.board_key.as_deref().unwrap()))
    };
    std::fs::copy(path("kiln.board"), path(ID)).unwrap();
    assert_eq!(
        home.board(&a, json!({"action":"list"})),
        Err(Error::Storage)
    );
    assert_eq!(
        home.board(&a, write(1, "secret", "start")),
        Err(Error::Storage)
    );
    assert_eq!(home.list(&b)["revision"], 1);
}

#[cfg(unix)]
#[test]
fn contention_is_a_known_refusal_before_any_board_operation() {
    let home = Home::new();
    let pin = home.enabled();
    let file = std::fs::File::open(home.0.path().join("extension-packages-v1.lock")).unwrap();
    file.try_lock().unwrap();
    for req in [
        json!({"action":"watch","revision":0}),
        write(0, "job", "create"),
    ] {
        assert_eq!(home.board(&pin, req), Err(Error::Busy));
    }
    assert_eq!(home.store().read().unwrap_err(), Error::Storage);
    file.unlock().unwrap();
    drop(file);
    assert_eq!(home.list(&pin)["revision"], 0);
    assert_eq!(home.list(&pin)["tasks"], json!([]));
}

fn access(revision: u64, action: &str) -> Value {
    json!({"revision":revision,"action":action,"requestId":Uuid::new_v4().to_string()})
}
fn decision(revision: u64, action: &str, stage: u64, attempt: u64) -> Value {
    let mut value = write(revision, "release", action);
    value["stage"] = json!(stage);
    value["attempt"] = json!(attempt);
    value
}
fn path(home: &Home) -> std::path::PathBuf {
    let name = key(home.store().read().unwrap());
    home.0
        .path()
        .join("extension-boards-v1")
        .join(format!("{name}.sqlite"))
}

#[test]
fn legacy_review_upgrades_without_losing_history_or_invalidating_pending_reports() {
    let home = Home::new();
    let pin = home.enabled();
    let file = path(&home);
    let name = key(home.store().read().unwrap());
    std::fs::remove_file(&file).unwrap();
    {
        let db = rusqlite::Connection::open(&file).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        db.execute_batch(super::database::SCHEMA).unwrap();
        db.execute("INSERT INTO owner VALUES(1,?)", [name]).unwrap();
        db.execute(
            "INSERT INTO tasks VALUES('release','Draft','Writer','review',1,1,NULL,NULL)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO events VALUES(3,?,'release',1,'submit','Writer','Done',NULL,NULL)",
            [Uuid::new_v4().to_string()],
        )
        .unwrap();
    }
    let old = home.list(&pin);
    assert_eq!(old["revision"], 3);
    assert_eq!(old["tasks"][0]["submittedBy"], "local");
    let mut lead = pin.clone();
    lead["token"] = home.board(&pin, access(3, "protect")).unwrap()["credential"]["token"].clone();
    home.board(&lead, decision(4, "accept", 1, 1)).unwrap();
    let log = home
        .board(&lead, json!({"action":"history","task":"release"}))
        .unwrap();
    assert_eq!(log["events"][1]["note"], "Done");
    assert_eq!(log["events"][1]["actor"], "local");
    assert_eq!(home.list(&lead)["tasks"][0]["status"], "accepted");
}

#[test]
fn roles_are_installation_bound_revocable_and_do_not_leak_into_the_journal() {
    let home = Home::new();
    let pin = home.enabled();
    let protect = access(0, "protect");
    let first = home.board(&pin, protect.clone()).unwrap();
    let mut lead = pin.clone();
    lead["token"] = first["credential"]["token"].clone();
    assert_eq!(
        home.board(&pin, json!({"action":"list"})),
        Err(Error::Permissions)
    );
    assert_eq!(
        home.board(&pin, json!({"action":"list","role":"owner"})),
        Err(Error::Invalid)
    );
    let mut window = pin.clone();
    window["action"] = json!("list");
    let owner = home
        .store()
        .board_request(&window.to_string(), true)
        .unwrap();
    assert_eq!(owner["role"], "owner");
    let mut grant = access(1, "grant");
    grant["role"] = json!("member");
    let new = home.board(&lead, grant.clone()).unwrap();
    let member_id = new["credential"]["memberId"].clone();
    let mut member = pin.clone();
    member["token"] = new["credential"]["token"].clone();
    let receipt = home
        .board(
            &lead,
            json!({"action":"receipt","requestId":grant["requestId"]}),
        )
        .unwrap();
    assert_eq!(receipt["receipt"], new["receipt"]);
    assert!(receipt.get("credential").is_none());
    assert_eq!(
        home.board(&member, json!({"action":"members"})),
        Err(Error::Permissions)
    );
    assert_eq!(
        home.board(&member, write(2, "release", "create")),
        Err(Error::Permissions)
    );
    let mut create = write(2, "release", "create");
    create["stages"] = json!(["Prepare", "Publish"]);
    create["memberId"] = member_id.clone();
    let mut reused = create.clone();
    reused["requestId"] = protect["requestId"].clone();
    assert_eq!(home.board(&lead, reused), Err(Error::Conflict));
    home.board(&lead, create).unwrap();
    assert_eq!(
        home.board(&lead, decision(3, "start", 1, 0)),
        Err(Error::Permissions)
    );
    assert_eq!(
        home.board(&member, decision(3, "start", 2, 0)),
        Err(Error::Stale)
    );
    home.board(&member, decision(3, "start", 1, 0)).unwrap();
    let sent = home.board(&member, decision(4, "submit", 1, 1)).unwrap();
    assert_eq!(sent["receipt"]["actor"], member_id);
    assert_eq!(
        home.board(&member, decision(5, "accept", 1, 1)),
        Err(Error::Permissions)
    );
    let accepted = home.board(&lead, decision(5, "accept", 1, 1)).unwrap();
    assert_eq!(accepted["receipt"]["stageName"], "Prepare");
    let page = home
        .board(&member, json!({"action":"sync","after":0}))
        .unwrap();
    assert_eq!(page["resume"]["after"], 6);
    assert_eq!(page["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(page["tasks"][0]["stage"], 2);
    assert_eq!(
        home.board(
            &lead,
            json!({"action":"sync","after":6,"epoch":page["epoch"]})
        ),
        Err(Error::Stale)
    );
    home.board(&member, decision(6, "start", 2, 1)).unwrap();
    let mut revoke = access(7, "revoke");
    revoke["memberId"] = member_id;
    home.board(&lead, revoke).unwrap();
    assert_eq!(
        home.board(&member, decision(8, "submit", 2, 2)),
        Err(Error::Permissions)
    );
    home.board(&lead, decision(8, "reassign", 2, 2)).unwrap();
    home.board(&lead, decision(9, "start", 2, 2)).unwrap();
    home.board(&lead, decision(10, "submit", 2, 3)).unwrap();
    assert_eq!(
        home.board(&lead, decision(11, "accept", 2, 3)),
        Err(Error::Permissions)
    );
    let mut approve = decision(11, "accept", 2, 3);
    approve
        .as_object_mut()
        .unwrap()
        .extend(pin.as_object().unwrap().clone());
    home.store()
        .board_request(&approve.to_string(), true)
        .unwrap();
    assert_eq!(home.list(&lead)["tasks"][0]["status"], "accepted");
    let bytes = std::fs::read(path(&home)).unwrap();
    for token in [&member["token"], &lead["token"]] {
        let token = token.as_str().unwrap();
        assert!(!bytes.windows(token.len()).any(|w| w == token.as_bytes()));
        assert!(!page.to_string().contains(token));
    }
}

#[test]
fn linked_work_cannot_move_or_disappear_while_a_build_is_outstanding() {
    let home = Home::new();
    let pin = home.enabled();
    home.board(&pin, write(0, "release", "create")).unwrap();
    let mut link = decision(1, "link", 1, 0);
    link["link"] = json!({"machine":Uuid::new_v4().to_string(),"project":"sample","task":Uuid::new_v4().to_string()});
    home.board(&pin, link.clone()).unwrap();
    assert_eq!(home.list(&pin)["tasks"][0]["link"], link["link"]);
    home.board(&pin, decision(2, "start", 1, 0)).unwrap();
    let mut enqueue = decision(3, "job", 1, 1);
    enqueue["job"] = json!({"op":"enqueue","recipe":"manifest/1","sha256":"f".repeat(64)});
    let pending = home.board(&pin, enqueue).unwrap();
    assert_eq!(
        home.board(&pin, decision(3, "unlink", 1, 1)),
        Err(Error::Conflict)
    );
    assert_eq!(
        home.board(&pin, decision(3, "submit", 1, 1)),
        Err(Error::Conflict)
    );
    let disable = json!({"action":"disable","id":ID,"revision":pin["packageRevision"],"digest":pin["digest"]});
    assert_eq!(home.send(disable), Err(Error::Conflict));
    let mut cancel = decision(3, "job", 1, 1);
    cancel["job"] = json!({"op":"cancel","id":pending["job"]["id"],"revision":1});
    home.board(&pin, cancel).unwrap();
    home.board(&pin, decision(3, "unlink", 1, 1)).unwrap();
    assert!(home.list(&pin)["tasks"][0].get("link").is_none());
    home.change(ID, "disable");
}
