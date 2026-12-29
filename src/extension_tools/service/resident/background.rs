//! One bounded, off-actor executor for the local registry. No per-session
//! watcher, no fleet traversal, no terminal subscription and no renderer.
use super::{invoke, native, now, settle, store, Entry, Event, Result, Store};
use crate::platform;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const SAMPLE: Duration = Duration::from_secs(1);
const DISCOVER: Duration = Duration::from_secs(4);
const MIN_INTERVAL: Duration = Duration::from_millis(250);

pub(crate) struct Worker {
    stop: Arc<AtomicBool>,
    job: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(state: &Path, owner: Arc<platform::FileLock>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let state = state.to_owned();
        // Revocation and rearm can reuse the same desktop process and epoch.
        let epoch = uuid::Uuid::new_v4().to_string();
        let job = thread::Builder::new()
            .name("extension-services".into())
            .spawn(move || {
                let _owner = owner;
                let root = store::path(&state);
                let mut live = None;
                while !stopping.load(Ordering::Acquire) {
                    let delay = if native::matches_root(&state) {
                        scan(&root, &epoch, &stopping, &mut live).unwrap_or(DISCOVER)
                    } else {
                        DISCOVER
                    };
                    if !stopping.load(Ordering::Acquire) {
                        thread::park_timeout(delay);
                    }
                }
            })
            .ok();
        Self { stop, job }
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(job) = &self.job {
            job.thread().unpark();
        }
    }

    pub fn drained(&mut self) -> bool {
        if self.job.as_ref().is_some_and(|job| !job.is_finished()) {
            return false;
        }
        if let Some(job) = self.job.take() {
            let _ = job.join();
        }
        true
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.request_stop();
    }
}

fn scan(
    root: &Path,
    epoch: &str,
    stop: &AtomicBool,
    live: &mut Option<std::fs::File>,
) -> Result<Duration> {
    let Some(mut store) = Store::open(root)? else {
        *live = None;
        return Ok(DISCOVER);
    };
    if live.is_none() || store.active().as_deref() != Some(epoch) {
        *live = Some(store.publish(epoch)?);
    }
    let mut delay = DISCOVER;
    for entry in store.list()? {
        if stop.load(Ordering::Acquire) {
            break;
        }
        if !entry.enabled || entry.fault {
            continue;
        }
        delay = delay.min(poll(&mut store, entry, epoch, stop).unwrap_or(SAMPLE));
    }
    Ok(delay.max(MIN_INTERVAL))
}

fn poll(store: &mut Store, s: Entry, epoch: &str, stop: &AtomicBool) -> Result<Duration> {
    let _lease = store.lease(&s)?;
    store.get(&s.pin)?;
    if s.admitted {
        settle(store, &s)?;
        return Ok(SAMPLE);
    }
    let status = native::observe(&s.target).unwrap_or(3);
    if stop.load(Ordering::Acquire) {
        return Ok(SAMPLE);
    }
    let mut next = s.clone();
    next.observations = super::watch::sample(&s.grants);
    let set_changed = next.observations != s.observations;
    if let Some(offer) = &s.pending {
        // A combined snapshot cannot be trusted across an observation gap.
        // An admitted send was already handled above and is never replayed.
        if ((s.grants.watch.is_some() || s.grants.reply)
            && (set_changed || s.observed != status || s.epoch != epoch))
            || (s.grants.reply && native::reply_launch(&s.target).as_deref() != s.reply_launch())
        {
            super::finish(store, &s, super::Outcome::Refused, false)?;
            return Ok(SAMPLE);
        }
        if offer.interrupt.is_some() && super::interrupt::sample(&s, status) != offer.interrupt {
            // An unadmitted request is never retargeted to a newer turn.
            super::finish(store, &s, super::Outcome::Refused, false)?;
            return Ok(SAMPLE);
        }
        // Never allow an outstanding proposal to enqueue another. A status
        // change invalidates a native review, even if the run later goes idle.
        if s.observed != status || s.epoch != epoch {
            next.observed = status;
            next.epoch = epoch.to_owned();
            store.save(&s, &mut next)?;
        }
        return Ok(SAMPLE);
    }
    let changed = super::follow::refresh(store, &mut next, s.epoch != epoch)?;
    next.turn = super::interrupt::sample(&s, status);
    if next.turn != s.turn {
        // A new task can begin without any idle sample in between. Invalidate
        // old actions and deliver an observation even if status is unchanged.
        next.epoch.clear();
    }
    let time = now()?;
    let Some(event) = event(&mut next, epoch, status, time, set_changed)? else {
        if changed && !stop.load(Ordering::Acquire) {
            store.save(&s, &mut next)?;
        }
        return Ok(delay(&next, time));
    };
    let resumed = matches!(event, Event::Status(_)) && s.observed == status && !set_changed;
    if invoke(store, &s, &mut next, event, true).is_err() {
        // An invalid result or unavailable confinement must not produce an
        // unbounded retry loop. Leave the last valid view and private bytes.
        next = s.clone();
        next.fault = true;
        next.due = None;
    } else if resumed && next.output.wake_ms == s.output.wake_ms {
        // Refreshing an unchanged snapshot cannot defer an outstanding wake.
        if let (Some(a), Some(b)) = (next.due, s.due) {
            next.due = Some(a.min(b));
        }
    }
    if !stop.load(Ordering::Acquire) {
        store.save(&s, &mut next)?;
    }
    Ok(delay(&next, now()?))
}

fn event(
    s: &mut Entry,
    epoch: &str,
    status: u32,
    time: u64,
    set_changed: bool,
) -> Result<Option<Event>> {
    if s.epoch != epoch || s.observed != status || set_changed {
        // After a restart the exact intervening transitions are unknown.
        // Leave a cursor gap and project a fresh snapshot first.
        let skip = s.cursor != 0 && s.epoch != epoch;
        s.cursor = s
            .cursor
            .checked_add(if skip { 2 } else { 1 })
            .ok_or("cursor")?;
        s.observed = status;
        s.epoch = epoch.to_owned();
        return Ok(Some(Event::Status(status)));
    }
    Ok(s.due.filter(|due| *due <= time).map(|_| Event::Wake))
}

fn delay(s: &Entry, now: u64) -> Duration {
    s.due
        .map(|due| Duration::from_millis(due.saturating_sub(now)))
        .unwrap_or(SAMPLE)
        .min(SAMPLE)
}
