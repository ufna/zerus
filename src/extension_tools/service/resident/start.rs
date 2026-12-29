//! One native, user-confirmed blank launch. The module supplies a purpose
//! for display only. It never supplies argv or acquires a second target.
use super::*;
use crate::desktop::creation_launch::{run_guarded, Ended};
use crate::state::{
    launch_identity::address, live_checkout::Pin as PathPin, WorktreeControl, WorktreeStep,
};
use std::os::unix::process::CommandExt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zerus_client_core::run::custody::InheritedLock;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Launch {
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<Uuid>,
    until: u64,
}

const WINDOW_MS: u64 = 300_000;

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Placement {
    folder: String,
    branch: String,
}

impl Placement {
    pub fn from_plan(plan: &native::Start) -> Option<Self> {
        plan.worktree.as_ref().map(|t| Self {
            folder: t.folder.clone(),
            branch: t.branch.clone(),
        })
    }
    pub fn valid(&self, token: Uuid) -> bool {
        self.branch == format!("work-{:.8}", token.to_string())
            && protocol::label(&self.folder, 1024)
            && Path::new(&self.folder).is_absolute()
            && self.folder.ends_with(&format!("-{}", self.branch))
    }
}

// Git's owned creation has a separate, bounded five-minute checkout budget.
const CHECKOUT_MS: u64 = 315_000;

impl Launch {
    pub fn valid(&self, token: Uuid, separate: bool) -> bool {
        !self.id.is_nil()
            && self.id != token
            && self.worktree.is_some() == separate
            && self
                .worktree
                .is_none_or(|id| !id.is_nil() && id != token && id != self.id)
    }
    pub(super) fn waiting(&self, time: u64) -> bool {
        let window = WINDOW_MS
            + if self.worktree.is_some() {
                CHECKOUT_MS
            } else {
                0
            };
        (1..=window).contains(&self.until.saturating_sub(time))
    }
}

fn name(plan: &native::Start) -> String {
    format!(
        "codex/{}/{}",
        crate::cli::launch_project(plan.destination(), None),
        plan.tag
    )
}

pub(super) fn valid(plan: &native::Start, token: Uuid) -> bool {
    protocol::label(&plan.folder, 1024)
        && Path::new(&plan.folder).is_absolute()
        && protocol::label(&plan.account, 128)
        && !plan.account.starts_with('-')
        && plan.account.trim() == plan.account
        && plan.tag == format!("service-{token}")
        && plan.worktree.as_ref().is_none_or(|tree| {
            tree.valid(&plan.folder, token)
                && protocol::label(&tree.folder, 1024)
                && protocol::label(&tree.common, 1024)
        })
        && session(&name(plan), token)
}

