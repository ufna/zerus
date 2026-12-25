use crate::{
    Catalog, Error, Preview, MAX_BYTES, MAX_CATALOG_BYTES, MAX_CATALOG_PACKAGES, MAX_WITHDRAWALS,
};
use serde_json::{json, Value};

const EXAMPLE: &str =
    include_str!("../../../../client/src/extensions/examples/activity-groups.json");

fn package(id: &str, version: &str) -> Preview {
    let text = EXAMPLE
        .replace("studio.groups", id)
        .replace("0.1.0", version);
    Preview::parse(&text).unwrap()
}

fn sample() -> Catalog {
    Catalog::build(
        "orbit".into(),
        vec![package("orbit.tools.groups", "1.0.0")],
        vec![package("orbit.retired", "0.2.0")],
    )
    .unwrap()
}

fn text(catalog: &Catalog) -> String {
    String::from_utf8(catalog.canonical_json().unwrap()).unwrap()
}

fn reject(value: &Value, error: Error) {
    assert_eq!(Catalog::parse(&value.to_string()).unwrap_err(), error);
}

#[test]
fn canonical_bytes_preserve_order_and_distinct_withdrawals_across_versions() {
    let catalog = Catalog::build(
        "orbit".into(),
        vec![package("orbit.z", "1.0.0"), package("orbit.a", "2.0.0")],
        vec![
            package("orbit.z", "0.9.0"),
            package("orbit.z", "0.8.0"),
            package("orbit.z", "1.1.0"),
        ],
    )
    .unwrap();
    let bytes = text(&catalog);
    let expected = format!(
        r#"{{"schema":1,"kind":"zerus-extension-catalog","namespace":"orbit","packages":{},"withdrawn":{}}}"#,
        serde_json::to_string(&catalog.packages).unwrap(),
        serde_json::to_string(&catalog.withdrawn).unwrap(),
    );
    assert_eq!(bytes, expected);
    let parsed = Catalog::parse(&serde_json::to_string_pretty(&json!(catalog)).unwrap()).unwrap();
    assert_eq!(text(&parsed), bytes);
    assert_eq!(parsed.packages[0].manifest.id(), "orbit.z");
    assert_eq!(parsed.withdrawn[1].version, "0.8.0");
    assert_eq!(parsed.withdrawn[2].version, "1.1.0");
}

#[test]
fn withdrawal_only_contains_the_exact_verified_pin() {
    let old = package("orbit.private", "4294967295.0.3");
    let digest = old.digest.clone();
    let catalog = Catalog::build("orbit".into(), vec![], vec![old]).unwrap();
    let bytes = text(&catalog);
    assert_eq!(
        bytes,
        format!(
            r#"{{"schema":1,"kind":"zerus-extension-catalog","namespace":"orbit","packages":[],"withdrawn":[{{"id":"orbit.private","version":"4294967295.0.3","digest":"{digest}"}}]}}"#
        )
    );
    assert_eq!(text(&Catalog::parse(&bytes).unwrap()), bytes);
    assert!(!bytes.contains("activity.groups"));
    let mut forged = package("orbit.private", "1.0.0");
    forged.digest = "0".repeat(64);
    assert_eq!(
        Catalog::build("orbit".into(), vec![], vec![forged]).unwrap_err(),
        Error::Invalid
    );
    assert_eq!(
        Catalog::build("orbit".into(), vec![], vec![]).unwrap_err(),
        Error::Invalid
    );
}

