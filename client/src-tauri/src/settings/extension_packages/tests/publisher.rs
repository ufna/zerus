use super::*;
use ed25519_dalek::{Signer, SigningKey};
use std::fmt::Write as _;
use zerus_extension_contract::SignedCatalog;
use zerus_extension_repository::Error as RepositoryError;

const PACKAGE: &str = "orbit.fleet-review";

fn hex(bytes: &[u8]) -> String {
    let mut result = String::new();
    for byte in bytes {
        write!(result, "{byte:02x}").unwrap();
    }
    result
}

pub(super) fn proof_for(catalog: Catalog, seed: u8) -> Value {
    // Deterministic fixtures confined to the unit test executable.
    let key = SigningKey::from_bytes(&[seed; 32]);
    let public = hex(key.verifying_key().as_bytes());
    let signature = hex(&key.sign(&catalog.signing_bytes().unwrap()).to_bytes());
    let signed = SignedCatalog::seal(catalog, &public, &signature).unwrap();
    let text = String::from_utf8(signed.canonical_json().unwrap()).unwrap();
    json!({"publicKey":public, "text":text})
}

fn signed(text: &str, revision: u64, current: Option<&str>, seed: u8) -> Value {
    let mut req = package(text, revision, current);
    let entry = Preview::parse(text).unwrap();
    let catalog = Catalog::build("orbit".into(), vec![entry], vec![]).unwrap();
    req["proof"] = proof_for(catalog, seed);
    req
}

fn action(verb: &str, revision: u64, current: &str) -> Value {
    json!({"action":verb,"id":PACKAGE,"revision":revision,"current":current})
}

#[test]
fn repository_confirmation_requires_a_fresh_review_but_file_import_stays_offline() {
    let mut request = signed(&EXAMPLE.replace(ID, PACKAGE), 0, None, 1);
    let file: Change = serde_json::from_value(request.clone()).unwrap();
    assert!(file
        .recheck_repository(|_, _| panic!("unexpected fetch"))
        .unwrap()
        .is_none());

    let source = "ac".repeat(32);
    for marker in [
        json!({"repository": true}),
        json!({"repository": true, "repositorySource": source}),
        json!({"repository": true, "repositorySource": "bad", "repositorySaved": false}),
        json!({"repositorySource": source, "repositorySaved": true}),
    ] {
        let mut invalid = request.clone();
        invalid["proof"]
            .as_object_mut()
            .unwrap()
            .extend(marker.as_object().unwrap().clone());
        let change: Change = serde_json::from_value(invalid).unwrap();
        assert!(matches!(
            change.recheck_repository(|_, _| panic!("malformed proof fetched")),
            Err(Error::Repository)
        ));
    }

    request["proof"]["repository"] = json!(true);
    request["proof"]["repositorySource"] = json!(source);
    request["proof"]["repositorySaved"] = json!(false);
    let change: Change = serde_json::from_value(request).unwrap();
    assert!(change.verified_publisher().unwrap().is_some());
    for failure in [
        RepositoryError::Unavailable,
        RepositoryError::Delegation,
        RepositoryError::Busy,
        RepositoryError::Changed,
    ] {
        assert!(matches!(
            change.recheck_repository(|actual, saved| {
                assert_eq!(actual, source);
                assert!(!saved);
                Err(failure)
            }),
            Err(Error::Repository)
        ));
    }
}

