use super::*;
use tuf::{
    crypto::{Ed25519PrivateKey, PrivateKey},
    metadata::{
        RootMetadataBuilder, SnapshotMetadataBuilder, TargetsMetadata, TimestampMetadataBuilder,
    },
};

fn signer() -> Ed25519PrivateKey {
    Ed25519PrivateKey::from_pkcs8(&Ed25519PrivateKey::pkcs8().unwrap()).unwrap()
}

fn root(key: &Ed25519PrivateKey, version: u32) -> Vec<u8> {
    RootMetadataBuilder::new()
        .version(version)
        .root_key(key.public().clone())
        .timestamp_key(key.public().clone())
        .snapshot_key(key.public().clone())
        .targets_key(key.public().clone())
        .signed::<Pouf1>(key)
        .unwrap()
        .to_raw()
        .unwrap()
        .as_bytes()
        .to_vec()
}

#[test]
fn cached_transition_chain_replays_from_the_anchor_and_stops_at_the_bound() {
    let key = signer();
    let bootstrap = root(&key, 1);
    let mut state = History::default();
    let mut version = 1;
    let err = roots(&mut state, &bootstrap, &mut |path| {
        version += 1;
        assert_eq!(path, format!("/metadata/{version}.root.json"));
        Ok(Some(root(&key, version)))
    })
    .unwrap_err();
    assert_eq!(err, Error::Limits);
    assert_eq!(state.roots.len(), MAX_ROOTS);
    let mut saved: History = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    let db = roots(&mut saved, &bootstrap, &mut |path| {
        assert_eq!(path, "/metadata/10.root.json");
        Ok(None)
    })
    .unwrap();
    assert_eq!(db.trusted_root().version(), 9);
    let no_requests = &mut |_: &str| panic!("unverified cached chain");
    assert!(roots(&mut saved, &root(&signer(), 1), no_requests).is_err());
    saved.roots.remove(0);
    assert!(roots(&mut saved, &bootstrap, no_requests).is_err());
}

#[test]
fn a_verified_timestamp_pins_the_snapshot_floor_even_if_the_snapshot_is_missing() {
    let key = signer();
    let bootstrap = root(&key, 1);
    let mut state = History::default();
    let request = |state: &mut History, version, snapshot_version| {
        let snapshot =
            MetadataDescription::from_slice(b"absent", snapshot_version, &[HashAlgorithm::Sha256])
                .unwrap();
        let timestamp = TimestampMetadataBuilder::from_metadata_description(snapshot)
            .version(version)
            .signed::<Pouf1>(&key)
            .unwrap()
            .to_raw()
            .unwrap();
        let mut requested = false;
        let result = resolve(state, &bootstrap, &mut |path| {
            if path == "/metadata/timestamp.json" {
                return Ok(Some(timestamp.as_bytes().to_vec()));
            }
            if path == format!("/metadata/{snapshot_version}.snapshot.json") {
                requested = true;
            }
            Ok(None)
        });
        assert_eq!(result.unwrap_err(), Error::Metadata);
        requested
    };
    assert!(request(&mut state, 5, 3));
    let mut saved: History = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    assert!(!request(&mut saved, 4, 3));
    assert!(!request(&mut saved, 6, 2));
    assert_eq!(saved.timestamp.as_ref().unwrap().version, 5);
    assert!(request(&mut saved, 6, 4));
}

#[test]
fn newer_snapshot_cannot_drop_or_decrease_an_unfetched_role() {
    let key = signer();
    let mut state = History::default();
    let mut update = |version, other| {
        let mut builder = SnapshotMetadataBuilder::new().version(version);
        let top = MetadataDescription::from_slice(b"targets", 1, &[]).unwrap();
        builder = builder.insert_metadata_description(MetadataPath::targets(), top);
        if let Some(revision) = other {
            let entry = MetadataDescription::from_slice(b"other", revision, &[]).unwrap();
            builder =
                builder.insert_metadata_description(MetadataPath::new("other").unwrap(), entry);
        }
        let snapshot = builder.build().unwrap();
        let raw = tuf::metadata::SignedMetadata::<Pouf1, _>::new(&snapshot, &key)
            .unwrap()
            .to_raw()
            .unwrap();
        state.record_snapshot(&snapshot, &raw)
    };
    update(3, Some(2)).unwrap();
    assert_eq!(update(4, None), Err(Error::Metadata));
    assert_eq!(update(4, Some(1)), Err(Error::Metadata));
    update(4, Some(2)).unwrap();
}

#[test]
fn metadata_fetch_checks_signed_lengths_and_hashes_before_decoding() {
    let expected =
        MetadataDescription::<SnapshotMetadata>::from_slice(b"data", 2, &[HashAlgorithm::Sha256])
            .unwrap();
    for data in [b"bad".as_slice(), b"fake", b"data "] {
        let err = described(&mut |_| Ok(Some(data.to_vec())), "snapshot", &expected).unwrap_err();
        assert_eq!(err, Error::Metadata);
    }
    let large =
        MetadataDescription::<SnapshotMetadata>::new(3, Some(MAX_METADATA + 1), Default::default())
            .unwrap();
    assert_eq!(
        described(&mut |_| panic!("unexpected fetch"), "snapshot", &large).unwrap_err(),
        Error::Limits
    );
}

#[test]
fn missing_fields_or_oversized_cached_roots_are_not_empty_history() {
    let mut json = serde_json::to_value(History::default()).unwrap();
    json.as_object_mut().unwrap().remove("orbit");
    assert!(serde_json::from_value::<History>(json).is_err());
    let mut state = History::default();
    state.roots.push(" ".repeat(MAX_METADATA + 1));
    let result = resolve(&mut state, &[], &mut |_| panic!("unexpected fetch"));
    assert_eq!(result.unwrap_err(), Error::Limits);
}

#[test]
fn metadata_pins_reject_same_version_changes_and_rollback() {
    let raw = bounded::<TargetsMetadata>(b"accepted".to_vec()).unwrap();
    let changed = bounded::<TargetsMetadata>(b"changed".to_vec()).unwrap();
    let last = Some(Pin::advance(&None, 3, &raw).unwrap());
    Pin::advance(&last, 3, &raw).unwrap();
    Pin::advance(&last, 5, &changed).unwrap();
    assert!(Pin::advance(&last, 3, &changed).is_err());
    assert!(Pin::advance(&last, 2, &raw).is_err());
}
