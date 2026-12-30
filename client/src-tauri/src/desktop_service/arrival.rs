//! One local launch in the isolated live-status arrival benchmark.
//! Timings share the driver's wall clock. No identities leave this process.
use super::{CatalogPage, Change, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default, serde::Serialize)]
struct Sample {
    pages: usize,
    checks: usize,
    prefix: usize,
    advanced: Option<u64>,
    baseline: Option<u64>,
    journal: Option<u64>,
    push: Option<u64>,
    pull: Option<u64>,
}

struct Probe {
    name: String,
    sample: Mutex<Sample>,
}

fn probe() -> Option<&'static Probe> {
    static PROBE: OnceLock<Option<Probe>> = OnceLock::new();
    PROBE
        .get_or_init(|| {
            if std::env::var("ZERUS_CLIENT_PERF").ok()? != "live-status" {
                return None;
            }
            let label = std::env::var("ZERUS_CLIENT_PERF_LABEL").ok()?;
            let (tag, _) = label.strip_suffix(":select:arrival")?.split_once(':')?;
            let nonce = tag.strip_prefix("latency-")?;
            if nonce.len() != 12 || !nonce.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            Some(Probe {
                name: format!("codex/p/{tag}"),
                sample: Mutex::default(),
            })
        })
        .as_ref()
}

fn ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(super) fn page(computer: &str, page: &CatalogPage) {
    let Some(p) = probe() else { return };
    if computer.is_empty() && page.start_revision.is_some() {
        let mut s = p.sample.lock().unwrap();
        s.pages += 1;
        if page.revision > page.start_revision {
            s.advanced.get_or_insert_with(ms);
        }
        if page.next_cursor.is_none() {
            s.baseline.get_or_insert_with(ms);
        }
    }
}

pub(super) fn neighbours(available: usize, requested: bool, searched: bool, rows: usize) {
    if probe().is_some() {
        eprintln!(
            "zerus-client perf: live-status {}",
            serde_json::json!({"native_neighbours": {
                "available": available, "requested": requested, "searched": searched, "rows": rows
            }})
        );
    }
}

pub(super) fn checked(prefix: usize) {
    if let Some(p) = probe() {
        let mut sample = p.sample.lock().unwrap();
        sample.checks += 1;
        sample.prefix = prefix;
    }
}

pub(super) fn row(change: &Change, journal: bool) {
    let Some(p) = probe() else { return };
    if let Change::Upsert { computer, row, .. } = change {
        if computer.is_local() && row.name == p.name {
            let mut s = p.sample.lock().unwrap();
            if journal {
                s.journal.get_or_insert_with(ms);
            } else {
                s.push.get_or_insert_with(ms);
            }
        }
    }
}

pub(crate) fn pulled(batch: &zerus_client_core::Batch) {
    let Some(p) = probe() else { return };
    if batch
        .upserts
        .iter()
        .any(|r| r.computer.is_local() && r.row.name == p.name)
    {
        let mut s = p.sample.lock().unwrap();
        if s.pull.is_none() {
            s.pull = Some(ms());
            eprintln!(
                "zerus-client perf: live-status {}",
                serde_json::json!({"native": &*s})
            );
        }
    }
}
