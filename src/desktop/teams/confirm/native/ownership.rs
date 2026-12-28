use super::*;
pub(super) use crate::state::live_checkout::Pin;
use std::path::Path;

impl Native<'_> {
    pub fn anchored(&self, b: &Binding) -> Result<bool> {
        let ledger = super::super::super::ledger::Ledger::open(&self.config.state)
            .map_err(|e| e.to_string())?;
        Ok(ledger
            .checkout(&b.team, &b.member, &b.launch)
            .map_err(|e| e.to_string())?
            .is_some_and(|proof| proof.matches(&b.folder, &b.common, &b.nonce)))
    }
    pub fn owned(&mut self, b: &Binding) -> Result<Ownership> {
        let prior_ok = self.anchored(b)? && self.pins.iter().all(Pin::current);
        let raw = crate::state::team_worktree_ownership(
            &self.config.state,
            Path::new(&b.common),
            Path::new(&b.folder),
        )
        .map_err(|_| "The maintained worktree ownership read is unavailable")?;
        let Some(raw) = raw else {
            return Ok(Ownership {
                folder: b.folder.clone(),
                common: b.common.clone(),
                nonce: String::new(),
                launch: b.launch.clone(),
                exists: Path::new(&b.folder).is_dir(),
                unchanged: false,
            });
        };
        if prior_ok && self.pins.is_empty() {
            self.pins = Pin::checkout(&self.config.state, &raw, None)?;
        }
        Ok(Ownership {
            folder: raw["path"].as_str().unwrap_or("").into(),
            common: raw["common_dir"].as_str().unwrap_or("").into(),
            nonce: raw["id"].as_str().unwrap_or("").into(),
            launch: b.launch.clone(),
            exists: Path::new(&b.folder).is_dir(),
            unchanged: prior_ok && self.pins.iter().all(Pin::current),
        })
    }
}
