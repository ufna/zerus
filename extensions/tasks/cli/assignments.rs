//! Optional trusted assignment policy for the replicated Tasks writer.
//! Resolve protection from each exact document, including admitted reloads.
//! An absent integration has no authority over a stored assignment.
use super::*;
use crate::caller::PersonRequest;

/// Intake must inspect all retained bytes before it changes a queue or
/// draws a confirmation. It may never adopt a readable prefix.
pub(crate) fn load_complete(
    store: &ProjectStore,
    uuid: &str,
) -> zerus_replica::Result<Option<TaskDoc>> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let Some(mut admission) = store.admit_until(deadline) else {
        return Ok(None);
    };
    let document = admission.load_complete(uuid)?;
    if document.uuid() != uuid || !document.belongs_to(store.project_id()) {
        return Err(zerus_replica::Error::new(
            "The task does not belong to this project.",
        ));
    }
    Ok(Some(document))
}

/// Keep the caller's existing project lock or admission. A second store
/// opened here would wait for the caller's own lock.
pub(crate) enum Writer<'a, 'b> {
    Projects(&'a ProjectStore),
    Admitted(&'a mut zerus_replica::Admitted<'b>),
}

impl<'a, 'b> From<&'a ProjectStore> for Writer<'a, 'b> {
    fn from(store: &'a ProjectStore) -> Self {
        Self::Projects(store)
    }
}

impl<'a, 'b> From<&'a mut zerus_replica::Admitted<'b>> for Writer<'a, 'b> {
    fn from(admitted: &'a mut zerus_replica::Admitted<'b>) -> Self {
        Self::Admitted(admitted)
    }
}

/// A trusted assignment transaction can only reload or commit the exact
/// task under the existing writer. The adapter holds its authorization
/// across commit, including a compensating save after a known refusal.
pub(crate) struct Meeting<'a, 'b> {
    writer: Writer<'a, 'b>,
    uuid: String,
}

impl<'a, 'b> Meeting<'a, 'b> {
    pub(crate) fn new(writer: impl Into<Writer<'a, 'b>>, uuid: &str) -> Self {
        Self {
            writer: writer.into(),
            uuid: uuid.to_owned(),
        }
    }

    fn project(&self) -> &str {
        match &self.writer {
            Writer::Projects(store) => store.project_id(),
            Writer::Admitted(admitted) => admitted.project_id(),
        }
    }

    pub(crate) fn load(&mut self) -> zerus_replica::Result<TaskDoc> {
        match &mut self.writer {
            Writer::Projects(store) => store.load(&self.uuid),
            Writer::Admitted(admitted) => admitted.load(&self.uuid),
        }
    }

    pub(crate) fn commit(&mut self, task: &mut TaskDoc) -> zerus_replica::Result<()> {
        available()?;
        if task.uuid() != self.uuid || !task.belongs_to(self.project()) {
            return Err(zerus_replica::Error::new(
                "The task or its project changed before the assignment write.",
            ));
        }
        match &mut self.writer {
            Writer::Projects(store) => store.save(task),
            Writer::Admitted(admitted) => admitted.save(task),
        }
    }
}

pub(super) fn available() -> zerus_replica::Result<()> {
    required()
        .map(|_| ())
        .map_err(|error| zerus_replica::Error::new(error.message))
}

/// A provider may need to hold its own writer until the task save settles.
/// Only dropping the lease is available to the task command.
pub(super) struct Lease {
    _held: Box<dyn std::any::Any>,
}

impl Lease {
    pub(super) fn hold<T: 'static>(held: T) -> Self {
        Self {
            _held: Box::new(held),
        }
    }
}

type Guard = fn(
    &Config,
    &Machines,
    &mut TaskDoc,
    &str,
    &[String],
    Meeting<'_, '_>,
    Option<&PersonRequest>,
) -> Result<Option<PersonRequest>>;
type Intake = fn(&Config, &Machines, &str, &str, &str, &[String]) -> Result<Value>;
type MarkedActor = fn(&Config, &Machines, &[String], bool, &TaskDoc) -> Result<Option<Actor>>;
type Destination = fn(&Config, &Machines, &str, &str, &[String]) -> Result<()>;

/// Statically linked only. This interface cannot be requested by guests.
pub(super) struct Policy {
    pub add: fn(&Config, &[String]) -> Result<Option<String>>,
    pub target: fn(&Config, &str, &[String]) -> Result<Option<String>>,
    pub destination: Destination,
    pub send: Intake,
    pub annotate: fn(Value) -> Value,
    pub actor: fn(&Config, &Machines, &[String], bool) -> Result<Actor>,
    pub actor_for_marked_task: MarkedActor,
    pub guard: Guard,
    pub clear: fn(&Config, &str, &mut TaskDoc, &Actor) -> Result<()>,
    pub abandon_admission: fn(&Config, &str, &TaskDoc) -> Result<Option<Lease>>,
    pub dispatch: fn(&Config, &[String]) -> Result<i32>,
}

