//! Native launch evidence. No paths, account names or session handles cross
//! the guest boundary. Directory identity is part of the reviewed proposal.
use super::{status, storage, Target};
use crate::state::{
    launch_observation::{observe_local_launch, LaunchObservation},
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
}

impl Start {
    pub fn prepare(target: &Target, token: Uuid) -> Option<Self> {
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
        })
    }

    pub fn hold(&self, target: &Target, token: Uuid) -> Option<Pin> {
        let pin = Pin::open(Path::new(&self.folder), true).ok()?;
        (Self::prepare(target, token)?.eq(self) && pin.current()).then_some(pin)
    }

    /// Some(Ok) proves an attributable creation. Some(Err) is a conflict
    /// or an ended launch. A transient absence may still settle later.
    pub fn observed(&self, token: Uuid) -> Option<Result<String, ()>> {
        let id = token.to_string();
        let deadline = Instant::now() + Duration::from_millis(150);
        match observe_local_launch(&storage::root(), &id, deadline) {
            LaunchObservation::Record(row) => {
                if row.launch_id != id
                    || row.agent != "codex"
                    || row.account != self.account
                    || row.cwd != self.folder
                    || DirectoryId::capture(Path::new(&self.folder)).ok().flatten()
                        != Some(self.directory)
                {
                    return Some(Err(()));
                }
                for field in [row.session_id, row.run_id] {
                    if !Uuid::parse_str(&field).is_ok_and(|v| !v.is_nil() && v.to_string() == field)
                    {
                        return None;
                    }
                }
                Some(Ok(row.name))
            }
            LaunchObservation::Ended { .. } | LaunchObservation::Mismatch { .. } => Some(Err(())),
            LaunchObservation::Absent { .. } | LaunchObservation::Unavailable => None,
        }
    }
}
