use super::*;
use ed25519_dalek::{Signer, SigningKey};
use std::fmt::Write as _;

const PACKAGE: &str = "orbit.fleet-review";

fn hex(bytes: &[u8]) -> String {
    let mut result = String::new();
    for byte in bytes {
        write!(result, "{byte:02x}").unwrap();
    }
    result
}

fn proof_for(catalog: Catalog, seed: u8) -> Value {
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
    assert_eq!(preview.packages[0].digest, digest);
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
