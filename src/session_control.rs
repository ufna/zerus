//! Static composition of the local session controllers. An optional controller
//! can veto use of an existing session. Keep its reservation through the owner
//! commit, never through an agent invocation.
use crate::state::provider_origin::Origin;
use std::path::Path;

pub(crate) struct Admission<'a> {
    state: &'a Path,
    #[cfg(feature = "bundled-workflows")]
    gate: crate::teams::store::session_control::Gate,
}

impl<'a> Admission<'a> {
    pub(crate) fn pinned(&self) -> bool {
        #[cfg(feature = "bundled-workflows")]
        {
            self.gate.pinned()
        }
        #[cfg(not(feature = "bundled-workflows"))]
        {
            false
        }
    }

    pub(crate) fn new(state: &'a Path) -> Self {
        Self {
            state,
            #[cfg(feature = "bundled-workflows")]
            gate: Default::default(),
        }
    }

    pub(crate) fn check(
        &mut self,
        origin: &Origin,
        project: &str,
        digest: &str,
    ) -> Result<(), &'static str> {
        #[cfg(feature = "bundled-workflows")]
        self.gate.check(self.state, origin, project, digest)?;
        #[cfg(not(feature = "bundled-workflows"))]
        {
            let _ = (origin, project, digest);
            // This qualification build has no controller for an existing
            // workflow store. It cannot safely assume its sessions are free.
            for file in ["teams-v1.sqlite3", "member-launch-v1.sqlite3"] {
                if !std::fs::symlink_metadata(self.state.join("teams").join(file))
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                {
                    return Err("occupied");
                }
            }
        }
        Ok(())
    }
}

#[cfg(feature = "bundled-workflows")]
pub(crate) enum Resource<'a> {
    Project(&'a str),
    Discard(&'a str),
    Launch(&'a str),
    Run(&'a str),
    Session(&'a str),
}

#[cfg(feature = "bundled-workflows")]
pub(crate) fn available(state: &Path, resource: Resource<'_>) -> bool {
    crate::extension_tools::released(state, resource).unwrap_or(false)
}
