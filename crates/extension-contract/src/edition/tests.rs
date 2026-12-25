use crate::{
    verify_catalog_target, verify_signed_catalog, Catalog, CatalogCheckpoint, CatalogEdition,
    Error, Preview, SignedCatalog, MAX_BYTES, MAX_CATALOG_BYTES, MAX_EDITION_SPAN,
    MAX_EDITION_TIME,
};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const EXAMPLE: &str = include_str!("../../../../client/src/extensions/examples/activity.json");

fn sample() -> Catalog {
    let active = Preview::parse(&EXAMPLE.replace("studio.activity", "orbit.events")).unwrap();
    let old = Preview::parse(&EXAMPLE.replace("studio.activity", "orbit.retired")).unwrap();
    Catalog::build("orbit".into(), vec![active], vec![old]).unwrap()
}

fn key() -> SigningKey {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).unwrap();
    SigningKey::from_bytes(&seed)
}

fn public(key: &SigningKey) -> String {
    hex::encode(key.verifying_key().to_bytes())
}

fn sign(key: &SigningKey, bytes: &[u8]) -> String {
    hex::encode(key.sign(bytes).to_bytes())
}

fn edition(next: Option<&SigningKey>) -> CatalogEdition {
    CatalogEdition {
        sequence: 7,
        issued_at: 100,
        expires_at: 200,
        next_key: next.map(public),
    }
}

