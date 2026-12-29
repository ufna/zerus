//! A person adds a text snapshot to one pending send. The guest cannot
//! request a file, inspect it or obtain the resulting message.
use super::{check_send, consent, send_checked, settle, Entry, Outcome, Result, Review, Store};
use crate::extension_tools::delivery::hex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zerus_client_core::send::snapshot::Document;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Proof {
    pub(super) document: String,
    pub(super) delivery: String,
}

impl Entry {
    pub(super) fn snapshot(&self) -> Option<&Proof> {
        self.reply_binding.as_ref()?.snapshot.as_ref()
    }
}

pub(super) fn valid(entry: &Entry) -> bool {
    let last = entry
        .last
        .as_ref()
        .and_then(|r| r.snapshot_sha256.as_deref());
    if let Some(digest) = last {
        if !entry.grants.snapshot
            || !hex(digest, 64)
            || !entry.last.as_ref().is_some_and(|r| {
                r.outcome == Outcome::Accepted && !r.start && r.interrupt.is_none()
            })
        {
            return false;
        }
    }
    let proof = entry.snapshot();
    if let Some(proof) = proof {
        if !entry.grants.snapshot || !hex(&proof.document, 64) || !hex(&proof.delivery, 64) {
            return false;
        }
    }
    if entry.pending.is_some() {
        // The unconfirmed offer belongs to the guest. The selected bytes
        // are bound only at admission, never when the offer is created.
        proof.is_none() || entry.admitted
    } else {
        !entry.enabled || proof.map(|p| p.document.as_str()) == last
    }
}

pub(super) struct Prepared {
    proof: Proof,
    message: String,
}

impl Prepared {
    fn new(entry: &Entry, review: &Review, document: Document) -> Result<Self> {
        if !entry.grants.snapshot || !entry.grants.reply || !review.reply {
            return Err("document");
        }
        let message = document.message(&review.text).ok_or("document")?;
        Ok(Self {
            proof: Proof {
                document: document.sha256,
                delivery: format!("{:x}", Sha256::digest(&message)),
            },
            message,
        })
    }

    pub(super) fn bind(self, entry: &mut Entry) -> Result<String> {
        entry.reply_binding.as_mut().ok_or("review")?.snapshot = Some(self.proof);
        Ok(self.message)
    }
}

pub(super) fn approve(
    store: &mut Store,
    s: &Entry,
    review: Review,
    document: Document,
) -> Result<()> {
    check_send(store, s, &review)?;
    let prepared = Prepared::new(s, &review, document)?;
    let proof = consent::Desktop::capture()?;
    send_checked(store, s, review, Some(prepared), || proof.current(), settle)
}

#[cfg(test)]
pub(super) fn send_with_confirmation(
    store: &mut Store,
    s: &Entry,
    review: Review,
    document: Document,
    confirm: impl Fn() -> Result<()>,
    reconcile: impl FnOnce(&mut Store, &Entry) -> Result<()>,
) -> Result<()> {
    check_send(store, s, &review)?;
    let prepared = Prepared::new(s, &review, document)?;
    send_checked(store, s, review, Some(prepared), confirm, reconcile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension_tools::resident::{
        store, tests::recipients::proposed, Recipient, Request,
    };
    use serde_json::json;

    fn sample() -> Document {
        Document::new("one private line\r\nnext line".into()).unwrap()
    }

    #[test]
    fn text_requires_a_named_extra_grant_and_an_explicit_native_operation() {
        let mut s = proposed(Recipient::Primary);
        let review = s.review().unwrap();
        assert!(s.view(None).get("snapshot").is_none());
        assert_eq!(Prepared::new(&s, &review, sample()).err(), Some("document"));
        s.grants.snapshot = true;
        s.validate().unwrap();
        assert_eq!(s.view(None)["snapshot"], true);
        let mut document = sample();
        document.text.push('!');
        assert_eq!(Prepared::new(&s, &review, document).err(), Some("document"));
        let mut raw = json!({"op":"snapshot","pin":s.pin,"review":review,"document":sample()});
        assert!(serde_json::from_value::<Request>(raw.clone()).is_ok());
        raw["op"] = json!("approve");
        assert!(serde_json::from_value::<Request>(raw.clone()).is_err());
        raw["op"] = json!("snapshot");
        raw["document"]["path"] = json!("/example");
        assert!(serde_json::from_value::<Request>(raw.clone()).is_err());
        raw["document"] = json!([sample().text, sample().sha256]);
        assert!(serde_json::from_value::<Request>(raw).is_err());
        s.grants.secondary = None;
        s.grants.watch = None;
        assert!(s.grants.valid());
        s.grants.reply = false;
        assert!(!s.grants.valid());
    }

    #[test]
    fn snapshot_journal_binds_both_hashes_without_exposing_document_contents() {
        let mut s = proposed(Recipient::Secondary);
        s.grants.snapshot = true;
        let dir = tempfile::tempdir().unwrap();
        let path = store::path(dir.path());
        let review = s.review().unwrap();
        let token = review.token;
        Store::install(&path, &s, super::super::tests::BYTES).unwrap();
        let mut store = super::super::tests::open(&path);
        let mut admitted = s.clone();
        let message = Prepared::new(&s, &review, sample())
            .unwrap()
            .bind(&mut admitted)
            .unwrap();
        assert_eq!(admitted.validate(), Err("store"));
        admitted.admitted = true;
        store.save(&s, &mut admitted).unwrap();
        let proof = admitted.snapshot().unwrap();
        assert_eq!(proof.delivery, format!("{:x}", Sha256::digest(&message)));
        assert_eq!(proof.document, sample().sha256);
        assert!(!json!(admitted).to_string().contains("one private line"));
        assert!(!admitted.view(None).to_string().contains("one private line"));
        assert!(admitted.view(None).get("document").is_none());
        store.accept(&admitted).unwrap();
        assert_eq!(
            store.accepted_message(&admitted, token),
            Ok(review.text.clone())
        );
        for index in 0..3 {
            let mut changed = admitted.clone();
            let proof = &mut changed.reply_binding.as_mut().unwrap().snapshot;
            match index {
                0 => proof.as_mut().unwrap().document = "ab".repeat(32),
                1 => proof.as_mut().unwrap().delivery = "cd".repeat(32),
                _ => *proof = None,
            }
            assert_eq!(store.journal_state(&changed), Ok(None));
            assert_eq!(store.accepted_message(&changed, token), Err("reply"));
        }
        let mut changed = admitted.clone();
        changed.grants.snapshot = false;
        assert_eq!(changed.validate(), Err("store"));
        super::super::finish(&mut store, &admitted, Outcome::Accepted, true).unwrap();
        let receipt = store.list().unwrap().remove(0);
        assert_eq!(
            receipt.view(None)["last"]["snapshotSha256"],
            sample().sha256
        );
        let mut forged = receipt;
        forged.last.as_mut().unwrap().outcome = Outcome::Refused;
        assert_eq!(forged.validate(), Err("store"));
    }
}