#[test]
fn pin_survives_reopen_update_and_rollback_until_explicit_removal() {
    let _slot = CATALOG_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let text = EXAMPLE.replace(ID, PACKAGE);
    let next = text.replace("0.1.0", "0.2.0");
    let first = signed(&text, 0, None, 1);
    let digest = first["digest"].as_str().unwrap().to_string();
    let key = first["proof"]["publicKey"].clone();
    let preview = tauri::async_runtime::block_on(extension_signed_catalog_preview(
        first["proof"]["text"].as_str().unwrap().into(),
        key.as_str().unwrap().into(),
    ))
    .unwrap();
    assert_eq!(preview.catalog.packages[0].digest, digest);
    assert!(json!(preview).get("edition").is_none());
    assert_eq!(store.read().unwrap().revision, 0);
    let initial = change(&store, first).unwrap();
    assert_eq!(initial["packages"][0]["publisherKey"], key);
    assert_eq!(initial["packages"][0]["enabled"], false);
    let stored = fs::read_to_string(temp.path().join("extension-packages-v1.json")).unwrap();
    assert!(!stored.contains("signature") && !stored.contains("catalog"));
    let store = Packages::new(temp.path(), false);
    let enabled = change(&store, action("enable", 1, &digest)).unwrap();
    assert_eq!(
        change(&store, package(&next, 2, Some(&digest))),
        Err(Error::Publisher)
    );
    assert_eq!(
        change(&store, signed(&next, 2, Some(&digest), 2)),
        Err(Error::Publisher)
    );
    assert_eq!(json!(store.read().unwrap()), enabled);
    let update = signed(&next, 2, Some(&digest), 1);
    let updated = change(&store, update.clone()).unwrap();
    assert_eq!(change(&store, update), Err(Error::Stale));
    assert_eq!(updated["packages"][0]["enabled"], false);
    assert_eq!(updated["packages"][0]["publisherKey"], key);
    let current = updated["packages"][0]["digest"].as_str().unwrap();
    let rolled = change(&store, action("rollback", 3, current)).unwrap();
    assert_eq!(rolled["packages"], initial["packages"]);
    assert_eq!(
        change(&store, package(&next, 4, Some(&digest))),
        Err(Error::Publisher)
    );
    change(&store, action("remove", 4, &digest)).unwrap();
    let local = change(&store, package(&text, 5, None)).unwrap();
    assert!(local["packages"][0].get("publisherKey").is_none());
    assert_eq!(
        change(&store, signed(&next, 6, Some(&digest), 1)),
        Err(Error::Publisher)
    );
    change(&store, package(&next, 6, Some(&digest))).unwrap();
}

#[test]
fn proof_must_cover_the_exact_offer_and_cannot_authorize_another_action() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let text = EXAMPLE.replace(ID, PACKAGE);
    let entry = Preview::parse(&text).unwrap();
    let first = signed(&text, 0, None, 1);
    let mut wrong = first.clone();
    wrong["proof"]["publicKey"] = signed(&text, 0, None, 2)["proof"]["publicKey"].clone();
    assert_eq!(change(&store, wrong), Err(Error::Publisher));
    let mut tampered = first.clone();
    tampered["proof"]["text"] = json!(first["proof"]["text"]
        .as_str()
        .unwrap()
        .replace("0.1.0", "0.1.1"));
    assert_eq!(change(&store, tampered), Err(Error::Publisher));
    for input in [
        text.replace("0.1.0", "0.2.0"),
        text.replace(PACKAGE, "orbit.other"),
    ] {
        let mut req = package(&input, 0, None);
        req["proof"] = first["proof"].clone();
        assert_eq!(change(&store, req), Err(Error::Publisher));
    }
    let mut withdrawn = first.clone();
    withdrawn["proof"] = proof_for(
        Catalog::build("orbit".into(), vec![], vec![entry.clone()]).unwrap(),
        1,
    );
    assert_eq!(change(&store, withdrawn), Err(Error::Publisher));
    let mut excess = first.clone();
    excess["proof"]["text"] = json!(" ".repeat(MAX_CATALOG_BYTES + 1));
    assert_eq!(change(&store, excess), Err(Error::Limit));
    assert_eq!(store.read().unwrap().revision, 0);
    change(&store, first.clone()).unwrap();
    let mut control = action("enable", 1, &entry.digest);
    control["proof"] = first["proof"].clone();
    assert_eq!(change(&store, control), Err(Error::Publisher));
    let mut disk = store.read().unwrap();
    disk.packages[0].publisher_key = Some("invalid".into());
    fs::write(
        temp.path().join("extension-packages-v1.json"),
        disk.encode().unwrap(),
    )
    .unwrap();
    assert_eq!(store.read().unwrap_err(), Error::Storage);
}

