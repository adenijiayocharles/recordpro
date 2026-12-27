use super::*;

fn cfg(id: &str, name: &str) -> ConnectionConfig {
    ConnectionConfig::sqlite(id.into(), name.into(), format!("/tmp/{name}.db"))
}

#[test]
fn missing_file_is_an_empty_list() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConnectionStore::new(dir.path().join("connections.json"));
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn upsert_adds_then_replaces_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConnectionStore::new(dir.path().join("sub/connections.json"));
    store.upsert(cfg("a", "one")).unwrap();
    store.upsert(cfg("b", "two")).unwrap();
    store.upsert(cfg("a", "renamed")).unwrap();
    let names: Vec<_> = store.list().unwrap().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["renamed", "two"]);
    assert_eq!(store.get("b").unwrap().name, "two");
}

#[test]
fn remove_and_unknown_ids() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConnectionStore::new(dir.path().join("connections.json"));
    store.upsert(cfg("a", "one")).unwrap();
    store.remove("a").unwrap();
    store.remove("never-existed").unwrap();
    assert!(matches!(
        store.get("a"),
        Err(AppError::UnknownConnection(_))
    ));
}

#[test]
fn a_damaged_file_is_an_error_not_an_empty_list() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connections.json");
    fs::write(&path, "{ not json").unwrap();
    let store = ConnectionStore::new(path.clone());
    assert!(store.list().is_err());
    // And saving must not silently wipe it.
    assert!(store.upsert(cfg("a", "one")).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "{ not json");
}

#[cfg(unix)]
#[test]
fn the_file_is_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connections.json");
    ConnectionStore::new(path.clone())
        .upsert(cfg("a", "one"))
        .unwrap();
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn the_file_never_contains_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connections.json");
    ConnectionStore::new(path.clone())
        .upsert(cfg("a", "one"))
        .unwrap();
    let text = fs::read_to_string(path).unwrap().to_lowercase();
    assert!(!text.contains("password"));
    assert!(!text.contains("passphrase"));
}

#[test]
fn saves_made_at_the_same_time_are_all_kept() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConnectionStore::new(dir.path().join("connections.json"));
    std::thread::scope(|s| {
        for n in 0..32 {
            let store = &store;
            s.spawn(move || store.upsert(cfg(&format!("id{n}"), "x")).unwrap());
        }
    });
    assert_eq!(store.list().unwrap().len(), 32);
}