fn required() -> Result<&'static Policy> {
    linked::policy().ok_or_else(|| {
        fail("team_policy_unavailable: This operation requires the Agent Teams integration.")
    })
}

fn marked(task: &TaskDoc) -> Result<Option<&'static Policy>> {
    if task.team_invalid()
        || task.team().map_err(fail)?.is_some()
        || task.team_review_link().map_err(fail)?.is_some()
    {
        Ok(Some(required()?))
    } else {
        Ok(None)
    }
}

fn routing(args: &[String]) -> bool {
    args.iter().any(|arg| {
        matches!(
            arg.as_str(),
            "--team" | "--pipeline" | "--role" | "--retain-review" | "--team-reviewer"
        )
    })
}

pub(super) fn add(config: &Config, args: &[String]) -> Result<Option<String>> {
    if !routing(args) {
        return Ok(None);
    }
    (required()?.add)(config, args)
}

pub(super) fn target(config: &Config, action: &str, args: &[String]) -> Result<Option<String>> {
    if action != "target"
        || !(routing(args)
            || (args.get(1).is_some_and(|s| s == "team")
                && args.get(2).is_some_and(|s| !s.starts_with("--"))))
    {
        return Ok(None);
    }
    (required()?.target)(config, action, args)
}

pub(super) fn actor(
    config: &Config,
    machines: &Machines,
    args: &[String],
    forwardable: bool,
    named: bool,
) -> Result<Actor> {
    if !named {
        return super::actor(&machines.here, args, forwardable);
    }
    (required()?.actor)(config, machines, args, forwardable)
}

pub(super) fn actor_for_marked_task(
    config: &Config,
    machines: &Machines,
    args: &[String],
    forwardable: bool,
    task: &TaskDoc,
) -> Result<Option<Actor>> {
    let Some(policy) = marked(task)? else {
        return Ok(None);
    };
    (policy.actor_for_marked_task)(config, machines, args, forwardable, task)
}

pub(super) fn guard<'a, 'b: 'a>(
    config: &Config,
    machines: &Machines,
    task: &mut TaskDoc,
    action: &str,
    args: &[String],
    writer: impl Into<Writer<'a, 'b>>,
    held: Option<&PersonRequest>,
) -> Result<Option<PersonRequest>> {
    let Some(policy) = marked(task)? else {
        return Ok(None);
    };
    let meeting = Meeting::new(writer, task.uuid());
    (policy.guard)(config, machines, task, action, args, meeting, held)
}

pub(super) fn clear(config: &Config, here: &str, task: &mut TaskDoc, actor: &Actor) -> Result<()> {
    if let Some(policy) = marked(task)? {
        (policy.clear)(config, here, task, actor)?;
    }
    Ok(())
}

pub(super) fn abandon_admission(
    config: &Config,
    here: &str,
    task: &TaskDoc,
) -> Result<Option<Lease>> {
    let Some(policy) = marked(task)? else {
        return Ok(None);
    };
    (policy.abandon_admission)(config, here, task)
}

pub(super) fn destination(
    config: &Config,
    machines: &Machines,
    project: &str,
    team: &str,
    args: &[String],
) -> Result<()> {
    (required()?.destination)(config, machines, project, team, args)
}

pub(super) fn send(
    config: &Config,
    machines: &Machines,
    project: &str,
    uuid: &str,
    team: &str,
    args: &[String],
) -> Result<Value> {
    (required()?.send)(config, machines, project, uuid, team, args)
}

pub(super) fn annotate(out: Value) -> Value {
    match linked::policy() {
        Some(policy) if out.get("team").is_some() => (policy.annotate)(out),
        _ => out,
    }
}

pub(super) fn dispatch(config: &Config, args: &[String]) -> Result<i32> {
    (required()?.dispatch)(config, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignment_commit_is_pinned_to_the_project_and_task_under_either_lock() {
        let home = tempfile::tempdir().unwrap();
        let first = ProjectStore::open(home.path(), "a").unwrap();
        let other = ProjectStore::open(home.path(), "b").unwrap();
        let create = || {
            first
                .new_task(
                    "First",
                    Stage::Todo,
                    Target::Any,
                    Actor::Person,
                    &Position::End,
                    "A",
                    1,
                )
                .unwrap()
        };
        let mut original = create();
        let mut second = create();
        let id = original.uuid().to_owned();
        let mut writer = Meeting::new(&first, &id);
        assert!(writer.commit(&mut second).is_err());
        assert!(Meeting::new(&other, &id).commit(&mut original).is_err());
        assert!(first.uuids().unwrap().is_empty());
        assert!(other.uuids().unwrap().is_empty());
        writer.commit(&mut original).unwrap();
        let before = original.revision();
        {
            let mut admitted = first
                .admit_until(std::time::Instant::now() + std::time::Duration::from_secs(2))
                .unwrap();
            let mut current = Meeting::new(&mut admitted, &id);
            assert!(current.commit(&mut second).is_err());
            assert_eq!(current.load().unwrap().revision(), before);
        }
        assert_eq!(first.uuids().unwrap().len(), 1);
    }
}