#[test]
fn unsigned_kit_cannot_silently_discard_the_pin() {
    let _slot = CATALOG_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let text = EXAMPLE.replace(ID, PACKAGE);
    let entry = Preview::parse(&text).unwrap();
    let request = signed(&text, 0, None, 1);
    change(&store, request).unwrap();
    let mut profile: Value = serde_json::from_str(include_str!(
        "../../../../../src/extensions/examples/profiles/studio.json"
    ))
    .unwrap();
    profile["packages"] = json!([{
        "id":PACKAGE, "version":"0.1.0", "digest":entry.digest,
        "permissions":sample()["permissions"]
    }]);
    let path = temp.path().join("settings.json");
    let values = json!({
        "client/extensionProfilesWithPackages": json!({"schema":2,"profiles":[profile]}).to_string()
    });
    fs::write(&path, json!({"version":1,"values":values}).to_string()).unwrap();
    let settings = zerus_client_core::settings::Settings::open(path, None);
    assert_eq!(
        store.kit_for_export(&settings, &profile.to_string(), 1),
        Err(Error::Publisher)
    );
}

fn edition_request(
    text: &str,
    revision: u64,
    current: Option<&str>,
    signers: (u8, Option<u8>),
    sequence: u32,
    issued_at: u64,
) -> Value {
    let signer = SigningKey::from_bytes(&[signers.0; 32]);
    let successor = signers.1.map(|seed| SigningKey::from_bytes(&[seed; 32]));
    let public = hex(signer.verifying_key().as_bytes());
    let edition = CatalogEdition {
        sequence,
        issued_at,
        expires_at: issued_at + 3600,
        next_key: successor
            .as_ref()
            .map(|k| hex(k.verifying_key().as_bytes())),
    };
    let entry = Preview::parse(text).unwrap();
    let catalog = Catalog::build("orbit".into(), vec![entry], vec![]).unwrap();
    let bytes = edition.signing_bytes(&catalog, &public).unwrap();
    let sign = |key: &SigningKey| hex(&key.sign(&bytes).to_bytes());
    let envelope = edition
        .seal(
            &catalog,
            &public,
            &sign(&signer),
            successor.as_ref().map(sign).as_deref(),
        )
        .unwrap();
    let mut request = package(text, revision, current);
    request["proof"] = json!({"publicKey":public, "text": String::from_utf8(envelope).unwrap()});
    if let Some(key) = edition.next_key {
        request["acceptNextKey"] = json!(key);
    }
    request
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn editions_require_a_current_window_on_preview_and_at_commit() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let text = EXAMPLE.replace(ID, PACKAGE);
    let start = now() - 10;
    for issued in [start - 7200, start + 3600] {
        let request = edition_request(&text, 0, None, (1, None), 8, issued);
        let proof = &request["proof"];
        assert_eq!(
            verify_catalog(
                proof["text"].as_str().unwrap(),
                proof["publicKey"].as_str().unwrap()
            )
            .unwrap_err(),
            Error::Expired
        );
        assert_eq!(change(&store, request), Err(Error::Expired));
    }
    let req = edition_request(&text, 0, None, (1, None), 8, start);
    let proof = &req["proof"];
    let shown = json!(verify_catalog(
        proof["text"].as_str().unwrap(),
        proof["publicKey"].as_str().unwrap()
    )
    .unwrap());
    assert_eq!(
        shown["edition"],
        json!({"sequence":8,"issuedAt":start,"expiresAt":start+3600})
    );
    // Model expiry while waiting for the writer without sleeping.
    let pending: Change = serde_json::from_value(req.clone()).unwrap();
    let mut checked = pending.verified_publisher().unwrap().unwrap();
    checked.edition.as_mut().unwrap().expires_at = start + 1;
    let mut disk = store.read().unwrap();
    assert_eq!(disk.apply(pending, Some(checked)), Err(Error::Expired));
    assert_eq!(disk.revision, 0);
    assert!(disk.packages.is_empty());
    let installed = change(&store, req).unwrap();
    assert_eq!(installed["packages"][0]["publisherSequence"], 8);
    let current = installed["packages"][0]["digest"].as_str();
    let next = text.replace("0.1.0", "0.2.0");
    for sequence in [7, 8] {
        assert_eq!(
            change(
                &store,
                edition_request(&next, 1, current, (1, None), sequence, start)
            ),
            Err(Error::Sequence)
        );
    }
    assert_eq!(
        change(&store, signed(&next, 1, current, 1)),
        Err(Error::Sequence)
    );
    assert_eq!(json!(store.read().unwrap()), installed);
    let fresh = change(
        &store,
        edition_request(&next, 1, current, (1, None), 9, start),
    )
    .unwrap();
    assert_eq!(fresh["packages"][0]["publisherSequence"], 9);
    // A publisher may sign a later catalog containing an older package.
    let pinned = fresh["packages"][0]["digest"].as_str();
    assert_eq!(
        change(
            &store,
            edition_request(&text, 2, pinned, (1, None), 10, start)
        ),
        Err(Error::Version)
    );
    assert_eq!(json!(store.read().unwrap()), fresh);
}

