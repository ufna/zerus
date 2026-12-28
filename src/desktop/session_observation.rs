//! A read-only local catalog observation for trusted desktop providers.
//! The caller resolves the binding. The host checks both the visible source
//! and the actual row before returning any facts. No scans or session cache.
use crate::{config::Config, desktop::store::Location, state::session_ops::Run};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::time::Duration;

const SQL: &str = "SELECT r.json FROM desktop_catalog_sources s
    JOIN desktop_catalog_owner o ON o.id=1 AND o.epoch=s.epoch
    JOIN desktop_catalog_rows r ON r.generation=s.visible AND r.key=?1
    WHERE s.computer='' AND s.epoch=?2 AND s.active=1 AND s.complete=1
    AND json_extract(s.hello,'$.machine_id')=?3 AND r.bytes<=1048576
    AND length(CAST(r.json AS BLOB))<=1048576 LIMIT 1";

pub(super) enum Selection<'a> {
    /// Older bindings record only a specific run, never a reusable label.
    Run(&'a str),
    Bound {
        target: Run<'a>,
        session_id: &'a str,
        launch_id: &'a str,
    },
}

impl<'a> Selection<'a> {
    fn run(&self) -> &'a str {
        match self {
            Self::Run(run) => run,
            Self::Bound { target, .. } => target.run_id,
        }
    }

    fn accepts(&self, agent: &str, row: &Value) -> bool {
        if row["agent"] != agent {
            return false;
        }
        match self {
            Self::Run(run) => row["run_id"] == *run,
            Self::Bound {
                target,
                session_id,
                launch_id,
            } => {
                target.matches_row(row)
                    && row["launch_id"] == *launch_id
                    // A legacy row can omit the ID. A present ID must match.
                    && row.get("session_id").is_none_or(|id| id == *session_id)
            }
        }
    }
}

pub(super) fn local_row(
    config: &Config,
    epoch: &str,
    machine: &str,
    agent: &str,
    selection: Selection<'_>,
) -> Result<Option<Value>, String> {
    let db = connection(config)?;
    let row: Option<String> = db
        .query_row(
            SQL,
            params![format!("run:{}", selection.run()), epoch, machine],
            |r| r.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some(row) = row else { return Ok(None) };
    let value = serde_json::from_str(&row).map_err(|error| error.to_string())?;
    Ok(selection.accepts(agent, &value).then_some(value))
}

fn connection(config: &Config) -> Result<Connection, String> {
    // Location resolves the configured state directory; SQLite still refuses
    // symlinks below it, including the database leaf.
    let location = Location::new(config).map_err(|_| String::from("Fleet location unavailable"))?;
    location
        .check_existing()
        .map_err(|_| String::from("Fleet location is not private"))?;
    crate::desktop::store::database_files(&location)
        .map_err(|_| String::from("Fleet database is not private"))?;
    let path = location.root.join("state.sqlite3");
    let identity = crate::sqlite_file::private(&path).map_err(|error| error.to_string())?;
    let db = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|error| error.to_string())?;
    crate::sqlite_file::bind_private(&db, &path, identity).map_err(|error| error.to_string())?;
    db.busy_timeout(Duration::from_millis(100))
        .map_err(|error| error.to_string())?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_rows_may_lack_an_id_but_never_override_a_bound_identity() {
        let binding = Selection::Bound {
            target: Run {
                name: "codex/example/test",
                run_id: "r",
                conversation_id: "",
            },
            session_id: "s",
            launch_id: "l",
        };
        let mut row = json!({"agent":"codex","name":"codex/example/test","run_id":"r","launch_id":"l","conversation_id":""});
        assert!(binding.accepts("codex", &row));
        for id in [Value::Null, json!(""), json!("other")] {
            row["session_id"] = id;
            assert!(!binding.accepts("codex", &row));
        }
        row["session_id"] = json!("s");
        assert!(binding.accepts("codex", &row));
        row["conversation_id"] = Value::Null;
        assert!(binding.accepts("codex", &row));
        row.as_object_mut().unwrap().remove("conversation_id");
        assert!(!binding.accepts("codex", &row));
        assert!(!binding.accepts("kimi", &row));
        assert!(Selection::Run("r").accepts("codex", &row));
        assert!(!Selection::Run("r").accepts("kimi", &row));
    }
    #[test]
    fn fleet_query_is_indexed_by_generation_and_key_and_requires_the_current_complete_source() {
        let db = Connection::open_in_memory().unwrap();
        zerus_desktop_catalog::migrate(&db).unwrap();
        let mut s = db.prepare(&format!("EXPLAIN QUERY PLAN {SQL}")).unwrap();
        let details = s
            .query_map(params!["run:run", "epoch", "machine"], |r| {
                r.get::<_, String>(3)
            })
            .unwrap()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert!(
            details.iter().any(|r| r.contains("generation=? AND key=?")),
            "{details:?}"
        );
        assert!(db
            .query_row(SQL, params!["run:run", "epoch", "machine"], |r| r
                .get::<_, String>(0))
            .optional()
            .unwrap()
            .is_none());
    }
}
