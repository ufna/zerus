//! Read the last shared observation from a schema 4 board. A history read
//! cannot publish another snapshot or ask a native team for current work.
use super::{auth, uuid, Error, Result, MAX_REVISION};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use zerus_client_core::desktop::team_person_actions::{digest, WorkState};

// Milliseconds must also be representable by Date in the board UI.
const LAST_DATE: u64 = 8_640_000_000_000_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    holder: String,
    board_revision: u64,
    native_revision: u64,
    state: WorkState,
    report: bool,
    checked_at: u64,
}

impl Snapshot {
    fn public(&self) -> Value {
        json!({"state":self.state,"report":self.report,"checkedAt":self.checked_at})
    }
}

// Rows are always taken from a validated, bounded plan. Only the exact
// originating developer and the leads may see a result for a live attempt.
fn checksum(epoch: &str, row: &Value, request: &str, data: &str) -> Result<String> {
    digest(&(
        epoch,
        &row["id"],
        &row["attempt"],
        &row["stage"],
        &row["round"],
        &row["memberId"],
        request,
        data,
    ))
    .ok_or(Error::Storage)
}

fn read(db: &Connection, epoch: &str, row: &Value, revision: u64) -> Result<Option<Snapshot>> {
    let task = row["id"].as_str().ok_or(Error::Storage)?;
    let attempt = row["attempt"].as_i64().ok_or(Error::Storage)?;
    let mut statement = db.prepare_cached(
        "SELECT CASE WHEN length(CAST(r.data AS BLOB)) BETWEEN 1 AND 512 THEN r.data END,
            CASE WHEN length(CAST(r.checksum AS BLOB))=64 THEN r.checksum END,
            CASE WHEN length(CAST(h.request AS BLOB))=36 THEN h.request END
         FROM team_results r LEFT JOIN native_handoffs h ON h.task=r.task AND h.attempt=r.attempt
         WHERE r.task=? AND r.attempt=?",
    )?;
    let item: Option<(String, String, String)> = statement
        .query_row(params![task, attempt], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((data, saved, request)) = item else {
        return Ok(None);
    };
    let snapshot: Snapshot = serde_json::from_str(&data).map_err(|_| Error::Storage)?;
    if !uuid(&request)
        || !zerus_client_core::desktop::digest(&snapshot.holder)
        || checksum(epoch, row, &request, &data)? != saved
        || !(1..=revision).contains(&snapshot.board_revision)
        || !(1..=MAX_REVISION).contains(&snapshot.native_revision)
        || !(1..=LAST_DATE).contains(&snapshot.checked_at)
    {
        return Err(Error::Storage);
    }
    Ok(Some(snapshot))
}

pub(super) fn project(
    db: &Connection,
    key: &str,
    id: &str,
    actor: &auth::Principal,
    reply: &mut Value,
) -> Result<()> {
    if !actor.protected() || !db.table_exists(None, "team_results")? {
        return Ok(());
    }
    let epoch = auth::owner_epoch(key, id)?;
    let revision = reply["revision"].as_u64().ok_or(Error::Storage)?;
    // At most 32 primary key lookups, independent of the history size.
    for row in reply["plan"]["tasks"]
        .as_array_mut()
        .ok_or(Error::Storage)?
    {
        if row["role"] == "developer"
            && (row["status"] == "assigned" || row["status"] == "working")
            && (actor.lead() || actor.worker(row))
        {
            if let Some(snapshot) = read(db, &epoch, row, revision)? {
                row["teamResult"] = snapshot.public();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use zerus_extension_contract::board::{Request, WORKSPACE};

    const KEY: &str = "00000000-0000-4000-8000-000000000001";
    const ID: &str = "ember.studio";
    const MEMBER: &str = "00000000-0000-4000-8000-000000000002";
    const OTHER: &str = "00000000-0000-4000-8000-000000000003";
    const ORIGINAL: &str = "00000000-0000-4000-8000-000000000004";

    fn legacy_snapshot() -> (Connection, Value) {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE owner(singleton INTEGER PRIMARY KEY, protected INTEGER);
            INSERT INTO owner VALUES(1,1);
            CREATE TABLE members(member TEXT PRIMARY KEY,role TEXT,fingerprint TEXT UNIQUE);
            CREATE TABLE native_handoffs(task TEXT,attempt INTEGER,request TEXT,PRIMARY KEY(task,attempt));
            CREATE TABLE team_results(task TEXT PRIMARY KEY,attempt INTEGER,data TEXT,checksum TEXT);
            PRAGMA user_version=4;").unwrap();
        for (id, token) in [(MEMBER, "a"), (OTHER, "b")] {
            let hash = format!("{:x}", Sha256::digest(token.repeat(64).as_bytes()));
            db.execute(
                "INSERT INTO members VALUES(?,'member',?)",
                params![id, hash],
            )
            .unwrap();
        }
        let row = json!({"id":"one","memberId":MEMBER,"role":"developer","status":"assigned",
                         "attempt":1,"stage":1,"round":1});
        let data = json!({"holder":"c".repeat(64),"board_revision":5,"native_revision":9,
                          "state":"reported","report":true,"checked_at":1000})
        .to_string();
        let sum = checksum(&auth::owner_epoch(KEY, ID).unwrap(), &row, ORIGINAL, &data).unwrap();
        db.execute("INSERT INTO native_handoffs VALUES('one',1,?)", [ORIGINAL])
            .unwrap();
        db.execute(
            "INSERT INTO team_results VALUES('one',1,?,?)",
            params![data, sum],
        )
        .unwrap();
        db.execute_batch("PRAGMA query_only=ON;").unwrap();
        (db, json!({"revision":5,"plan":{"tasks":[row]}}))
    }

    fn view(db: &Connection, mut plan: Value, token: Option<&str>) -> Result<Value> {
        let mut input = json!({"api":WORKSPACE,"action":"plan","id":ID,
            "packageRevision":2,"digest":"d".repeat(64)});
        if let Some(token) = token {
            input["token"] = json!(token.repeat(64));
        }
        let request = Request::parse(&input.to_string()).unwrap();
        let actor = auth::authorize(db, &request, true, KEY, &mut plan)?;
        project(db, KEY, ID, &actor, &mut plan)?;
        Ok(plan["plan"]["tasks"][0]["teamResult"].clone())
    }

    #[test]
    fn only_the_owner_and_eligible_member_read_the_old_three_field_result() {
        let (db, plan) = legacy_snapshot();
        let shared = json!({"state":"reported","report":true,"checkedAt":1000});
        assert_eq!(view(&db, plan.clone(), None).unwrap(), shared);
        assert_eq!(view(&db, plan.clone(), Some("a")).unwrap(), shared);
        assert_eq!(view(&db, plan.clone(), Some("b")).unwrap(), Value::Null);
        for (field, changed) in [
            ("attempt", json!(2)),
            ("status", json!("submitted")),
            ("role", json!("reviewer")),
        ] {
            let mut successor = plan.clone();
            successor["plan"]["tasks"][0][field] = changed;
            assert_eq!(view(&db, successor, None).unwrap(), Value::Null);
        }
    }

    #[test]
    fn an_older_plan_or_missing_witness_cannot_project_a_different_result() {
        let (db, plan) = legacy_snapshot();
        let mut stale = plan.clone();
        stale["revision"] = json!(4);
        assert_eq!(view(&db, stale, None), Err(Error::Storage));
        let mut changed = plan.clone();
        changed["plan"]["tasks"][0]["memberId"] = json!(OTHER);
        assert_eq!(view(&db, changed, Some("b")), Err(Error::Storage));
        db.execute_batch(
            "PRAGMA query_only=OFF; DELETE FROM native_handoffs; PRAGMA query_only=ON;",
        )
        .unwrap();
        assert_eq!(view(&db, plan, None), Err(Error::Storage));
    }
}