#[test]
fn reviewed_handover_advances_legacy_pin_and_rollback_cannot_restore_old_authority() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let text = EXAMPLE.replace(ID, PACKAGE);
    let next = text.replace("0.1.0", "0.2.0");
    let start = now() - 10;
    let offer = |version: &str, rev, current, keys, seq| {
        edition_request(version, rev, current, keys, seq, start)
    };
    assert_eq!(
        change(&store, offer(&text, 0, None, (1, Some(2)), 1)),
        Err(Error::Publisher)
    );
    let initial = change(&store, signed(&text, 0, None, 1)).unwrap();
    let current = initial["packages"][0]["digest"].as_str();
    let handover = offer(&next, 1, current, (1, Some(2)), 41);
    let new_key = handover["acceptNextKey"].clone();
    for wrong in [Value::Null, initial["packages"][0]["publisherKey"].clone()] {
        let mut req = handover.clone();
        req["acceptNextKey"] = wrong;
        assert_eq!(change(&store, req), Err(Error::Publisher));
    }
    let mut invalid = offer(&next, 1, current, (1, None), 41);
    invalid["acceptNextKey"] = new_key.clone();
    assert_eq!(change(&store, invalid), Err(Error::Publisher));
    assert_eq!(
        change(&store, offer(&next, 1, current, (3, Some(2)), 41)),
        Err(Error::Publisher)
    );
    assert_eq!(
        change(&store, offer(&text, 1, current, (1, Some(2)), 41)),
        Err(Error::Version)
    );
    assert_eq!(json!(store.read().unwrap()), initial);
    let result = change(&store, handover).unwrap();
    let installed = &result["packages"][0];
    assert_eq!(installed["publisherKey"], new_key);
    assert_eq!(installed["publisherSequence"], 41);
    assert_eq!(installed["enabled"], false);
    let store = Packages::new(temp.path(), false);
    let restored = change(
        &store,
        action("rollback", 2, installed["digest"].as_str().unwrap()),
    )
    .unwrap();
    assert_eq!(restored["packages"][0]["publisherKey"], new_key);
    assert_eq!(restored["packages"][0]["publisherSequence"], 41);
    assert_eq!(
        restored["packages"][0]["digest"],
        initial["packages"][0]["digest"]
    );
    assert_eq!(
        change(&store, offer(&next, 3, current, (1, None), 42)),
        Err(Error::Publisher)
    );
    assert_eq!(
        change(&store, offer(&next, 3, current, (2, None), 41)),
        Err(Error::Sequence)
    );
    assert_eq!(json!(store.read().unwrap()), restored);
    change(&store, offer(&next, 3, current, (2, None), 42)).unwrap();
    let mut disk = store.read().unwrap();
    let file = temp.path().join("extension-packages-v1.json");
    disk.packages[0].publisher_sequence = Some(0);
    fs::write(&file, disk.encode().unwrap()).unwrap();
    assert_eq!(store.read().unwrap_err(), Error::Storage);
    disk.packages[0].publisher_sequence = Some(42);
    disk.packages[0].publisher_key = None;
    fs::write(file, disk.encode().unwrap()).unwrap();
    assert_eq!(store.read().unwrap_err(), Error::Storage);
}
