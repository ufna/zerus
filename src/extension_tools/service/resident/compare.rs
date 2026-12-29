//! A guest can require a byte comparison for one reply value of a send.
//! Neither that value's meaning nor the decision after a change belongs here.
use super::{consent, invoke, Entry, Event, Outcome, Result, Store};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zerus_client_core::send::snapshot::MAX_BYTES;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Disposition {
    Waiting,
    Held,
    Skipped,
    Matched,
    Changed,
}

use Disposition::*;

fn disposition(s: &Entry) -> Option<Disposition> {
    s.last.as_ref()?.comparison
}

pub(super) fn unresolved(s: &Entry) -> bool {
    matches!(disposition(s), Some(Waiting | Held))
}

pub(super) fn released(s: &Entry) -> bool {
    matches!(disposition(s), None | Some(Skipped | Matched))
}

pub(super) fn valid(s: &Entry) -> bool {
    if let Some(p) = &s.pending {
        if unresolved(s)
            || (p.compare.is_some()
                && (!s.grants.compare
                    || p.start.is_some()
                    || p.interrupt.is_some()
                    || (s.admitted && s.snapshot().is_none())))
        {
            return false;
        }
    }
    let Some(last) = &s.last else { return true };
    let Some(code) = last.compare else {
        return last.comparison.is_none();
    };
    s.grants.compare
        && last.outcome == Outcome::Accepted
        && last.snapshot_sha256.is_some()
        && match (last.comparison, &s.response) {
            (Some(Waiting), None) => true,
            (Some(Held | Matched | Changed), Some(response)) => response.code == code,
            (Some(Skipped), Some(response)) => response.code != code,
            _ => false,
        }
}

// Record the authenticated reply even if the guest cannot receive it yet.
pub(super) fn hold(next: &mut Entry, code: std::num::NonZeroU16) -> Result<bool> {
    let last = next.last.as_mut().ok_or("reply")?;
    let Some(expected) = last.compare else {
        return Ok(false);
    };
    if last.comparison != Some(Waiting) {
        return Err("reply");
    }
    let held = code == expected;
    last.comparison = Some(if held { Held } else { Skipped });
    Ok(held)
}

pub(super) fn submit(store: &mut Store, s: &Entry, token: Uuid, sample: &[u8]) -> Result<()> {
    let proof = consent::Desktop::capture()?;
    confirmed(store, s, token, sample, || proof.current())
}

fn check(s: &Entry, token: Uuid, sample: &[u8]) -> Result<Disposition> {
    if !s.enabled
        || s.fault
        || !s.grants.compare
        || s.pending.is_some()
        || disposition(s) != Some(Held)
        || s.last.as_ref().is_none_or(|last| last.token != token)
        || sample.len() > MAX_BYTES + 1
    {
        return Err("review");
    }
    // A one-byte overflow proves inequality even for a sparse, multi-GB
    // file. Never hash a truncated prefix as though it were a full file.
    let original = &s.snapshot().ok_or("review")?.document;
    Ok(
        if sample.len() <= MAX_BYTES && format!("{:x}", Sha256::digest(sample)) == *original {
            Matched
        } else {
            Changed
        },
    )
}

