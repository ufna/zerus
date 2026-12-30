//! Qualification may take over only an initialized, idle current store.
//! The full service owns all migrations, custody selection and recovery.
use super::{resource_total, startup, HandoffLock, Location, Store, SCHEMA};
use crate::{desktop, platform};
use anyhow::{ensure, Result};
use rusqlite::Connection;
use zerus_client_core::desktop::ownership::State;
use zerus_desktop_migration::{canonical_uuid, HANDOFF_LOCK};

impl Store {
    pub(in crate::desktop) fn open_qualification(
        location: &Location,
        epoch: &str,
        owner: &platform::FileLock,
        handoff: &HandoffLock,
        background: bool,
    ) -> Result<Self> {
        ensure!(canonical_uuid(epoch), "invalid desktop service epoch");
        handoff.verify(location)?;
        let startup = startup::Startup::existing(location, owner)?;
        ensure!(
            startup.mode() == startup::Mode::Current,
            "qualification requires the current desktop schema"
        );
        let pin = startup.pin();
        let exclusion = || startup::check_exclusion(pin.root(), HANDOFF_LOCK, handoff.identity()?);
        exclusion()?;
        startup.reobserve()?;
        let (mut db, row_cache) = Self::connect(location, Some(&startup))?;
        let fragments = desktop::catalog_read::windows::install(&db)?;
        db.pragma_update(None, "synchronous", "FULL")?;

        // The snapshot used to prove absence must itself upgrade to the writer.
        // A competing change fails the transaction instead of being adopted.
        let tx = db.transaction()?;
        startup.bind(&tx)?;
        require_idle(&tx, &location.configuration)?;
        if background {
            let ownership = desktop::ownership::status_db(&tx, &location.configuration)?;
            let untouched: bool = tx.query_row(
                "SELECT epoch IS NULL AND reason='handoff_required' AND
                 NOT EXISTS(SELECT 1 FROM desktop_ownership_requests LIMIT 1)
                 FROM desktop_writer WHERE id=1 AND revoked=1",
                [],
                |row| row.get(0),
            )?;
            ensure!(
                untouched
                    && ownership.state == State::Passive
                    && ownership.revision == 0
                    && !ownership.rearm_required,
                "qualification background requires untouched ownership"
            );
        }
        ensure!(
            tx.execute(
                "UPDATE desktop_writer SET service_epoch=?1 WHERE id=1 AND revoked=1",
                [epoch]
            )? == 1,
            "desktop writer changed"
        );
        let generation = tx.query_one(
            "UPDATE service SET generation=generation+1,epoch=?1 WHERE id=1 AND epoch<>?1 RETURNING generation",
            [epoch], |r| r.get(0),
        )?;
        startup.verify()?;
        exclusion()?;
        tx.commit()?;
        db.pragma_update(None, "query_only", true)?;
        platform::sync_dir(&location.root)?;
        startup.verify()?;
        exclusion()?;
        let store = Self::from_connection(db, row_cache, fragments, Some(&startup), generation);
        store.check_service_scope(location, epoch)?;
        Ok(store)
    }
}

fn require_idle(db: &Connection, configuration: &str) -> Result<()> {
    let owner = desktop::ownership::status_db(db, configuration)?;
    ensure!(
        matches!(owner.state, State::Passive | State::Revoked)
            && owner.request_id.is_none()
            && owner.owner_epoch.is_none()
            && desktop::producer_prepared::inspect_db(db, configuration)?.is_none(),
        "desktop ownership requires the full service"
    );
    let (generation, epoch): (u64, String) = db.query_row(
        "SELECT s.generation,CAST(substr(CAST(s.epoch AS BLOB),1,37) AS TEXT) FROM service s
         JOIN desktop_writer w ON w.id=1 AND w.service_epoch=s.epoch
         WHERE s.id=1 AND typeof(s.epoch)='text' AND w.revoked=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    ensure!(
        generation > 0 && canonical_uuid(&epoch),
        "desktop store has not completed startup"
    );
    let idle: bool = db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger' AND tbl_name IN('service','desktop_writer'))
            AND NOT EXISTS(SELECT 1 FROM desktop_question_routes INDEXED BY desktop_question_routes_reserved WHERE state='reserved')
            AND NOT EXISTS(SELECT 1 FROM desktop_commands INDEXED BY desktop_commands_pending WHERE state='prepared')
            AND NOT EXISTS(SELECT 1 FROM desktop_ownership_requests INDEXED BY desktop_ownership_recent WHERE final=0)
            AND NOT EXISTS(SELECT 1 FROM desktop_attempts INDEXED BY desktop_attempt_state WHERE state='reserved')
            AND (SELECT count FROM desktop_attempt_totals WHERE state='reserved')=0
            AND (SELECT pending=0 AND in_flight=0 FROM desktop_read_totals WHERE id=1)
            AND NOT EXISTS(SELECT 1 FROM desktop_reads INDEXED BY desktop_reads_flying WHERE attempt IS NOT NULL)
            AND NOT EXISTS(SELECT 1 FROM desktop_reads INDEXED BY desktop_reads_due WHERE attempt IS NULL AND settled=0)
            AND NOT EXISTS(SELECT 1 FROM desktop_cache_operations INDEXED BY desktop_cache_drain WHERE undrained=1)
            AND NOT EXISTS(SELECT 1 FROM desktop_cache_operations INDEXED BY desktop_cache_state WHERE state IN('preparing','prepared','reserved'))",
        [], |r| r.get(0),
    )?;
    ensure!(idle, "pending desktop work requires the full service");
    require_workflows_idle(db)?;
    ensure!(
        resource_total(db, SCHEMA, 0)? == 0,
        "desktop resources have not drained"
    );
    Ok(())
}

