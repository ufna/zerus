//! Bounded lookups for ordinary provider documents in an existing v1 cache.
//! The unique source/message key locates the hit. Never scan a whole source,
//! mix in journal copies or rebuild a cache just to add a preview.
use super::*;
use search::context::{Reads, Row, Window};

pub(super) fn transcript(
    db: &Connection,
    key: &str,
    replaced: Option<&BTreeSet<String>>,
    hit: &Value,
    reads: &mut Reads,
    upper: i64,
) -> rusqlite::Result<Window> {
    let mut window = Window::default();
    let source = string(hit, "source");
    if !matches!(
        source,
        "claude_transcript" | "codex_transcript" | "kimi_wire"
    ) || !reads.available()
    {
        return Ok(window);
    }
    let anchor: i64 = db.query_row(
        "SELECT m.id FROM sources s JOIN messages m ON m.source=s.id
          WHERE s.id=? AND s.active=1 AND m.message=? AND m.id<=?
          AND json_extract(m.body,'$.source')=? AND json_extract(m.body,'$.at')=?",
        params![
            key,
            string(hit, "message_id"),
            upper,
            source,
            hit["at"].as_f64()
        ],
        |row| row.get(0),
    )?;
    for (before, order, lo, hi) in [
        (true, "DESC", anchor.saturating_sub(128), anchor - 1),
        (
            false,
            "ASC",
            anchor + 1,
            upper.min(anchor.saturating_add(128)),
        ),
    ] {
        if !reads.available() {
            break;
        }
        // Public transcript rows are delivered in file order. Other sources
        // can interleave between batches, so bound the rowid range as well.
        let mut query = db.prepare_cached(&format!(
            "SELECT octet_length(body), CASE WHEN octet_length(body)<=?4 THEN body END
             FROM messages NOT INDEXED WHERE id BETWEEN ?1 AND ?2 AND source=?3
             ORDER BY id {order} LIMIT ?5"
        ))?;
        let mut rows = query.query(params![lo, hi, key, reads.bytes, reads.records.min(32)])?;
        while reads.available() {
            let Some(row) = rows.next()? else {
                break;
            };
            reads.records -= 1;
            let size: usize = row.get(0)?;
            if size > reads.bytes {
                reads.bytes = 0;
                break;
            }
            reads.bytes -= size;
            let Ok(body) = row.get_ref(1)?.as_str() else {
                break;
            };
            let Ok(message) = serde_json::from_str::<Message>(body) else {
                break;
            };
            if message.source != source || replaced.is_some_and(|ids| ids.contains(&message.id)) {
                continue;
            }
            if let Some(item) = Row::from_message(&message) {
                if window.add(before, item, hit) {
                    break;
                }
            }
        }
    }
    Ok(window)
}