fn envelope(current: &SigningKey, next: Option<&SigningKey>) -> String {
    let catalog = sample();
    let edition = edition(next);
    let payload = edition.signing_bytes(&catalog, &public(current)).unwrap();
    let bytes = edition
        .seal(
            &catalog,
            &public(current),
            &sign(current, &payload),
            next.map(|k| sign(k, &payload)).as_deref(),
        )
        .unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn v2_payload_is_exact_with_or_without_a_new_key() {
    let current = key();
    let new = key();
    let publisher = public(&current);
    let catalog = sample();
    let body = String::from_utf8(catalog.canonical_json().unwrap()).unwrap();
    for next in [None, Some(&new)] {
        let rotation = next
            .map(|k| format!(r#","nextKey":"{}""#, public(k)))
            .unwrap_or_default();
        let metadata = format!(r#""sequence":7,"issuedAt":100,"expiresAt":200{rotation}"#);
        let expected = format!("zerus-extension-catalog/v2\n{{\"publicKey\":\"{publisher}\",{metadata},\"catalog\":{body}}}");
        let expected_edition = edition(next);
        assert_eq!(
            serde_json::to_string(&expected_edition).unwrap(),
            format!("{{{metadata}}}")
        );
        assert_eq!(
            expected_edition
                .signing_bytes(&catalog, &publisher)
                .unwrap(),
            expected.as_bytes()
        );
        let encoded = envelope(&current, next);
        assert!(!encoded.contains("publicKey"));
        assert!(!encoded.ends_with('\n'));
        let parsed: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(parsed["signature"], sign(&current, expected.as_bytes()));
        if let Some(new) = next {
            assert_eq!(parsed["nextSignature"], sign(new, expected.as_bytes()));
        } else {
            assert!(parsed.get("nextSignature").is_none());
            assert!(parsed.get("nextKey").is_none());
        }
        let reordered = serde_json::to_string_pretty(&parsed).unwrap();
        let (verified, issued) = verify_signed_catalog(&reordered, &publisher).unwrap();
        assert_eq!(issued, Some(expected_edition));
        assert_eq!(verified.canonical_json().unwrap(), body.as_bytes());
        assert!(SignedCatalog::parse(&encoded, &publisher).is_err());
    }
}

#[test]
fn v1_remains_supported_without_edition_and_cannot_authorize_v2() {
    let current = key();
    let publisher = public(&current);
    let catalog = sample();
    let signature = sign(&current, &catalog.signing_bytes().unwrap());
    let sealed = SignedCatalog::seal(catalog.clone(), &publisher, &signature).unwrap();
    let (checked, issued) = verify_signed_catalog(&json!(sealed).to_string(), &publisher).unwrap();
    assert!(issued.is_none());
    assert_eq!(
        checked.canonical_json().unwrap(),
        catalog.canonical_json().unwrap()
    );
    assert_eq!(
        edition(None).seal(&catalog, &publisher, &signature, None),
        Err(Error::Invalid)
    );
    let mut extended = json!(sealed);
    extended["sequence"] = json!(7);
    assert!(verify_signed_catalog(&extended.to_string(), &publisher).is_err());
    extended["schema"] = json!(3);
    assert_eq!(
        verify_signed_catalog(&extended.to_string(), &publisher).unwrap_err(),
        Error::Incompatible
    );
}

#[test]
fn time_bounds_are_in_seconds_and_the_expiry_instant_is_excluded() {
    let current = key();
    let publisher = public(&current);
    let catalog = sample();
    let valid = CatalogEdition {
        sequence: u32::MAX,
        issued_at: MAX_EDITION_TIME - MAX_EDITION_SPAN,
        expires_at: MAX_EDITION_TIME,
        next_key: None,
    };
    assert_eq!(MAX_EDITION_SPAN, 2_592_000);
    assert_eq!(MAX_EDITION_TIME, 253_402_300_799);
    assert!(!valid.is_current(valid.issued_at - 1));
    assert!(valid.is_current(valid.issued_at));
    assert!(valid.is_current(valid.expires_at - 1));
    assert!(!valid.is_current(valid.expires_at));
    let bytes = valid.signing_bytes(&catalog, &publisher).unwrap();
    let sealed = valid
        .seal(&catalog, &publisher, &sign(&current, &bytes), None)
        .unwrap();
    let (_, parsed) =
        verify_signed_catalog(std::str::from_utf8(&sealed).unwrap(), &publisher).unwrap();
    assert_eq!(parsed, Some(valid));
    for (sequence, issued_at, expires_at) in [
        (0, 1, 2),
        (1, 0, 1),
        (1, 1, 1),
        (1, 2, 1),
        (1, u64::MAX, 1),
        (1, 1, MAX_EDITION_SPAN + 2),
        (1, MAX_EDITION_TIME, MAX_EDITION_TIME + 1),
    ] {
        let bad = CatalogEdition {
            sequence,
            issued_at,
            expires_at,
            next_key: None,
        };
        assert_eq!(bad.signing_bytes(&catalog, &publisher), Err(Error::Invalid));
    }
}

#[test]
fn both_distinct_keys_must_verify_the_same_edition_and_catalog() {
    let current = key();
    let next = key();
    let publisher = public(&current);
    let catalog = sample();
    let rotation = edition(Some(&next));
    let bytes = rotation.signing_bytes(&catalog, &publisher).unwrap();
    let signed = sign(&current, &bytes);
    let proof = sign(&next, &bytes);
    assert!(rotation.seal(&catalog, &publisher, &signed, None).is_err());
    assert!(rotation
        .seal(&catalog, &publisher, &signed, Some(&signed))
        .is_err());
    assert!(rotation
        .seal(&catalog, &publisher, &proof, Some(&proof))
        .is_err());
    assert!(edition(Some(&current))
        .signing_bytes(&catalog, &publisher)
        .is_err());
    let mut weak = rotation.clone();
    weak.next_key = Some("0".repeat(64));
    assert!(weak.signing_bytes(&catalog, &publisher).is_err());
    let raw = envelope(&current, Some(&next));
    assert!(verify_signed_catalog(&raw, &public(&next)).is_err());
    let original: Value = serde_json::from_str(&raw).unwrap();
    for (field, replacement) in [
        ("sequence", json!(8)),
        ("issuedAt", json!(99)),
        ("expiresAt", json!(201)),
        ("nextKey", json!(public(&key()))),
        ("nextKey", json!(publisher)),
        ("signature", json!(proof)),
        ("nextSignature", json!(signed)),
    ] {
        let mut changed = original.clone();
        changed[field] = replacement;
        assert!(
            verify_signed_catalog(&changed.to_string(), &publisher).is_err(),
            "{field}"
        );
    }
    let mut changed = original;
    changed["catalog"]["withdrawn"] = json!([]);
    Catalog::parse(&changed["catalog"].to_string()).unwrap();
    assert!(verify_signed_catalog(&changed.to_string(), &publisher).is_err());
}

#[test]
fn no_aliases_nulls_extras_positional_arrays_or_duplicate_keys() {
    let current = key();
    let publisher = public(&current);
    let raw = envelope(&current, None);
    let original: Value = serde_json::from_str(&raw).unwrap();
    let reject = |text: &str| {
        assert_eq!(
            verify_signed_catalog(text, &publisher).unwrap_err(),
            Error::Invalid
        )
    };
    for (field, value) in [
        ("nextKey", Value::Null),
        ("nextSignature", Value::Null),
        ("publicKey", json!(publisher)),
        ("public_key", json!(publisher)),
        ("issued_at", json!(100)),
        ("expires_at", json!(200)),
        ("nextKey", json!(public(&key()))),
        ("nextSignature", original["signature"].clone()),
        ("sequence", json!(4_294_967_296u64)),
        ("issuedAt", json!(100.0)),
        ("expiresAt", json!("200")),
        ("kind", json!("zerus-extension-catalog")),
    ] {
        let mut changed = original.clone();
        changed[field] = value;
        reject(&changed.to_string());
    }
    for text in [
        raw.replacen(r#""schema":"#, r#""\u0073chema":2,"schema":"#, 1),
        raw.replace(r#""sequence":"#, r#""sequence":7,"sequence":"#),
        raw.replace(r#""issuedAt":"#, r#""issued\u0041t":100,"issuedAt":"#),
        raw.replace(r#""catalog":"#, r#""catalog":{},"catalog":"#),
        raw.replace(r#""namespace":"#, r#""namespace":"orbit","namespace":"#),
        raw.replace(r#""extensions":"#, r#""extensions":1,"extensions":"#),
        raw.replace(r#""manifest":"#, r#""manifest":{},"manifest":"#),
        raw.clone() + "{}",
        json!([
            2,
            original["kind"],
            original["catalog"],
            7,
            100,
            200,
            original["signature"]
        ])
        .to_string(),
    ] {
        reject(&text);
    }
    let rotation = envelope(&current, Some(&key()));
    for field in ["nextKey", "nextSignature"] {
        let mut missing: Value = serde_json::from_str(&rotation).unwrap();
        missing.as_object_mut().unwrap().remove(field);
        reject(&missing.to_string());
    }
}

#[test]
fn bounds_use_the_original_bytes_before_canonicalization() {
    let current = key();
    let publisher = public(&current);
    let raw = envelope(&current, None);
    let capped = format!("{raw}{}", " ".repeat(MAX_CATALOG_BYTES - raw.len()));
    verify_signed_catalog(&capped, &publisher).unwrap();
    assert_eq!(
        verify_signed_catalog(&(capped + " "), &publisher).unwrap_err(),
        Error::Limit
    );
    let padded = raw.replace(
        r#""manifest":{"#,
        &format!("\"manifest\":{{{}", " ".repeat(MAX_BYTES)),
    );
    assert!(padded.len() < MAX_CATALOG_BYTES);
    assert_eq!(
        verify_signed_catalog(&padded, &publisher).unwrap_err(),
        Error::Limit
    );
}

#[test]
fn repository_target_requires_a_current_v2_for_the_exact_namespace_without_rotation() {
    let current = key();
    let publisher = public(&current);
    let catalog = sample();
    let signature = sign(&current, &catalog.signing_bytes().unwrap());
    let legacy = SignedCatalog::seal(catalog, &publisher, &signature).unwrap();
    let rotation = envelope(&current, Some(&key()));
    for manual in [json!(legacy).to_string(), rotation] {
        verify_signed_catalog(&manual, &publisher).unwrap();
        assert!(verify_catalog_target(&manual, "orbit", &publisher, 100, None).is_err());
    }

    let raw = envelope(&current, None);
    for namespace in ["", "nova", "Orbit", "orbit.events"] {
        assert!(verify_catalog_target(&raw, namespace, &publisher, 100, None).is_err());
    }
    let (checked, issued) = verify_catalog_target(&raw, "orbit", &publisher, 100, None).unwrap();
    assert_eq!(checked.namespace, "orbit");
    assert_eq!(issued, edition(None));
    for now in [99, 200] {
        assert!(verify_catalog_target(&raw, "orbit", &publisher, now, None).is_err());
    }
}

#[test]
fn repository_target_rechecks_signature_time_and_exact_bytes_on_equal_sequence() {
    let current = key();
    let publisher = public(&current);
    let raw = envelope(&current, None);
    let file = format!("{raw}\n");
    let checkpoint = CatalogCheckpoint {
        sequence: 7,
        sha256: Sha256::digest(file.as_bytes()).into(),
    };
    let check = |text: &str, publisher: &str, now| {
        verify_catalog_target(text, "orbit", publisher, now, Some(checkpoint))
    };
    check(&file, &publisher, 199).unwrap();
    // Both files decode to the same correctly signed edition.
    verify_signed_catalog(&raw, &publisher).unwrap();
    assert!(check(&raw, &publisher, 199).is_err());
    assert!(check(&file, &public(&key()), 199).is_err());
    assert!(check(&file, &publisher, 99).is_err());
    assert!(check(&file, &publisher, 200).is_err());

    let changed = CatalogEdition {
        expires_at: 201,
        ..edition(None)
    };
    let catalog = sample();
    let payload = changed.signing_bytes(&catalog, &publisher).unwrap();
    let bytes = changed
        .seal(&catalog, &publisher, &sign(&current, &payload), None)
        .unwrap();
    let replacement = std::str::from_utf8(&bytes).unwrap();
    verify_catalog_target(replacement, "orbit", &publisher, 199, None).unwrap();
    assert!(check(replacement, &publisher, 199).is_err());
}

#[test]
fn repository_target_can_advance_past_missed_editions_but_never_roll_back() {
    let current = key();
    let publisher = public(&current);
    let raw = envelope(&current, None);
    let check = |sequence| {
        let last = CatalogCheckpoint {
            sequence,
            sha256: [0; 32],
        };
        verify_catalog_target(&raw, "orbit", &publisher, 100, Some(last))
    };
    assert_eq!(check(1).unwrap().1.sequence, 7);
    assert_eq!(check(6).unwrap().1.sequence, 7);
    for sequence in [0, 7, 8, u32::MAX] {
        assert!(check(sequence).is_err());
    }
}