// The compatibility reader proves only absence. Compare indexed live rows
// against the budgets without reading any task payloads or walking history.
fn require_workflows_idle(db: &Connection) -> Result<()> {
    let totals = zerus_desktop_ledger::operations::totals(db)?;
    let idle: bool = db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM desktop_operations INDEXED BY desktop_operations_policy WHERE policy_state IN('ready','review'))
            AND NOT EXISTS(SELECT 1 FROM desktop_operation_attempts INDEXED BY desktop_operation_busy WHERE drained=0)
            AND NOT EXISTS(SELECT 1 FROM desktop_operation_attempts INDEXED BY desktop_operation_recovery WHERE state='reserved')
            AND NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE name GLOB 'desktop_task_control_*')
            AND (SELECT active=0 FROM desktop_task_message_budget WHERE id=1)
            AND NOT EXISTS(SELECT 1 FROM desktop_task_messages INDEXED BY desktop_task_messages_pending WHERE drained=0)
            AND NOT EXISTS(SELECT 1 FROM desktop_task_messages INDEXED BY desktop_task_messages_pending
                           WHERE drained=1 AND phase IN('queued','reserved','running'))
            AND (SELECT rows=0 AND bytes=0 FROM desktop_task_message_input_budget WHERE id=1)
            AND NOT EXISTS(SELECT 1 FROM desktop_task_message_inputs INDEXED BY desktop_task_message_inputs_open
                           WHERE state NOT IN('removed','released'))",
        [], |r| r.get(0),
    )?;
    ensure!(
        totals.unsettled == 0 && totals.undrained == 0 && idle,
        "pending bundled workflow requires the full service"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn qualification_requires_an_idle_current_store_and_keeps_history_read_only() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let location = Location {
            root: temp.path().canonicalize()?.join("state/desktop"),
            configuration: "a".repeat(64),
        };
        location.prepare()?;
        let owner = location.lock()?;
        let held = location.handoff_lock()?;
        let epoch = Uuid::new_v4().to_string();
        let open = || Store::open_qualification(&location, &epoch, &owner, &held, false);
        assert!(open().is_err());
        assert!(!location.root.join("state.sqlite3").try_exists()?);

        let previous = Uuid::new_v4().to_string();
        let mut store = Store::open_owned(&location, &previous, &owner)?;
        let generation = store.generation;
        require_idle(&store.db, &location.configuration)?;
        for change in [
            "CREATE TRIGGER unexpected AFTER UPDATE ON service BEGIN UPDATE desktop_task_message_budget SET active=1; END",
            "CREATE TABLE desktop_task_control_slots(active)",
            "INSERT INTO desktop_question_routes(key,request_id,child_session_id,parent_session_id,question_id,created,state,code) VALUES(printf('%064d',0),printf('%036d',0),printf('%036d',0),printf('%036d',0),'item',0,'reserved','')",
            "UPDATE desktop_writer SET revoked=0",
            "UPDATE desktop_ownership SET state='draining'",
            "INSERT INTO desktop_ownership_requests VALUES('pending',1,'','','',0)",
            "INSERT INTO desktop_commands VALUES('pending','','manual',NULL,'prepared',NULL,0)",
            "UPDATE desktop_attempt_totals SET count=1 WHERE state='reserved'",
            "UPDATE desktop_read_totals SET pending=1",
            "UPDATE desktop_operation_totals SET unsettled=1",
            "UPDATE desktop_task_message_budget SET active=1",
            "INSERT INTO desktop_task_messages(request_id,task_id,fingerprint,source,plan,receipt,writer_epoch,phase,drained,created)
                VALUES('pending','','','','','','','queued',0,0)",
            "UPDATE desktop_task_message_input_budget SET rows=1,bytes=1",
            "INSERT INTO desktop_task_message_inputs VALUES(printf('%036d',0),1,printf('%064d',0),NULL,NULL,'reserved',0)",
            "DROP INDEX desktop_task_messages_pending",
            "DROP TABLE desktop_producer_prepared",
        ] {
            let tx = store.db.transaction()?;
            tx.execute_batch(change)?;
            assert!(require_idle(&tx, &location.configuration).is_err(), "{change}");
            tx.rollback()?;
        }
        store.db.pragma_update(None, "user_version", SCHEMA - 1)?;
        assert!(open().is_err());
        store.db.pragma_update(None, "user_version", SCHEMA)?;
        store.db.execute_batch(
            "INSERT INTO desktop_task_messages(request_id,task_id,fingerprint,source,plan,receipt,writer_epoch,phase,drained,created)
                VALUES('history','','','','','opaque','','unknown',1,0);
             UPDATE desktop_task_message_budget SET active=1;"
        )?;
        assert!(open().is_err());
        store.check_service_scope(&location, &previous)?;
        store
            .db
            .execute_batch("UPDATE desktop_task_message_budget SET active=0")?;
        drop(store);

        let passive = open()?;
        assert_eq!(passive.generation, generation + 1);
        passive.check_service_scope(&location, &epoch)?;
        let receipt: String = passive.db.query_row(
            "SELECT receipt FROM desktop_task_messages WHERE request_id='history'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(receipt, "opaque");
        assert!(passive
            .db
            .execute("UPDATE desktop_writer SET revoked=0", [])
            .is_err());
        drop(passive);

        let full = Store::open_owned(&location, &Uuid::new_v4().to_string(), &owner)?;
        assert_eq!(full.generation, generation + 2);
        Ok(())
    }
}
