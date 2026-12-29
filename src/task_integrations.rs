//! Static composition of the bundled task writer and trusted assignment
//! adapter. These modules share the writer's private scope. No CLI option,
//! preference or environment variable selects a policy.
use super::*;

#[path = "../extensions/agent-teams/tasks/delivery/mod.rs"]
mod team_deliver;
#[path = "../extensions/agent-teams/tasks/policy/mod.rs"]
mod teams;
#[cfg(all(test, unix))]
pub(crate) use team_deliver::fixture_delivery;
#[cfg(all(test, unix))]
pub(crate) use team_deliver::planned::write as create_planned_task_for_test;
#[cfg(test)]
#[allow(unused_imports)] // The Teams actor's isolated CLI fixture supplies native input.
pub(crate) use team_deliver::FIXTURE_NATIVE_INPUT;
#[cfg(all(test, unix))]
pub(crate) use team_deliver::{blocked_handout, waiting_handout, Blocked, RealHandout};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use team_deliver::{PROJECT_LIMIT, TERMINAL_WAITING};

#[path = "../extensions/agent-teams/tasks/intake.rs"]
pub(crate) mod intake;
#[path = "../extensions/agent-teams/tasks/native.rs"]
pub(crate) mod native_team;

// The Teams actor's measurement of a removed reviewer's stage (zerus-63rru.77).
#[cfg(all(test, unix))]
pub(crate) use team_deliver::{
    fence_delivery_cycle, removed_stage_cancel, with_legacy_cancel, RealCancel,
};

pub(super) fn policy() -> Option<&'static assignments::Policy> {
    #[cfg(all(test, unix))]
    if OMIT.with(std::cell::Cell::get) {
        return None;
    }
    Some(&teams::POLICY)
}

#[cfg(all(test, unix))]
thread_local! {
    static OMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(all(test, unix))]
pub(crate) fn without_assignment_policy<T>(exercise: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            OMIT.set(self.0);
        }
    }
    let _reset = Reset(OMIT.replace(true));
    exercise()
}
