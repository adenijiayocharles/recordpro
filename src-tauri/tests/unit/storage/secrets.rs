use super::*;

fn secrets(p: Option<&str>, s: Option<&str>) -> Secrets {
    Secrets {
        password: p.map(|v| Secret::new(v.into())),
        ssh_secret: s.map(|v| Secret::new(v.into())),
    }
}

#[test]
fn save_replaces_keeps_and_removes() {
    let store = MemoryStore::default();
    save(&store, "a", &secrets(Some("pw1"), Some("pp1"))).unwrap();
    assert_eq!(exposed(&store.get("a:db").unwrap()), Some("pw1"));

    // None leaves a slot alone, even while the other changes.
    save(&store, "a", &secrets(None, Some("pp2"))).unwrap();
    assert_eq!(exposed(&store.get("a:db").unwrap()), Some("pw1"));
    assert_eq!(exposed(&store.get("a:ssh").unwrap()), Some("pp2"));

    // Empty removes.
    save(&store, "a", &secrets(Some(""), None)).unwrap();
    assert_eq!(store.get("a:db").unwrap(), None);
    assert!(store.get("a:ssh").unwrap().is_some());
}

#[test]
fn status_reports_presence_without_values() {
    let store = MemoryStore::default();
    assert_eq!(
        status(&store, "a").unwrap(),
        SecretStatus {
            password: false,
            ssh_secret: false
        }
    );
    save(&store, "a", &secrets(Some("x"), None)).unwrap();
    assert_eq!(
        status(&store, "a").unwrap(),
        SecretStatus {
            password: true,
            ssh_secret: false
        }
    );
    // Booleans only: the value "x" never appears.
    let json = serde_json::to_string(&status(&store, "a").unwrap()).unwrap();
    assert_eq!(json, r#"{"password":true,"ssh_secret":false}"#);
}

#[test]
fn resolve_prefers_typed_values_then_stored_ones() {
    let store = MemoryStore::default();
    save(&store, "a", &secrets(Some("stored"), Some("stored-ssh"))).unwrap();
    let (db, ssh) = resolve(&store, "a", &secrets(Some("typed"), None)).unwrap();
    assert_eq!(exposed(&db), Some("typed"));
    assert_eq!(exposed(&ssh), Some("stored-ssh"));
    // An empty typed value means "no password", not "use the stored one".
    let (db, _) = resolve(&store, "a", &secrets(Some(""), None)).unwrap();
    assert_eq!(db, None);
    // An unsaved connection has nothing stored.
    let (db, _) = resolve(&store, "new", &secrets(None, None)).unwrap();
    assert_eq!(db, None);
}

#[test]
fn remove_all_clears_both_slots() {
    let store = MemoryStore::default();
    save(&store, "a", &secrets(Some("x"), Some("y"))).unwrap();
    remove_all(&store, "a").unwrap();
    assert_eq!(status(&store, "a").unwrap(), SecretStatus::default());
}
