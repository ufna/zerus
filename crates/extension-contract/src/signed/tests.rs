use crate::{
    valid_publisher_key, Catalog, Error, Preview, SignedCatalog, MAX_BYTES, MAX_CATALOG_BYTES,
};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};

const EXAMPLE: &str = include_str!("../../../../client/src/extensions/examples/activity.json");

fn signer() -> SigningKey {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).unwrap();
    SigningKey::from_bytes(&seed)
}

fn sample() -> Catalog {
    let package = |id| Preview::parse(&EXAMPLE.replace("studio.activity", id)).unwrap();
    Catalog::build(
        "orbit".into(),
        vec![package("orbit.activity")],
        vec![package("orbit.old")],
    )
    .unwrap()
}

fn signed() -> (String, SignedCatalog) {
    let key = signer();
    let public = hex::encode(key.verifying_key().to_bytes());
    let catalog = sample();
    let signature = hex::encode(key.sign(&catalog.signing_bytes().unwrap()).to_bytes());
    let sealed = SignedCatalog::seal(catalog, &public, &signature).unwrap();
    (public, sealed)
}

#[test]
fn canonical_bytes_are_domain_prefixed_and_verified_against_an_external_key() {
    let key = signer();
    let public = hex::encode(key.verifying_key().to_bytes());
    assert!(valid_publisher_key(&public));
    let catalog = sample();
    let raw = String::from_utf8(catalog.canonical_json().unwrap()).unwrap();
    let payload = format!("zerus-extension-catalog/v1\n{raw}");
    assert_eq!(catalog.signing_bytes().unwrap(), payload.as_bytes());
    let signature = hex::encode(key.sign(payload.as_bytes()).to_bytes());
    let sealed = SignedCatalog::seal(catalog, &public, &signature).unwrap();
    let envelope = format!(
        r#"{{"schema":1,"kind":"zerus-signed-catalog","catalog":{raw},"signature":"{signature}"}}"#
    );
    assert_eq!(sealed.canonical_json().unwrap(), envelope.as_bytes());
    let pretty = serde_json::to_string_pretty(&json!(sealed)).unwrap();
    let verified = SignedCatalog::parse(&pretty, &public).unwrap();
    assert_eq!(verified.canonical_json().unwrap(), envelope.as_bytes());
    assert_eq!(
        verified.into_catalog().canonical_json().unwrap(),
        raw.as_bytes()
    );
}

#[test]
fn wrong_keys_noncanonical_hex_and_unbound_signatures_are_refused() {
    let key = signer();
    let public = hex::encode(key.verifying_key().to_bytes());
    let catalog = sample();
    let bytes = catalog.signing_bytes().unwrap();
    let signature = hex::encode(key.sign(&bytes).to_bytes());
    let other = hex::encode(signer().verifying_key().to_bytes());
    assert!(valid_publisher_key(&other));
    assert_eq!(
        SignedCatalog::seal(catalog.clone(), &other, &signature).unwrap_err(),
        Error::Invalid
    );
    for bad in [
        "0".repeat(64),
        "f".repeat(64),
        "z".repeat(64),
        format!("A{}", &public[1..]),
        format!(" {public}"),
        public[2..].to_string(),
    ] {
        assert!(!valid_publisher_key(&bad));
        assert_eq!(
            SignedCatalog::seal(catalog.clone(), &bad, &signature).unwrap_err(),
            Error::Invalid
        );
    }
    let bare = catalog.canonical_json().unwrap();
    let mut with_newline = bytes;
    with_newline.push(b'\n');
    for bad in [
        hex::encode(key.sign(&bare).to_bytes()),
        hex::encode(key.sign(&with_newline).to_bytes()),
        format!("A{}", &signature[1..]),
        format!("{signature}\n"),
        signature[2..].to_string(),
        "0".repeat(128),
        "z".repeat(128),
    ] {
        assert_eq!(
            SignedCatalog::seal(catalog.clone(), &public, &bad).unwrap_err(),
            Error::Invalid
        );
    }
}

