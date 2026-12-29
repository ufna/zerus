//! A busy session is not necessarily working on a turn. Keep the exact
//! eligible turn in the host, including across busy-to-busy transitions.
use super::*;

fn fresh(s: &Entry, turn: &str) -> bool {
    native::valid_turn(turn)
        && s.spent_turn.as_ref().is_none_or(
            |spent| matches!((turn.parse::<f64>(), spent.parse::<f64>()), (Ok(t), Ok(p)) if t > p),
        )
}

pub(super) fn valid(s: &Entry) -> bool {
    let pending = s.pending.as_ref().and_then(|p| p.interrupt.as_deref());
    let last = s.last.as_ref().and_then(|r| r.interrupt.as_deref());
    if !s.grants.interrupt {
        return pending.is_none() && last.is_none() && s.turn.is_none() && s.spent_turn.is_none();
    }
    !s.following()
        && s.spent_turn.as_deref().is_none_or(native::valid_turn)
        && s.turn.as_deref().is_none_or(|turn| {
            s.observed == 2 && fresh(s, turn) && (s.pending.is_none() || pending.is_some())
        })
        && pending.is_none_or(|turn| s.turn.as_deref() == Some(turn))
        && last.is_none_or(|turn| {
            s.spent_turn.as_deref() == Some(turn) && !s.last.as_ref().is_some_and(|r| r.start)
        })
}

pub(super) fn sample(s: &Entry, status: u32) -> Option<String> {
    if !s.grants.interrupt
        || status != 2
        || s.last
            .as_ref()
            .is_some_and(|r| r.outcome == Outcome::Unknown)
    {
        return None;
    }
    native::interrupt_turn(&s.target).filter(|turn| fresh(s, turn))
}

fn check(store: &Store, s: &Entry, review: &Review) -> Result<()> {
    if !s.enabled
        || s.fault
        || s.admitted
        || !s.grants.interrupt
        || s.observed != 2
        || review.interrupt.is_none()
        || review.start.is_some()
        || s.turn != review.interrupt
        || !store.running(s)
        || s.review()? != *review
    {
        return Err("review");
    }
    Ok(())
}

pub(super) fn approve(store: &mut Store, s: &Entry, review: Review) -> Result<()> {
    check(store, s, &review)?;
    let proof = consent::Desktop::capture()?;
    admit(store, s, review, || proof.current())
}

pub(super) fn admit(
    store: &mut Store,
    s: &Entry,
    review: Review,
    confirm: impl Fn() -> Result<()>,
) -> Result<()> {
    check(store, s, &review)?;
    if native::interrupt_turn(&s.target) != review.interrupt {
        return Err("target");
    }
    // Let the supervisor reconcile the original receipt under the same
    // generation lease. It never has authority to submit another Escape.
    deliver(store, s, review, None, confirm, |_, _| Ok(()))
}
