//! A checked, unused ownership journal for the initial Windows setup. This
//! read-only handle never grants ownership or authorizes a service start.
use super::*;
use sha2::{Digest, Sha256};

pub(in crate::desktop) struct InitialPassive {
    configuration: String,
    journal: String,
    database: crate::desktop::revoke::hold::Verification,
}

impl InitialPassive {
    pub(in crate::desktop) fn capture(location: &Location) -> Result<Self> {
        let (db, database) = registration_database(location)?;
        // row also rejects a retained revoke or handoff marker by reporting
        // Revoked. An unexplained receipt means this is not a fresh profile.
        let Row { status, origin } = row(&db, &location.configuration)?;
        ensure!(
            status.state == State::Passive
                && status.revision == 0
                && status.request_id.is_none()
                && status.owner_epoch.is_none()
                && origin.is_none()
                && !status.rearm_required
                && !db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM desktop_ownership_requests LIMIT 1)",
                    [],
                    |r| r.get::<_, bool>(0)
                )?
                && crate::desktop::store::operation_undrained(&db)? == 0,
            "Initial setup requires a drained passive service with no prior ownership."
        );
        Ok(Self {
            configuration: location.configuration.clone(),
            journal: status.journal.context("Missing ownership journal.")?,
            database,
        })
    }

    pub(in crate::desktop) fn check(&self, location: &Location) -> Result<()> {
        let current = Self::capture(location)?;
        let held = self.database.identity()?;
        ensure!(
            self.configuration == current.configuration
                && self.journal == current.journal
                && held.1 != 0
                && current.database.identity()? == held,
            "Initial passive service ownership changed."
        );
        Ok(())
    }

    pub(in crate::desktop) fn journal(&self) -> &str {
        &self.journal
    }

    pub(in crate::desktop) fn binding(&self, location: &Location) -> Result<String> {
        self.check(location)?;
        let bytes = serde_json::to_vec(&(
            "initial-passive-v1",
            self.database.identity()?,
            &self.configuration,
            &self.journal,
        ))?;
        Ok(hex::encode(Sha256::digest(bytes)))
    }
}
