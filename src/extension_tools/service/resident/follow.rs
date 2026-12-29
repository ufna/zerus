//! One-way handover to the observed launch's exact first run. The module
//! cannot name a target, authorize the switch or carry an effect grant across.
use super::*;

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Review {
    id: String,
    sha256: String,
    pub target: Target,
    pub token: Uuid,
    created: Target,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "lowercase")]
pub(super) enum Link {
    Candidate(Box<Candidate>),
    Active { source: Target, launch: Uuid },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Candidate {
    review: super::Review,
    launch: start::Launch,
    created: Target,
    ready: bool,
}

fn distinct(source: &Target, child: &Target) -> bool {
    source.name != child.name
        && source.session_id != child.session_id
        && source.run_id != child.run_id
        && source.conversation_id != child.conversation_id
}

pub(super) fn candidate(s: &Entry, created: &Target) -> Result<Option<Link>> {
    // At a startup prompt the original creation is already attributable but
    // the provider may not yet have established a conversation.
    if !distinct(&s.target, created)
        || !uuid(&created.session_id)
        || !uuid(&created.run_id)
        || !(created.conversation_id.is_empty() || uuid(&created.conversation_id))
    {
        return Ok(None);
    }
    Ok(Some(Link::Candidate(Box::new(Candidate {
        review: s.review()?,
        launch: s.launch.clone().ok_or("store")?,
        created: created.clone(),
        ready: false,
    }))))
}

impl Link {
    pub fn valid(&self, s: &Entry) -> bool {
        let Some(last) = &s.last else { return false };
        if !last.start || last.outcome != Outcome::Accepted || s.pending.is_some() {
            return false;
        }
        match self {
            Self::Active { source, launch } => {
                !launch.is_nil()
                    && *launch != last.token
                    && valid_target(source)
                    && distinct(source, &s.target)
                    && last.session.as_ref() == Some(&s.target.name)
                    && !s.grants.start
                    && !s.grants.review
                    && !s.grants.follow
                    && !s.grants.worktree
            }
            Self::Candidate(c) => {
                let r = &c.review;
                s.grants.follow
                    && s.grants.start
                    && c.launch.valid(last.token, s.grants.worktree)
                    && r.id == s.id
                    && r.sha256 == s.sha256
                    && r.target == s.target
                    && r.token == last.token
                    && valid_message(&r.text)
                    && r.start.as_ref().is_some_and(|p| {
                        start::valid(p, r.token)
                            && p.worktree.is_some() == s.grants.worktree
                            && start::Placement::from_plan(p) == last.worktree
                    })
                    && last.session.as_ref() == Some(&c.created.name)
                    && distinct(&s.target, &c.created)
                    && uuid(&c.created.session_id)
                    && uuid(&c.created.run_id)
                    && ((!c.ready && c.created.conversation_id.is_empty())
                        || uuid(&c.created.conversation_id))
            }
        }
    }

    pub fn view(&self) -> Value {
        match self {
            Self::Active { .. } => json!({"state":"active"}),
            Self::Candidate(c) if !c.ready => {
                json!({"state":"waiting"})
            }
            Self::Candidate(c) => json!({"state":"ready","target":c.created}),
        }
    }
}

impl Candidate {
    fn reserved(&self, store: &Store, pin: &Pin) -> Result<bool> {
        let bytes = serde_json::to_vec(&(&self.review, &self.launch)).map_err(|_| "store")?;
        Ok(store.reservation(pin, &self.review, bytes)? == Some(false))
    }

    fn observed(&self) -> Option<std::result::Result<Target, ()>> {
        let target = match self
            .review
            .start
            .as_ref()?
            .original(self.launch.id, self.launch.worktree)?
        {
            Ok(t) => t,
            Err(()) => return Some(Err(())),
        };
        // One missing conversation may bind once. A restart, rename, or
        // replacement at the same name is never a candidate.
        if self.created.name != target.name
            || self.created.session_id != target.session_id
            || self.created.run_id != target.run_id
            || !distinct(&self.review.target, &target)
            || (!self.created.conversation_id.is_empty() && self.created != target)
        {
            return Some(Err(()));
        }
        if target.conversation_id.is_empty() {
            return None;
        }
        Some(valid_target(&target).then_some(target).ok_or(()))
    }

    fn matches(&self, r: &Review) -> bool {
        self.ready
            && r.id == self.review.id
            && r.sha256 == self.review.sha256
            && r.token == self.review.token
            && r.target == self.review.target
            && r.created == self.created
            && valid_target(&r.created)
    }
}

/// Only check an already pinned run on supervisor replacement or review.
/// While waiting, never extend the original launch window on restart.
pub(super) fn refresh(store: &Store, s: &mut Entry, restart: bool) -> Result<bool> {
    let Some(Link::Candidate(c)) = &mut s.follow else {
        return Ok(false);
    };
    if c.ready && !restart {
        return Ok(false);
    }
    if (c.ready || c.launch.waiting(now()?)) && c.reserved(store, &s.pin)? {
        match c.observed() {
            None => return Ok(false),
            Some(Ok(target)) => {
                c.created = target;
                c.ready = true;
                return Ok(true);
            }
            Some(Err(())) => {}
        }
    }
    s.follow = None;
    Ok(true)
}

fn check<'a>(store: &Store, s: &'a Entry, review: &Review) -> Result<&'a Candidate> {
    let Some(Link::Candidate(c)) = &s.follow else {
        return Err("review");
    };
    if !s.enabled
        || s.fault
        || s.admitted
        || s.observed == 0
        || !store.running(s)
        || !c.matches(review)
    {
        return Err("review");
    }
    Ok(c)
}

pub(super) fn approve(store: &mut Store, s: &Entry, review: Review) -> Result<()> {
    check(store, s, &review)?;
    let proof = consent::Desktop::capture()?;
    transfer(store, s, review, || proof.current())
}

#[cfg(test)]
pub(super) fn fixture(store: &mut Store, s: &Entry, review: Review) -> Result<()> {
    transfer(store, s, review, || Ok(()))
}

fn transfer(
    store: &mut Store,
    s: &Entry,
    review: Review,
    confirm: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let c = check(store, s, &review)?;
    let original = c.observed();
    if !c.reserved(store, &s.pin)? || original == Some(Err(())) {
        // A confirmed conflict is terminal for this proposal. Removing it
        // does not change observation of the original source.
        let mut next = s.clone();
        next.follow = None;
        confirm()?;
        store.save(s, &mut next)?;
        return Err("stale");
    }
    if original != Some(Ok(review.created.clone())) {
        return Err("target");
    }

    // One compare-and-set binds the new target, drops every effect grant
    // and removes the old view. Never expose a previous action in the new tab.
    let mut next = s.clone();
    next.follow = Some(Link::Active {
        source: s.target.clone(),
        launch: c.launch.id,
    });
    next.target = review.created;
    next.grants = Grants {
        observe: true,
        review: false,
        start: false,
        follow: false,
        worktree: false,
    };
    next.output.clear_views(&s.id);
    next.due = None;
    next.epoch.clear();
    next.observed = 0;
    confirm()?;
    if !store.running(s) {
        return Err("stale");
    }
    store.save(s, &mut next)
}
