//! Local profile choices and authorization. The adapter owns all public
//! content, assets, provider URLs and API calls.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Avatar {
    Original,
    Carapace,
    Watcher,
    #[default]
    Shadow,
    HoodArmor,
    Larva,
    Squint,
    Ambush,
    Crest,
    Sting,
    Mark,
    Chat,
    Pilot,
    Jade,
    Orbit,
    Frost,
    Chitin,
    Prism,
    Flame,
    Platinum,
    Fold,
    Buddy,
    Flight,
    Prompt,
    Swift,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Custom,
    Syncing,
    Synced,
    Incomplete,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) struct Profile {
    pub avatar: Avatar,
    pub status: Status,
}

// Only an incomplete marker is durable during setup. Neither an interrupted
// upload nor a user-customized profile is automatically overwritten on restart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    CheckMenu(usize),
    AppendMenu(usize),
    Inspect(usize),
    Apply(usize),
    Preserve,
    Synced,
}

#[derive(Clone)]
pub(super) struct Request {
    pub actor: i64,
    pub bot: Option<String>,
    pub date: i64,
    pub russian: bool,
    pub help: bool,
    pub unlinked: Option<Address>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Role {
    Visitor,
    Member,
    Manager,
    Owner,
}

impl<A: Adapter, H: Sessions> Worker<A, H> {
    pub(super) fn profile_view(&self) -> Option<Profile> {
        if self.profile_step.is_some() {
            Some(Profile {
                avatar: self.store.profile.map(|p| p.avatar).unwrap_or_default(),
                status: Status::Syncing,
            })
        } else {
            self.store.profile
        }
    }

    pub(super) fn begin_profile(&mut self, avatar: Avatar) -> Result<()> {
        self.activation.check()?;
        if self.store.account.is_none() || self.api.is_none() {
            return Err(LOCKED);
        }
        self.store.profile = Some(Profile {
            avatar,
            status: Status::Incomplete,
        });
        self.persist()?;
        self.profile_step = Some(Step::Apply(0));
        Ok(())
    }

    pub(super) fn advance_profile(&mut self) {
        let Some(step) = self.profile_step.take() else {
            return;
        };
        if self.activation.check().is_err() || self.store.account.is_none() || self.stopped {
            return;
        }
        let Some(api) = self.api.as_ref() else { return };
        let avatar = self.store.profile.map(|p| p.avatar).unwrap_or_default();
        let result = api.profile_step(step, avatar);
        if self.activation.check().is_err() {
            return;
        }
        let status = match result {
            Ok(Step::Apply(0)) if matches!(step, Step::Inspect(_)) => {
                let _ = self.begin_profile(avatar);
                return;
            }
            Ok(Step::Preserve) => Status::Custom,
            Ok(Step::Synced) => {
                self.store.progress_menu_checked = true;
                Status::Synced
            }
            // A menu-only upgrade never invalidates the avatar or profile.
            Err(_) if matches!(step, Step::CheckMenu(_) | Step::AppendMenu(_)) => return,
            Ok(next) => {
                self.profile_step = Some(next);
                return;
            }
            Err(_) => Status::Incomplete,
        };
        self.store.profile = Some(Profile { avatar, status });
        // Storage failure stops the worker just like any other failed save.
        let _ = self.persist();
    }

    pub(super) fn menu_role(&mut self, request: &Request, now: i64) -> Result<Option<Role>> {
        let Some(account) = &self.store.account else {
            return Ok(None);
        };
        if request
            .bot
            .as_ref()
            .is_some_and(|b| !account.bot.name.eq_ignore_ascii_case(b))
            || request.date.abs_diff(now) > 600
        {
            return Ok(None);
        }
        if let Some(chat) = request.unlinked {
            if account.owner.id != request.actor
                || !chat.private()
                || chat.group() != request.actor
                || self.store.links.iter().any(|l| l.chat.id == chat)
                || self.store.private_hint.is_some_and(|(address, at)| {
                    address == chat && at.elapsed() < Duration::from_secs(5)
                })
            {
                return Ok(None);
            }
            // One hint per burst, even when Telegram splits an album across polls.
            self.store.private_hint = Some((chat, Instant::now()));
        }
        if account.owner.id == request.actor {
            return Ok(Some(Role::Owner));
        }
        let mut role = Role::Visitor;
        for i in 0..self.store.links.len() {
            if self.store.links[i].paused
                || self.store.grant(i, request.actor).is_none()
                || !self.pin_access(i)?
            {
                continue;
            }
            match self.store.menu_grant(i, request.actor, request.date) {
                Some(true) => return Ok(Some(Role::Manager)),
                Some(false) => role = Role::Member,
                None => (),
            }
        }
        Ok(Some(role))
    }
}
