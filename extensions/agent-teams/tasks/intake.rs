//! One native intake holds the physical project lock from the exact read
//! through settlement. The caller supplies binding policy, never a document
//! or a store to save. A read or a durable request ID grants no write.
use super::{assignments, native_team, Config, ProjectStore, TaskDoc};
use crate::{
    desktop::teams::person_actions::{IntakeBinding, IntakeReservation},
    teams::{
        store::storage,
        tasks::native::{restore, Previous},
    },
};
use std::time::Duration;
use zerus_team_plan::{problem::code, Problem};

type Result<T> = std::result::Result<T, Problem>;

pub(crate) fn available() -> Result<()> {
    assignments::available().map_err(|error| Problem::new(code::TEAMS_INACTIVE, error.to_string()))
}

fn projects(config: &Config, project: &str) -> Result<ProjectStore> {
    available()?;
    ProjectStore::open_within(
        &config.state.join("replica"),
        project,
        Duration::from_millis(300),
    )
    .map_err(storage)?
    .ok_or_else(|| {
        Problem::new(
            code::STORE_BUSY,
            "The task project is busy. Nothing was sent.",
        )
    })
}

fn load(project: &ProjectStore, id: &str) -> Result<TaskDoc> {
    assignments::load_complete(project, id)
        .map_err(storage)?
        .ok_or_else(|| Problem::new(code::STORE_BUSY, "The exact task could not be read."))
}

fn invalid() -> Problem {
    Problem::new(code::INVALID_STATE, "The task intake is no longer current.")
}

/// Only a locked read or a confirmed commit supplies receipt fields. The
/// in-memory document may already contain an uncommitted Team binding.
pub(crate) struct Persisted {
    pub(crate) title: String,
    pub(crate) revision: String,
}

impl Persisted {
    fn read(document: &TaskDoc) -> Self {
        Self {
            title: document.title(),
            revision: document.revision(),
        }
    }
}

pub(crate) struct Transaction {
    project: ProjectStore,
    id: String,
    document: Option<TaskDoc>,
    previous: Option<Previous>,
    persisted: Option<Persisted>,
    saved: bool,
}

impl Transaction {
    pub(crate) fn existing(config: &Config, project: &str, id: &str) -> Result<Self> {
        let project = projects(config, project)?;
        let document = load(&project, id)?;
        Ok(Self {
            project,
            id: id.into(),
            persisted: Some(Persisted::read(&document)),
            document: Some(document),
            previous: None,
            saved: false,
        })
    }

    pub(crate) fn vacant(config: &Config, project: &str, id: &str) -> Result<Self> {
        let project = projects(config, project)?;
        native_team::absent(&project, id)?;
        Ok(Self {
            project,
            id: id.into(),
            document: None,
            previous: None,
            persisted: None,
            saved: false,
        })
    }

    pub(crate) fn document(&self) -> Option<&TaskDoc> {
        self.document.as_ref()
    }

    pub(crate) fn persisted(&self) -> Option<&Persisted> {
        self.persisted.as_ref()
    }

    #[cfg(all(test, unix))]
    pub(crate) fn project(&self) -> &ProjectStore {
        &self.project
    }

    /// Binding an existing document is an in-memory operation, also used
    /// during review. A failed preparation cannot be saved.
    pub(crate) fn prepare_existing(&mut self, binding: IntakeBinding<'_>) -> Result<()> {
        if self.persisted.is_none() || self.previous.is_some() || self.saved {
            return Err(invalid());
        }
        let document = self.document.as_mut().ok_or_else(invalid)?;
        self.previous = Some(binding.prepare(self.project.project_id(), document)?);
        Ok(())
    }

    /// Even placement of a new task waits for the committed reservation.
    pub(crate) fn create(
        &mut self,
        reservation: &IntakeReservation<'_>,
        project_name: &str,
        title: &str,
        backlog: bool,
        now: i64,
        binding: IntakeBinding<'_>,
    ) -> Result<()> {
        if self.document.is_some() {
            return Err(invalid());
        }
        reservation.current(self.project.project_id(), &self.id)?;
        let mut document =
            native_team::new_document(&self.project, project_name, &self.id, title, backlog, now)?;
        self.previous = Some(binding.prepare(self.project.project_id(), &mut document)?);
        self.document = Some(document);
        Ok(())
    }

    pub(crate) fn commit_reserved(&mut self, reservation: IntakeReservation<'_>) -> Result<()> {
        if self.previous.is_none() || self.saved {
            return Err(invalid());
        }
        reservation.current(self.project.project_id(), &self.id)?;
        self.commit()?;
        self.saved = true;
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        let document = self.document.as_mut().ok_or_else(invalid)?;
        assignments::Meeting::new(&self.project, &self.id)
            .commit(document)
            .map_err(storage)?;
        self.persisted = Some(Persisted::read(document));
        Ok(())
    }

    /// After a known refusal, undo only the binding on the saved document.
    /// A newly created card remains. An unsaved draft must stay unsaved.
    pub(crate) fn compensate(&mut self, project: &str, id: &str, now: i64) -> Result<()> {
        if !self.saved {
            return Ok(());
        }
        let document = self.document.as_mut().ok_or_else(invalid)?;
        if project != self.project.project_id() || id != self.id || document.uuid() != self.id {
            return Err(invalid());
        }
        let Some(previous) = self.previous.take() else {
            return Ok(());
        };
        if restore(document, &previous, now)? {
            self.commit()?;
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
pub(crate) mod fixture {
    use super::*;

    pub(crate) fn projects(config: &Config, project: &str) -> Result<ProjectStore> {
        super::projects(config, project)
    }

    pub(crate) fn load(project: &ProjectStore, id: &str) -> Result<TaskDoc> {
        super::load(project, id)
    }
}