// Caller holds the installation lease. A comparison can only consume a
// previously authenticated reply. It cannot deliver or propose a message.
pub(super) fn confirmed(
    store: &mut Store,
    s: &Entry,
    token: Uuid,
    sample: &[u8],
    confirm: impl Fn() -> Result<()>,
) -> Result<()> {
    let result = check(s, token, sample)?;
    let epoch = store.active().ok_or("paused")?;
    let current = |store: &Store| {
        confirm()?;
        if store.active().as_ref() != Some(&epoch) || !s.current_launch() {
            return Err("stale");
        }
        Ok(())
    };
    store.accepted_message(s, token)?;
    current(store)?;
    let event = if result == Matched {
        Event::Reply(s.response.as_ref().ok_or("reply")?.code)
    } else {
        Event::Changed
    };
    let mut next = s.clone();
    next.last.as_mut().ok_or("review")?.comparison = Some(result);
    invoke(store, s, &mut next, event, false)?;
    next.epoch.clear();
    current(store)?;
    store.save_reply(s, &mut next, token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension_tools::resident::{
        reply::Response,
        store,
        tests::{open, recipients::proposed, BYTES},
        Grants, Receipt, Recipient, Request, Review,
    };
    use serde_json::{json, Value};
    use std::num::NonZeroU16;

    const CODE: NonZeroU16 = NonZeroU16::MAX;
    const SENT: &[u8] = b"Total 60\r\n";

    fn proposed_check() -> Entry {
        let mut s = proposed(Recipient::Secondary);
        s.grants.snapshot = true;
        s.grants.compare = true;
        s.pending.as_mut().unwrap().compare = Some(CODE);
        s
    }

    fn accepted(root: &std::path::Path) -> Entry {
        let s = proposed_check();
        Store::install(root, &s, BYTES).unwrap();
        let mut store = open(root);
        let token = s.review().unwrap().token;
        let mut admitted = s.clone();
        admitted.admitted = true;
        assert_eq!(admitted.validate(), Err("store"));
        let digest = format!("{:x}", Sha256::digest(SENT));
        admitted.reply_binding.as_mut().unwrap().snapshot =
            Some(crate::extension_tools::resident::snapshot::Proof {
                document: digest.clone(),
                delivery: "ef".repeat(32),
            });
        store.save(&s, &mut admitted).unwrap();
        store.accept(&admitted).unwrap();
        let mut settled = admitted.clone();
        settled.admitted = false;
        settled.pending = None;
        settled.last = Some(Receipt {
            token,
            outcome: Outcome::Accepted,
            recipient: s.slot(),
            snapshot_sha256: Some(digest),
            compare: Some(CODE),
            comparison: Some(Waiting),
            start: false,
            session: None,
            worktree: None,
            interrupt: None,
        });
        store.save(&admitted, &mut settled).unwrap();
        settled
    }

    fn reply_to(s: &Entry, code: NonZeroU16) -> Entry {
        let mut next = s.clone();
        let token = s.last.as_ref().unwrap().token;
        assert_eq!(hold(&mut next, code), Ok(code == CODE));
        next.response = Some(Response { token, code });
        next
    }

    #[test]
    fn only_a_named_grant_and_an_explicit_code_change_the_wire_contract() {
        let s = proposed_check();
        let mut no_grant = s.clone();
        no_grant.grants.compare = false;
        assert_eq!(no_grant.validate(), Err("store"));
        let mut raw = json!(s.grants);
        raw["session.send.text.review/1"] = json!(false);
        assert!(!serde_json::from_value::<Grants>(raw).unwrap().valid());
        let ordinary = proposed(Recipient::Secondary);
        for value in [
            json!(ordinary.grants),
            json!(ordinary.review().unwrap()),
            ordinary.view(None),
        ] {
            assert!(!value.to_string().contains("compare"));
        }
        let mut review = json!(s.review().unwrap());
        for v in [
            Value::Null,
            json!(0),
            json!(65536),
            json!(-1),
            json!(true),
            json!("1"),
        ] {
            review["compare"] = v;
            assert!(serde_json::from_value::<Review>(review.clone()).is_err());
        }
        let mut forged =
            json!({"op":"compare","pin":s.pin,"token":s.pending.unwrap().token,"sample":[1,2]});
        assert!(serde_json::from_value::<Request>(forged.clone()).is_ok());
        forged["matched"] = json!(true);
        assert!(serde_json::from_value::<Request>(forged).is_err());
    }

    #[test]
    fn held_value_is_private_and_bound_to_the_exact_accepted_review() {
        let dir = tempfile::tempdir().unwrap();
        let root = store::path(dir.path());
        let s = accepted(&root);
        let token = s.last.as_ref().unwrap().token;
        let mut store = open(&root);
        let mut downgrade = s.clone();
        downgrade.last.as_mut().unwrap().compare = None;
        downgrade.last.as_mut().unwrap().comparison = None;
        assert_eq!(store.accepted_message(&downgrade, token), Err("reply"));
        let mut held = reply_to(&s, CODE);
        assert!(unresolved(&s) && unresolved(&held));
        store.save_reply(&s, &mut held, token).unwrap();
        drop(store);
        let mut store = open(&root);
        let reloaded = store.get(&held.pin).unwrap();
        let view = reloaded.view(None);
        assert_eq!(view["last"]["comparison"], "held");
        assert!(view.get("replyCode").is_none());
        assert_eq!(check(&reloaded, token, SENT), Ok(Matched));
        for other in [
            &b"Total 60\n"[..],
            b"Total 61\r\n",
            b"",
            &[0xff],
            &[0; MAX_BYTES + 1],
        ] {
            assert_eq!(check(&reloaded, token, other), Ok(Changed));
        }
        assert_eq!(check(&reloaded, token, &[0; MAX_BYTES + 2]), Err("review"));
        assert_eq!(check(&reloaded, Uuid::new_v4(), SENT), Err("review"));
        let mut next = reloaded.clone();
        next.last.as_mut().unwrap().comparison = Some(Changed);
        store.save_reply(&held, &mut next, token).unwrap();
        assert_eq!(check(&next, token, SENT), Err("review"));
        assert!(next.view(None).get("replyCode").is_none());
        assert_eq!(store.save_reply(&held, &mut next, token), Err("stale"));
        let mut replaced = reloaded.clone();
        replaced.response.as_mut().unwrap().code = NonZeroU16::MIN;
        assert_eq!(replaced.validate(), Err("store"));
        let mut replaced = reloaded;
        replaced.pending = proposed_check().pending;
        assert_eq!(replaced.validate(), Err("store"));
    }

    #[test]
    fn both_commits_recheck_the_journal_and_roll_back_together_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = store::path(dir.path());
        let s = accepted(&root);
        let mut store = open(&root);
        let token = s.last.as_ref().unwrap().token;
        let db = rusqlite::Connection::open(root.join("services.sqlite3")).unwrap();
        let mut current = s;
        for step in [Held, Matched] {
            let mut next = if step == Held {
                reply_to(&current, CODE)
            } else {
                let mut next = current.clone();
                next.last.as_mut().unwrap().comparison = Some(Matched);
                next
            };
            store.accepted_message(&current, token).unwrap();
            db.execute("UPDATE journal SET accepted=0", []).unwrap();
            assert_eq!(store.save_reply(&current, &mut next, token), Err("reply"));
            db.execute("UPDATE journal SET accepted=1", []).unwrap();
            db.execute_batch(
                "CREATE TRIGGER stop_write BEFORE UPDATE ON services
                BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
            )
            .unwrap();
            assert!(store.save_reply(&current, &mut next, token).is_err());
            db.execute_batch("DROP TRIGGER stop_write").unwrap();
            assert!(open(&root).get(&current.pin).is_ok());
            store.save_reply(&current, &mut next, token).unwrap();
            current = next;
        }
        assert_eq!(disposition(&current), Some(Matched));
    }

    #[test]
    fn verification_accepts_only_receipt_selectors_and_never_takes_a_folder_or_code() {
        let valid = json!({"op":"verify-match","generation":Uuid::new_v4(),
            "token":Uuid::new_v4(),"sha256":"e1".repeat(32)});
        assert!(serde_json::from_value::<Request>(valid.clone()).is_ok());
        for field in [
            "folder",
            "replyCode",
            "verified",
            "target",
            "text",
            "document",
            "matched",
        ] {
            let mut value = valid.clone();
            value[field] = json!(1);
            assert!(serde_json::from_value::<Request>(value).is_err());
        }
        for field in ["generation", "token", "sha256"] {
            let mut value = valid.clone();
            value.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<Request>(value).is_err());
        }
    }

    #[test]
    fn copy_link_and_revocation_are_serialized_even_when_revoke_skips_the_lease() {
        let dir = tempfile::tempdir().unwrap();
        let root = store::path(dir.path());
        let s = accepted(&root);
        let token = s.last.as_ref().unwrap().token;
        let mut store = open(&root);
        let mut held = reply_to(&s, CODE);
        store.save_reply(&s, &mut held, token).unwrap();
        let mut matched = held.clone();
        matched.last.as_mut().unwrap().comparison = Some(Matched);
        store.save_reply(&held, &mut matched, token).unwrap();
        let prompt = store.matched_message(&matched, token).unwrap();
        let mut other = open(&root);
        let revoke = || Request::Revoke {
            pin: matched.pin.clone(),
        };
        let _lease = store.lease(&matched).unwrap();
        store.recheck_match(&matched, token, &prompt).unwrap();
        assert_eq!(
            store.recheck_match(&matched, token, "other"),
            Err("receipt")
        );
        let db = rusqlite::Connection::open(root.join("services.sqlite3")).unwrap();
        for (tamper, restore) in [
            (
                "UPDATE compared_replies SET code=1",
                "UPDATE compared_replies SET code=65535",
            ),
            (
                "UPDATE journal SET accepted=0",
                "UPDATE journal SET accepted=1",
            ),
        ] {
            db.execute(tamper, []).unwrap();
            assert_eq!(
                store.recheck_match(&matched, token, &prompt),
                Err("receipt")
            );
            assert_eq!(
                store.publish_copy(&matched, token, &prompt, || panic!("invalid proof")),
                Err("receipt")
            );
            db.execute(restore, []).unwrap();
        }
        store
            .publish_copy(&matched, token, &prompt, || {
                assert_eq!(super::super::update(&mut other, revoke()), Err("busy"));
                Ok(())
            })
            .unwrap();
        super::super::update(&mut other, revoke()).unwrap();
        assert_eq!(store.recheck_match(&matched, token, &prompt), Err("stale"));
        assert_eq!(
            store.publish_copy(&matched, token, &prompt, || panic!("revoked")),
            Err("stale")
        );
    }

    #[test]
    fn other_codes_skip_comparison_and_matching_releases_the_original_value_once() {
        for code in [CODE, NonZeroU16::MIN] {
            let dir = tempfile::tempdir().unwrap();
            let root = store::path(dir.path());
            let s = accepted(&root);
            let mut store = open(&root);
            let token = s.last.as_ref().unwrap().token;
            let mut next = reply_to(&s, code);
            store.save_reply(&s, &mut next, token).unwrap();
            if code == CODE {
                let mut matched = next.clone();
                matched.last.as_mut().unwrap().comparison = Some(Matched);
                store.save_reply(&next, &mut matched, token).unwrap();
                next = matched;
            } else {
                assert_eq!(disposition(&next), Some(Skipped));
            }
            assert_eq!(next.view(None)["replyCode"], code.get());
            assert!(!unresolved(&next));
            assert_eq!(check(&next, token, SENT), Err("review"));
        }
    }
}