#[test]
fn strict_objects_reject_duplicate_keys_arrays_and_private_extras() {
    let encoded = text(&sample());
    for bad in [
        encoded.replacen(r#""schema":"#, r#""\u0073chema":1,"schema":"#, 1),
        encoded.replacen(r#""manifest":"#, r#""digest":"duplicate","manifest":"#, 1),
        encoded.replacen(r#""display":"#, r#""display":"counts","display":"#, 1),
        encoded.replace(r#""withdrawn":[{"#, r#""withdrawn":[{"\u0069d":"private","#),
        encoded.replacen(r#""kind":"#, r#""url":"https://example.test/","kind":"#, 1),
        encoded.replacen(r#""manifest":"#, r#""script":"private()","manifest":"#, 1),
        encoded.replace(r#""withdrawn":[{"#, r#""withdrawn":[{"reason":"private","#),
        encoded.clone() + "{}",
    ] {
        assert_eq!(Catalog::parse(&bad).unwrap_err(), Error::Invalid);
    }
    let original = json!(sample());
    let p = &original["packages"][0];
    let w = &original["withdrawn"][0];
    reject(
        &json!([1, "zerus-extension-catalog", "orbit", [p], [w]]),
        Error::Invalid,
    );
    for (path, replacement) in [
        ("/packages/0", json!([p["manifest"], p["digest"]])),
        ("/withdrawn/0", json!([w["id"], w["version"], w["digest"]])),
        (
            "/packages/0/manifest/requires",
            json!([1, p["manifest"]["requires"]["features"]]),
        ),
        ("/withdrawn", Value::Null),
        ("/packages", Value::Null),
        ("/kind", json!("zerus.extension-kit")),
    ] {
        let mut data = original.clone();
        *data.pointer_mut(path).unwrap() = replacement;
        reject(&data, Error::Invalid);
    }
    for key in ["schema", "kind", "namespace", "packages", "withdrawn"] {
        let mut data = original.clone();
        data.as_object_mut().unwrap().remove(key);
        reject(&data, Error::Invalid);
    }
}

#[test]
fn compatibility_and_manifest_grant_errors_are_preserved() {
    for (path, value, error) in [
        ("/schema", json!(2), Error::Incompatible),
        ("/packages/0/manifest/schema", json!(2), Error::Incompatible),
        (
            "/packages/0/manifest/requires/extensions",
            json!(9),
            Error::Incompatible,
        ),
        (
            "/packages/0/manifest/permissions",
            json!(["private.read/1"]),
            Error::Permissions,
        ),
        (
            "/packages/0/manifest/version",
            json!("01.2.3"),
            Error::Version,
        ),
        ("/packages/0/digest", json!("0".repeat(64)), Error::Invalid),
    ] {
        let mut data = json!(sample());
        *data.pointer_mut(path).unwrap() = value;
        reject(&data, error);
    }
}

#[test]
fn namespace_and_withdrawal_validation_apply_even_after_mutation() {
    for name in [
        "studio",
        "zerus",
        "Orbit",
        "orbit.nested",
        "bad-",
        "",
        "bad@name",
    ] {
        let mut catalog = sample();
        catalog.namespace = name.into();
        reject(&json!(catalog), Error::Invalid);
        assert_eq!(catalog.canonical_json(), Err(Error::Invalid));
    }
    for namespace in ["studio", "zerus"] {
        let manifest = package(&format!("{namespace}.valid"), "1.0.0");
        assert_eq!(
            Catalog::build(namespace.into(), vec![manifest], vec![]).unwrap_err(),
            Error::Invalid
        );
    }
    for id in [
        "orbit",
        "orbit.",
        "orbit-2.item",
        "orbit..a",
        "orbit.Upper",
        "other.item",
    ] {
        let mut catalog = sample();
        catalog.withdrawn[0].id = id.into();
        assert_eq!(catalog.canonical_json(), Err(Error::Invalid));
    }
    for version in [
        "1",
        "1.0",
        "1.00.0",
        "+1.2.3",
        "1.2.3.4",
        "1.2.3-beta",
        "4294967296.0.0",
    ] {
        let mut catalog = sample();
        catalog.withdrawn[0].version = version.into();
        reject(&json!(catalog), Error::Version);
        assert_eq!(catalog.canonical_json(), Err(Error::Version));
    }
    for digest in [
        "A".repeat(64),
        "z".repeat(64),
        "a".repeat(63),
        "b".repeat(65),
    ] {
        let mut catalog = sample();
        catalog.withdrawn[0].digest = digest;
        reject(&json!(catalog), Error::Invalid);
    }
    let mut catalog = sample();
    catalog.packages[0].digest = "0".repeat(64);
    assert_eq!(catalog.canonical_json(), Err(Error::Invalid));
}

#[test]
fn active_ids_version_pairs_and_digests_are_unambiguous() {
    let active = package("orbit.tools", "1.0.0");
    let other = package("orbit.tools", "2.0.0");
    for (listed, withdrawn) in [
        (vec![active.clone(), other.clone()], vec![]),
        (vec![active.clone()], vec![active.clone()]),
        (vec![], vec![other.clone(), other]),
        (vec![package("orbital.tools", "1.0.0")], vec![]),
    ] {
        assert_eq!(
            Catalog::build("orbit".into(), listed, withdrawn).unwrap_err(),
            Error::Invalid
        );
    }
    let mut catalog = sample();
    catalog.withdrawn[0].digest = catalog.packages[0].digest.clone();
    reject(&json!(catalog), Error::Invalid);
    let mut catalog = sample();
    catalog.withdrawn[0].id = "orbit.tools.groups".into();
    catalog.withdrawn[0].version = "1.0.0".into();
    reject(&json!(catalog), Error::Invalid);
}

#[test]
fn byte_limits_apply_to_original_objects_before_compaction() {
    let bytes = text(&sample());
    let at_cap = format!("{bytes}{}", " ".repeat(MAX_CATALOG_BYTES - bytes.len()));
    assert_eq!(text(&Catalog::parse(&at_cap).unwrap()), bytes);
    assert_eq!(Catalog::parse(&(at_cap + " ")).unwrap_err(), Error::Limit);
    let manifest = serde_json::to_string(&sample().packages[0].manifest).unwrap();
    for length in [MAX_BYTES, MAX_BYTES + 1] {
        let spaces = " ".repeat(length - manifest.len());
        let padded = manifest.replacen('{', &format!("{{{spaces}"), 1);
        let raw = bytes.replace(&manifest, &padded);
        if length == MAX_BYTES {
            assert_eq!(text(&Catalog::parse(&raw).unwrap()), bytes);
        } else {
            assert_eq!(Catalog::parse(&raw).unwrap_err(), Error::Limit);
        }
    }
}

#[test]
fn entry_limits_precede_per_entry_decoding_and_validation() {
    let listed = (0..MAX_CATALOG_PACKAGES)
        .map(|i| package(&format!("orbit.p{i}"), "1.0.0"))
        .collect();
    let retired = (0..MAX_WITHDRAWALS)
        .map(|i| package("orbit.old", &format!("1.0.{i}")))
        .collect();
    let mut catalog = Catalog::build("orbit".into(), listed, retired).unwrap();
    Catalog::parse(&text(&catalog)).unwrap();
    for key in ["packages", "withdrawn"] {
        let mut data = json!(catalog);
        data[key].as_array_mut().unwrap().push(Value::Null);
        reject(&data, Error::Limit);
    }
    catalog.packages.push(catalog.packages[0].clone());
    assert_eq!(catalog.canonical_json(), Err(Error::Limit));
    let mut huge = json!(sample());
    huge["packages"] = json!(vec![0; 100_000]);
    reject(&huge, Error::Limit);
}