#[test]
fn valid_but_changed_listings_and_withdrawals_require_new_signatures() {
    let (public, sealed) = signed();
    for field in ["packages", "withdrawn"] {
        let mut changed = json!(sealed);
        changed["catalog"][field] = json!([]);
        Catalog::parse(&changed["catalog"].to_string()).unwrap();
        assert_eq!(
            SignedCatalog::parse(&changed.to_string(), &public).unwrap_err(),
            Error::Invalid
        );
    }
    let mut withdrawal_only = sealed.into_catalog();
    withdrawal_only.packages.clear();
    let key = signer();
    let public = hex::encode(key.verifying_key().to_bytes());
    let signature = hex::encode(
        key.sign(&withdrawal_only.signing_bytes().unwrap())
            .to_bytes(),
    );
    let signed = SignedCatalog::seal(withdrawal_only, &public, &signature).unwrap();
    SignedCatalog::parse(&json!(signed).to_string(), &public).unwrap();
}

#[test]
fn original_objects_and_exact_envelope_are_required_even_for_valid_signed_content() {
    let (public, sealed) = signed();
    let raw = String::from_utf8(sealed.canonical_json().unwrap()).unwrap();
    let invalid = |text: &str| {
        assert_eq!(
            SignedCatalog::parse(text, &public).unwrap_err(),
            Error::Invalid
        )
    };
    for text in [
        raw.replacen(r#""schema":"#, r#""\u0073chema":1,"schema":"#, 1),
        raw.replacen(r#""catalog":"#, r#""catalog":{},"catalog":"#, 1),
        raw.replacen(
            r#""signature":"#,
            r#""signature":"private","signature":"#,
            1,
        ),
        raw.replacen(r#""namespace":"#, r#""namespace":"orbit","namespace":"#, 1),
        raw.replacen(r#""manifest":"#, r#""manifest":{},"manifest":"#, 1),
        raw.replacen(r#""extensions":"#, r#""extensions":1,"extensions":"#, 1),
        raw.replace(r#""withdrawn":[{"#, r#""withdrawn":[{"\u0069d":"private","#),
        raw.clone() + "{}",
    ] {
        invalid(&text);
    }
    for key in ["key", "public_key", "publisher", "algorithm", "url"] {
        let mut extra = json!(sealed);
        extra[key] = json!(public);
        invalid(&extra.to_string());
    }
    let value = json!(sealed);
    invalid(
        &json!([
            1,
            "zerus-signed-catalog",
            value["catalog"],
            value["signature"]
        ])
        .to_string(),
    );
    for key in ["catalog", "signature", "kind"] {
        let mut absent = value.clone();
        absent[key] = Value::Null;
        invalid(&absent.to_string());
    }
    let mut changed = value;
    changed["schema"] = json!(2);
    assert_eq!(
        SignedCatalog::parse(&changed.to_string(), &public).unwrap_err(),
        Error::Incompatible
    );
}

#[test]
fn full_envelope_and_original_manifest_byte_limits_apply_before_normalization() {
    let (public, sealed) = signed();
    let raw = String::from_utf8(sealed.canonical_json().unwrap()).unwrap();
    let capped = format!("{raw}{}", " ".repeat(MAX_CATALOG_BYTES - raw.len()));
    SignedCatalog::parse(&capped, &public).unwrap();
    assert_eq!(
        SignedCatalog::parse(&(capped + " "), &public).unwrap_err(),
        Error::Limit
    );
    let padded = raw.replace(
        r#""manifest":{"#,
        &format!("\"manifest\":{{{}", " ".repeat(MAX_BYTES)),
    );
    assert!(padded.len() < MAX_CATALOG_BYTES);
    assert_eq!(
        SignedCatalog::parse(&padded, &public).unwrap_err(),
        Error::Limit
    );
}
