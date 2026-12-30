//! A durable Teams handle or an exact run, with optional provider evidence.
use super::local::{configured_root, launch_record, Reads};
use super::unix::*;
use super::LaunchRecord;
use std::{path::Path, time::Instant};

/// What a team member's durable handle, its session's own `session_id`,
/// resolves to now (zerus-63rru.53). Unlike the launch's evidence, which is
/// gone once the first run ends or after a week, the handle lasts as long
/// as the session's record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TeamSession {
    /// The live or saved record that carries the handle and the bound launch.
    Record(LaunchRecord),
    /// No live or saved session carries the handle: it was archived or
    /// forgotten, or an older hgs rewrote its record without the ID.
    Gone,
    /// The session that carries the handle names another launch's ID, or
    /// none without having started fresh.
    LaunchChanged,
    /// The session started fresh (`hgs resume --fresh`): its record keeps
    /// the session ID but no launch ID. A fresh conversation is another
    /// executor of tasks, so the binding ends here.
    StartedFresh,
    /// A fault, a bound or the deadline; another read may answer.
    Unavailable,
}
/// The session whose durable ID is `session`, bound to launch `launch`:
/// its own record in the ID layout, else the ID index's label, else the
/// label `hint` (the name at binding) with at most three rename hops. Every
/// record read must carry the ID; the answer is a record only when it also
/// carries `launch`. Bounded and pinned like [`super::observe_local_launch`].
pub(crate) fn observe_team_session(
    state: &Path,
    session: &str,
    launch: &str,
    agent: &str,
    hint: &str,
    deadline: Instant,
) -> TeamSession {
    read_session(state, session, launch, agent, hint, deadline, false)
}
/// The availability scan reads the main-turn provider evidence with the
/// same pinned identity. Other Teams readers need only that identity.
pub(crate) fn observe_team_session_for_availability(
    state: &Path,
    session: &str,
    launch: &str,
    agent: &str,
    hint: &str,
    deadline: Instant,
) -> TeamSession {
    read_session(state, session, launch, agent, hint, deadline, true)
}

/// The most rename shadows the label hint is followed through.
const HOPS: usize = 3;
/// Whether `v` is the live or saved record of session `id`: it carries the
/// ID, is no rename shadow and no archive.
fn carries(v: &Value, id: &str) -> bool {
    v["session_id"] == id && v["rename_shadow"] != true && unarchived(v)
}

fn unarchived(v: &Value) -> bool {
    v.get("archive_id")
        .is_none_or(|a| a.is_null() || a.as_str() == Some(""))
}
/// Whether `v` lost its launch ID by starting fresh: a fresh start carries
/// no launch ID and marks the record with `fresh_from` until its new
/// conversation starts, then with a `session_clear` whose source is
/// `fresh_start` (`clear_context::carry_fresh_start`, `observe_start`).
fn started_fresh(v: &Value) -> bool {
    let launch = &v["launch_id"];
    (launch.is_null() || launch.as_str() == Some(""))
        && (v["fresh_from"].is_object() || v["session_clear"]["source"] == "fresh_start")
}
/// The handle's own routes: its record in the ID layout, else the ID index's
/// label. An index entry whose label now holds another record is a stale
/// cache entry and a miss, never a fault: the index is not a source of truth.
fn by_handle(state: &Path, id: &str, agent: &str, r: &mut Reads<'_>) -> Checked<Option<Value>> {
    let folder = if matches!(agent, "dsh" | "opencode") {
        state.join(agent).join("sessions")
    } else {
        state.join("sessions")
    };
    if let Some(v) = r.read(&folder.join(format!("{id}.json")), RAW)? {
        if v["session_id"] != id || v["layout"] != "id" {
            return Err(Fault);
        }
        return Ok(carries(&v, id).then_some(v));
    }
    let Some(index) = r.read(&state.join("ids").join(format!("{id}.json")), SMALL)? else {
        return Ok(None);
    };
    let value = r.label(state, text(&index, "name")?)?;
    Ok(value.filter(|v| carries(v, id)))
}
/// The label at binding, through at most [`HOPS`] rename shadows of this
/// same session (a legacy rename leaves a shadow at the old label).
fn by_hint(state: &Path, id: &str, hint: &str, r: &mut Reads<'_>) -> Checked<Option<Value>> {
    if hint.is_empty() {
        return Ok(None);
    }
    let mut label = hint.to_owned();
    for _ in 0..=HOPS {
        let Some(v) = r.label(state, &label)? else {
            return Ok(None);
        };
        if v["session_id"] != id {
            return Ok(None);
        }
        if v["rename_shadow"] != true {
            return Ok(carries(&v, id).then_some(v));
        }
        label = text(&v, "rename_target")?.to_owned();
    }
    Ok(None)
}
fn selected_session(
    state: &Path,
    id: &str,
    launch: &str,
    agent: &str,
    hint: &str,
    r: &mut Reads<'_>,
    provider: bool,
) -> Checked<TeamSession> {
    if !canonical(id) || !canonical(launch) {
        return Err(Fault);
    }
    let found = match by_handle(state, id, agent, r)? {
        Some(v) => Some(v),
        None => by_hint(state, id, hint, r)?,
    };
    let Some(v) = found else {
        return Ok(TeamSession::Gone);
    };
    if v["launch_id"] != launch {
        return Ok(if started_fresh(&v) {
            TeamSession::StartedFresh
        } else {
            TeamSession::LaunchChanged
        });
    }
    observed_record(&v, state, r, provider)
}