pub(super) fn session(name: &str, token: Uuid) -> bool {
    protocol::label(name, 256)
        && zerus_client_core::desktop::creation_launch::session_name(name)
        && name.starts_with("codex/")
        && name.ends_with(&format!("/service-{token}"))
        && !name.contains('\\')
        && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

pub(super) fn approve(
    store: &mut Store,
    s: &Entry,
    review: Review,
    lease: &Arc<InheritedLock>,
) -> Result<()> {
    check(store, s, &review)?;
    let proof = consent::Desktop::capture()?;
    crate::self_exec::ensure().map_err(|_| "consent")?;
    // Exec this very Linux image even during replacement of the installed path.
    admit(store, s, review, lease, Path::new("/proc/self/exe"), || {
        proof.current()
    })
}

fn check(store: &Store, s: &Entry, review: &Review) -> Result<()> {
    if s.admitted
        || s.fault
        || !s.enabled
        || !s.grants.start
        || !store.running(s)
        || s.observed != 1
        || review.start.is_none()
        || s.review()? != *review
    {
        return Err("review");
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn fixture(
    store: &mut Store,
    s: &Entry,
    review: Review,
    lease: &Arc<InheritedLock>,
    program: &Path,
) -> Result<()> {
    admit(store, s, review, lease, program, || Ok(()))
}

fn admit(
    store: &mut Store,
    s: &Entry,
    review: Review,
    lease: &Arc<InheritedLock>,
    program: &Path,
    consent: impl Fn() -> Result<()>,
) -> Result<()> {
    check(store, s, &review)?;
    let plan = review.start.ok_or("review")?;
    let token = review.token;
    let pin = plan.hold(&s.target, token).ok_or("target")?;
    let roots = match &plan.worktree {
        Some(tree) => {
            let roots = tree.pins().ok_or("target")?;
            if native::Start::prepare(&s.target, token, true).as_ref() != Some(&plan) {
                return Err("target");
            }
            Some(roots)
        }
        None => None,
    };
    let launch = Launch {
        id: Uuid::new_v4(),
        worktree: roots.as_ref().map(|_| Uuid::new_v4()),
        until: now()?.saturating_add(WINDOW_MS + if roots.is_some() { CHECKOUT_MS } else { 0 }),
    };
    let id = launch.id.to_string();
    address::unused(&id).map_err(|_| "stale")?;
    let args = [
        "codex".into(),
        plan.destination().into(),
        "--new".into(),
        "-n".into(),
        plan.tag.clone(),
        "--launch-id".into(),
        id.clone(),
        "-d".into(),
        "--account".into(),
        plan.account.clone(),
        "--bare".into(),
    ];
    let mut next = s.clone();
    next.admitted = true;
    next.launch = Some(launch);
    consent()?;
    if !store.running(s) || !pin.current() {
        return Err("stale");
    }
    // Reserve the entire reviewed proposal before the only spawn. The child
    // inherits the lease so loss of this parent cannot permit another writer.
    store.save(s, &mut next)?;
    // Checkout and launch share a durable admission. Losing this helper
    // never lets recovery enter either writer, even if a folder exists.
    let permitted = || {
        consent().is_ok()
            && store.running(&next)
            && pin.current()
            && roots
                .as_ref()
                .is_none_or(|p| p.iter().all(PathPin::current))
            && store.journal_state(&next) == Ok(Some(false))
            && address::unused(&id).is_ok()
    };
    let (directory, pins) = if let Some(tree) = &plan.worktree {
        let request = next
            .launch
            .as_ref()
            .and_then(|l| l.worktree)
            .ok_or("store")?;
        let step = std::cell::Cell::new(0);
        let before = |stage: WorktreeStep| {
            if step.get() != stage.ordinal()
                || !permitted()
                || plan.hold(&s.target, token).is_none()
            {
                return Err("Worktree review no longer current".to_string());
            }
            step.set(step.get() + 1);
            Ok(())
        };
        let control = WorktreeControl {
            before: &before,
            cancelled: &std::sync::atomic::AtomicBool::new(false),
            custody: lease,
        };
        let receipt =
            crate::state::create_worktree_owned(&tree.arguments(&plan.folder, request), &control);
        let verified = match receipt {
            Ok(value)
                if value["status"] == "created"
                    && step.get() == WorktreeStep::Own.ordinal() + 1
                    && permitted() =>
            {
                tree.checkout(&plan.folder, request, true)
            }
            Ok(value) if value["status"] == "failed" && value["effects_started"] == false => {
                return finish(store, &next, Outcome::Refused, false).map_err(|_| "unknown");
            }
            _ => None,
        };
        let Some(evidence) = verified else {
            return finish(store, &next, Outcome::Unknown, false).map_err(|_| "unknown");
        };
        (evidence.directory, evidence.pins)
    } else {
        (plan.directory, Vec::new())
    };
    let result = run_guarded(
        program,
        &args,
        lease,
        Instant::now() + Duration::from_secs(75),
        |command| {
            if !permitted() || !pins.iter().all(PathPin::current) {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            // The one-shot child runs the pinned image. Durable supervisor
            // and hook recipes need a stable executable path after exec.
            command.arg0(
                crate::platform::home_dir()
                    .ok_or(std::io::ErrorKind::PermissionDenied)?
                    .join(".local/bin/hgs"),
            );
            directory.guard_launch(command)?;
            plan.hold(&s.target, token)
                .ok_or_else(|| std::io::ErrorKind::PermissionDenied.into())
        },
    );
    if result == Ended::NotStarted {
        let outcome = if plan.worktree.is_some() {
            Outcome::Unknown
        } else {
            Outcome::Refused
        };
        return finish(store, &next, outcome, false).map_err(|_| "unknown");
    }
    // Exit status never proves creation. Only the background worker reads
    // the binding and delivers the guest receipt after custody has ended.
    Ok(())
}

pub(super) fn settle(store: &mut Store, s: &Entry, disable: bool) -> Result<()> {
    // Require a matching journal row. The send-only acceptance bit is never
    // proof that a session exists.
    if store.journal_state(s)? != Some(false) {
        return finish(store, s, Outcome::Unknown, disable);
    }
    let pending = s.pending.as_ref().ok_or("store")?;
    let launch = s.launch.as_ref().ok_or("store")?;
    let plan = pending.start.as_ref().ok_or("store")?;
    match plan.observed(launch.id, launch.worktree) {
        Some(Ok(actual)) if actual.name == name(plan) => {
            finish_with_session(store, s, Outcome::Accepted, disable, Some(actual))
        }
        None if !disable && launch.waiting(now()?) => Ok(()),
        _ => finish(store, s, Outcome::Unknown, disable),
    }
}
