//! Native launch evidence. No paths, account names or session handles cross
//! the guest boundary. Directory identity is part of the reviewed proposal.
use super::{status, storage, worktree::Worktree, Target};
use crate::state::{
    launch_observation::{observe_initial_launch, observe_local_launch, LaunchObservation},
    live_checkout::{DirectoryId, Pin},
};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Start {
    pub folder: String,
    pub account: String,
    pub tag: String,
    pub directory: DirectoryId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<Worktree>,
}

impl Start {
    pub fn prepare(target: &Target, token: Uuid, separate: bool) -> Option<Self> {
        let mut plan = Self::source(target, token)?;
        if separate {
            plan.worktree = Some(Worktree::prepare(&plan.folder, token)?);
        }
        Some(plan)
    }

    pub fn destination(&self) -> &str {
        self.worktree
            .as_ref()
            .map_or(&self.folder, |tree| &tree.folder)
    }

    fn source(target: &Target, token: Uuid) -> Option<Self> {
        let record = target.binding()?;
        if record["agent"] != "codex" || status(&record) != Some(1) {
            return None;
        }
        let folder = record["cwd"].as_str()?;
        let path = Path::new(folder);
        if !path.is_absolute() || path.canonicalize().ok()?.to_str()? != folder {
            return None;
        }
        if record.get("model_server").is_some()
            || !record
                .get("agent_home")
                .is_some_and(|v| v.is_null() || v.is_string())
        {
            return None;
        }
        let account = crate::state::usage::token_usage_profile(&record)?;
        let config = crate::config::Config::load().ok()?;
        let (home, _) = crate::accounts::launch_home(&config, account, "codex").ok()?;
        if home != crate::state::recorded_agent_home(&record) {
            return None;
        }
        // A path can be reused while the original agent still holds a
        // directory that has been moved out of the way.
        let directory = DirectoryId::capture(path).ok()??;
        let pid = super::live(&record)?;
        let cwd = std::fs::metadata(format!("/proc/{pid}/cwd")).ok()?;
        if (cwd.dev(), cwd.ino()) != (directory.device, directory.inode)
            || super::live(&record)? != pid
        {
            return None;
        }
        Some(Self {
            folder: folder.into(),
            account: account.into(),
            tag: format!("service-{token}"),
            directory,
            worktree: None,
        })
    }

    pub fn hold(&self, target: &Target, token: Uuid) -> Option<Pin> {
        let pin = Pin::open(Path::new(&self.folder), true).ok()?;
        let source = Self::source(target, token)?;
        (source.directory == self.directory
            && source.folder == self.folder
            && source.account == self.account
            && source.tag == self.tag
            && pin.current())
        .then_some(pin)
    }

    /// Some(Ok) proves an attributable creation. Some(Err) is a conflict
    /// or an ended launch. A transient absence may still settle later.
    pub fn observed(&self, launch: Uuid, request: Option<Uuid>) -> Option<Result<Target, ()>> {
        self.read(launch, request, false)
    }

    /// The original session launch can be accepted before provider startup.
    /// Following its conversation additionally requires the allocated run
    /// and established live native metadata for this exact conversation.
    pub fn original(&self, launch: Uuid, request: Option<Uuid>) -> Option<Result<Target, ()>> {
        let target = match self.read(launch, request, true)? {
            Ok(t) => t,
            Err(()) => return Some(Err(())),
        };
        if !target.conversation_id.is_empty() {
            let record = target.binding()?;
            if !super::input::native_readiness::established(&record)
                || super::live(&record).is_none()
            {
                return None;
            }
        }
        Some(Ok(target))
    }

    fn read(
        &self,
        launch: Uuid,
        request: Option<Uuid>,
        initial: bool,
    ) -> Option<Result<Target, ()>> {
        let id = launch.to_string();
        let deadline = Instant::now() + Duration::from_millis(150);
        let observe = if initial {
            observe_initial_launch
        } else {
            observe_local_launch
        };
        match observe(&storage::root(), &id, deadline) {
            LaunchObservation::Record(row) => {
                if row.launch_id != id
                    || row.agent != "codex"
                    || row.account != self.account
                    || row.cwd != self.destination()
                {
                    return Some(Err(()));
                }
                for field in [row.session_id.as_str(), row.run_id.as_str()] {
                    if !Uuid::parse_str(field).is_ok_and(|v| !v.is_nil() && v.to_string() == field)
                    {
                        return None;
                    }
                }
                let target = Target {
                    name: row.name,
                    session_id: row.session_id,
                    run_id: row.run_id,
                    conversation_id: row.conversation_id,
                };
                match (&self.worktree, request) {
                    (Some(tree), Some(request)) => {
                        let Some(checkout) = tree.checkout(&self.folder, request, false) else {
                            return Some(Err(()));
                        };
                        // During startup the first conversation is not always
                        // published yet. Never bind a later conversation to
                        // a different checkout with the same path.
                        if !target.conversation_id.is_empty()
                            && target.binding()?["worktree_owner"] != checkout.owner
                        {
                            return Some(Err(()));
                        }
                    }
                    (None, None)
                        if DirectoryId::capture(Path::new(&self.folder)).ok().flatten()
                            == Some(self.directory) => {}
                    _ => return Some(Err(())),
                }
                Some(Ok(target))
            }
            LaunchObservation::Ended { .. } | LaunchObservation::Mismatch { .. } => Some(Err(())),
            LaunchObservation::Absent { .. } if initial => Some(Err(())),
            LaunchObservation::Absent { .. } | LaunchObservation::Unavailable => None,
        }
    }
}