fn observed_record(
    v: &Value,
    state: &Path,
    r: &mut Reads<'_>,
    provider: bool,
) -> Checked<TeamSession> {
    let progress = provider
        .then(|| {
            ["last_main_progress_at", "turn_started"]
                .iter()
                .filter_map(|field| v[field].as_f64())
                .reduce(f64::max)
                .map(|t| (t * 1000.0).round() as i64)
        })
        .flatten();
    let mut stop = provider
        .then(|| crate::state::team_provider_stop::saved_stop(v))
        .flatten();
    if stop.is_some_and(|stop| {
        stop.kind == crate::state::team_provider_stop::ProviderStopKind::Provider
    }) {
        let owner = crate::state::storage::owner_key(v);
        let job = state.join("recovery/jobs").join(format!("{owner}.json"));
        match r.read(&job, RAW) {
            Ok(job)
                if !job
                    .as_ref()
                    .is_some_and(|job| crate::state::recovery::same_active_failure(v, job)) => {}
            _ => stop = None,
        }
    }
    let mut found = launch_record(v)?;
    found.provider = provider.then(|| {
        Box::new(crate::state::team_provider_stop::ProviderObservation {
            stop,
            progress_ms: progress,
        })
    });
    Ok(TeamSession::Record(found))
}
fn read_session(
    state: &Path,
    id: &str,
    launch: &str,
    agent: &str,
    hint: &str,
    deadline: Instant,
    provider: bool,
) -> TeamSession {
    pinned_session_read(state, deadline, |state, r| {
        selected_session(state, id, launch, agent, hint, r, provider)
    })
}

/// Resolve an exact run using its bounded catalog route and the same pinned
/// record reader as launch-bound provider stops.
pub(crate) fn observe_team_run_for_provider(
    state: &Path,
    run: &str,
    id: &str,
    agent: &str,
    hint: &str,
    deadline: Instant,
) -> TeamSession {
    pinned_session_read(state, deadline, |state, r| {
        let row = if id.is_empty() {
            // A legacy record may have only the current catalog label.
            r.label(state, hint)?.filter(unarchived)
        } else if canonical(id) {
            match by_handle(state, id, agent, r)? {
                Some(record) => Some(record),
                None => by_hint(state, id, hint, r)?,
            }
        } else {
            return Err(Fault);
        };
        let Some(row) = row else {
            return Ok(TeamSession::Gone);
        };
        if run.is_empty() || row["run_id"] != run || row["agent"] != agent {
            return Ok(TeamSession::LaunchChanged);
        }
        observed_record(&row, state, r, true)
    })
}

fn pinned_session_read(
    state: &Path,
    deadline: Instant,
    read: impl FnOnce(&Path, &mut Reads<'_>) -> Checked<TeamSession>,
) -> TeamSession {
    let Ok(state) = configured_root(state, deadline) else {
        return TeamSession::Unavailable;
    };
    let mut counts = Counts {
        deadline: Some(deadline),
        ..Counts::default()
    };
    let mut r = Reads::new(&mut counts);
    let result = read(&state, &mut r).and_then(|result| r.finish().map(|()| result));
    if Instant::now() >= deadline {
        return TeamSession::Unavailable;
    }
    result.unwrap_or(TeamSession::Unavailable)
}

#[cfg(test)]
mod tests;
