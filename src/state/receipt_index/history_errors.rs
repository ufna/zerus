//! Scope only verified conflicts. The original and the replacement both
//! remain affected. Unattributed errors fail closed, including a legacy
//! catalog until the worker has re-read the originals. No receipt is altered.
use super::*;

pub(super) fn install(db: &Connection) -> Result<()> {
    sql(db.execute_batch(
        "CREATE TABLE IF NOT EXISTS receipt_history_conflicts(
            source TEXT NOT NULL,name TEXT NOT NULL,old_scope TEXT NOT NULL,new_scope TEXT NOT NULL,
            PRIMARY KEY(source,name));
         CREATE INDEX IF NOT EXISTS receipt_conflict_old ON receipt_history_conflicts(source,old_scope);
         CREATE INDEX IF NOT EXISTS receipt_conflict_new ON receipt_history_conflicts(source,new_scope);
         CREATE TABLE IF NOT EXISTS receipt_conflict_counts(source TEXT PRIMARY KEY,n INTEGER NOT NULL);
         CREATE TRIGGER IF NOT EXISTS receipt_conflict_add AFTER INSERT ON receipt_history_conflicts BEGIN
           INSERT INTO receipt_conflict_counts VALUES(NEW.source,1)
             ON CONFLICT(source) DO UPDATE SET n=n+1;
         END;
         CREATE TRIGGER IF NOT EXISTS receipt_conflict_remove AFTER DELETE ON receipt_history_conflicts BEGIN
           UPDATE receipt_conflict_counts SET n=n-1 WHERE source=OLD.source;
         END;
         CREATE TRIGGER IF NOT EXISTS receipt_conflict_clear AFTER DELETE ON receipt_errors BEGIN
           DELETE FROM receipt_history_conflicts WHERE source=OLD.source AND name=OLD.name;
         END;
         CREATE TRIGGER IF NOT EXISTS receipt_conflict_change AFTER UPDATE ON receipt_errors BEGIN
           DELETE FROM receipt_history_conflicts WHERE source=OLD.source AND name=OLD.name;
         END;",
    ))
}

fn key(agent: &str, conversation: &str, run: &str) -> String {
    if conversation.is_empty() {
        hash(&json!([agent, "run", run]).to_string())
    } else {
        hash(&json!([agent, "conversation", conversation]).to_string())
    }
}

/// Called in the same writer transaction as the error. A conversation-less
/// receipt is conservatively bound to its run even before the first prompt pin.
pub(super) fn attribute(
    db: &Connection,
    source: Source,
    name: &str,
    old: &CachedRow,
    new: &Binding,
) -> Result<()> {
    record(db, source, name, old, Some(new))
}

pub(super) fn missing(db: &Connection, source: Source, name: &str, old: &CachedRow) -> Result<()> {
    record(db, source, name, old, None)
}

fn record(
    db: &Connection,
    source: Source,
    name: &str,
    old: &CachedRow,
    new: Option<&Binding>,
) -> Result<()> {
    if old.conversation.is_empty() && old.run.is_empty() {
        return Ok(());
    }
    let before = key(&old.agent, &old.conversation, &old.run);
    let after = new
        .map(|b| key(&b.agent, &b.conversation, &b.run))
        .unwrap_or_else(|| before.clone());
    sql(db.execute("INSERT INTO receipt_history_conflicts VALUES(?,?,?,?)
        ON CONFLICT(source,name) DO UPDATE SET old_scope=excluded.old_scope,new_scope=excluded.new_scope",
        params![source.key(),name,before,after]))?;
    Ok(())
}

pub(super) fn unrelated(db: &Connection, scope: &Scope, errors: i64) -> Result<bool> {
    let source = scope.source.key();
    if !sql(db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='receipt_conflict_counts' AND type='table')",[], |r|r.get::<_,bool>(0)))? {
        return Ok(false);
    }
    let count = sql(db
        .query_row(
            "SELECT n FROM receipt_conflict_counts WHERE source=?",
            [source],
            |r| r.get::<_, i64>(0),
        )
        .optional())?;
    if count != Some(errors) {
        return Ok(false);
    }
    let current = key(&scope.agent, &scope.conversation, &scope.run);
    let original = key(&scope.agent, "", &scope.run);
    sql(db.query_row(
       "SELECT NOT EXISTS(SELECT 1 FROM receipt_history_conflicts WHERE source=?1 AND old_scope IN (?2,?3))
            AND NOT EXISTS(SELECT 1 FROM receipt_history_conflicts WHERE source=?1 AND new_scope IN (?2,?3))",
       params![source,current,original],|r|r.get(0)))
}
