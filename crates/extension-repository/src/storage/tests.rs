use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

fn sandbox() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

#[test]
fn state_is_exclusive_bound_to_the_source_and_required_after_initialization() {
    let dir = sandbox();
    let path = dir.path();
    let (writer, mut state) = State::writer(path, [1; 32]).unwrap();
    assert!(matches!(State::writer(path, [1; 32]), Err(Error::Busy)));
    state.accept(40, [9; 32]);
    state.save(path).unwrap();
    drop(writer);
    assert!(matches!(State::writer(path, [2; 32]), Err(Error::Storage)));
    let last = State::writer(path, [1; 32])
        .unwrap()
        .1
        .checkpoint()
        .unwrap();
    assert_eq!((last.sequence, last.sha256), (40, [9; 32]));
    let file = path.join("state.json");
    let mut disk: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    disk["state"]["last"] = serde_json::Value::Null;
    fs::write(&file, disk.to_string()).unwrap();
    assert!(matches!(State::writer(path, [1; 32]), Err(Error::Storage)));
    fs::remove_file(file).unwrap();
    assert!(matches!(State::writer(path, [1; 32]), Err(Error::Storage)));
}

#[test]
fn local_files_must_be_private_regular_single_link_and_bounded() {
    let dir = sandbox();
    let f = dir.path().join("connection.json");
    let link = dir.path().join("alias");
    fs::write(&f, "ab").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(read(&f, 2), Err(Error::Storage));
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(read(&f, 2), Ok(b"ab".to_vec()));
    assert_eq!(read(&f, 1), Err(Error::Storage));
    symlink(&f, &link).unwrap();
    assert_eq!(read(&link, 2), Err(Error::Storage));
    fs::remove_file(&link).unwrap();
    fs::hard_link(&f, &link).unwrap();
    assert_eq!(read(&f, 2), Err(Error::Storage));
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o750)).unwrap();
    assert_eq!(private_directory(dir.path()), Err(Error::Storage));
}

#[test]
fn an_unreadable_checkpoint_never_starts_an_empty_generation() {
    let dir = sandbox();
    let state = dir.path().join("state.json");
    symlink("missing", &state).unwrap();
    assert!(matches!(
        State::writer(dir.path(), [1; 32]),
        Err(Error::Storage)
    ));
    assert!(state.is_symlink());
}

#[test]
fn first_writer_owns_the_lock_before_publishing_the_initial_checkpoint() {
    let dir = sandbox();
    let (guard, new) = writer_lock(&dir.path().join("writer.lock")).unwrap();
    assert!(new);
    assert!(!dir.path().join("state.json").exists());
    assert!(matches!(
        State::writer(dir.path(), [1; 32]),
        Err(Error::Busy)
    ));
    drop(guard);
    // A vanished writer cannot authorize resetting a missing checkpoint.
    assert!(matches!(
        State::writer(dir.path(), [1; 32]),
        Err(Error::Storage)
    ));
}
