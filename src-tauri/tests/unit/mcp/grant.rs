use super::*;
use crate::connection::config::{AiAccess, Driver, SslMode};
use crate::storage::secrets::{MemoryStore, SecretStore, db_account, remove_all};

fn server() -> ConnectionConfig {
    let mut c = ConnectionConfig::sqlite("s".into(), "shop".into(), String::new());
    c.driver = Driver::Postgres;
    c.file = None;
    c.host = "db.internal".into();
    c.port = 5432;
    c.user = "app".into();
    c.advanced.ai_access = AiAccess::Allow;
    c
}

#[test]
fn a_grant_holds_only_for_the_settings_it_was_made_with() {
    let store = MemoryStore::default();
    store.set(&db_account("s"), "pw").unwrap();
    let c = server();
    assert!(load(&store, &c).is_none(), "nothing granted yet");
    update(&store, &c).unwrap();
    assert_eq!(load(&store, &c).unwrap().password.unwrap().as_str(), "pw");

    let changes: [fn(&mut ConnectionConfig); 9] = [
        |c| c.host = "elsewhere.example".into(),
        |c| c.port = 1,
        |c| c.user = "root".into(),
        |c| c.database = "other".into(),
        |c| c.driver = Driver::Mysql,
        |c| c.ssl.mode = SslMode::Disable,
        |c| c.ssh.enabled = true,
        |c| c.advanced.on_connect = "SET role admin".into(),
        |c| c.advanced.ai_access = AiAccess::Ask,
    ];
    for (i, change) in changes.iter().enumerate() {
        let mut edited = c.clone();
        change(&mut edited);
        assert!(load(&store, &edited).is_none(), "change {i}");
    }
    // What only changes how the source looks leaves it standing.
    let mut renamed = c.clone();
    renamed.name = "other name".into();
    renamed.advanced.color = "red".into();
    renamed.advanced.record_history = false;
    assert!(load(&store, &renamed).is_some());
}

#[test]
fn turning_access_off_or_removing_the_source_takes_the_grant_away() {
    let store = MemoryStore::default();
    let mut c = server();
    update(&store, &c).unwrap();
    let had = c.clone();
    c.advanced.ai_access = AiAccess::Off;
    revoke(&store, Some(&had), &c).unwrap();
    assert!(store.get(&ai_account("s")).unwrap().is_none());

    c.advanced.ai_access = AiAccess::Allow;
    update(&store, &c).unwrap();
    remove_all(&store, "s").unwrap();
    assert!(store.get(&ai_account("s")).unwrap().is_none());
}

/// A keychain that refuses to delete, and with `locked` to read as well.
struct NoDelete {
    inner: MemoryStore,
    locked: std::sync::atomic::AtomicBool,
}

impl SecretStore for NoDelete {
    fn get(&self, account: &str) -> AppResult<Option<Secret>> {
        if self.locked.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(AppError::Invalid("no keychain".into()));
        }
        self.inner.get(account)
    }
    fn set(&self, account: &str, value: &str) -> AppResult<()> {
        self.inner.set(account, value)
    }
    fn delete(&self, _: &str) -> AppResult<()> {
        Err(AppError::Invalid("no keychain".into()))
    }
}

#[test]
fn a_grant_that_cannot_be_removed_is_reported() {
    let store = NoDelete {
        inner: MemoryStore::default(),
        locked: false.into(),
    };
    let on = server();
    let mut off = on.clone();
    off.advanced.ai_access = AiAccess::Off;
    update(&store, &on).unwrap();

    assert!(revoke(&store, Some(&on), &off).is_err());
    // A grant still there is reported whatever the file says.
    assert!(revoke(&store, Some(&off), &off).is_err());
    // Nor does a keychain that cannot be read, when access was on.
    store
        .locked
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(revoke(&store, Some(&on), &off).is_err());
    // A source that did not have it still saves.
    revoke(&store, Some(&off), &off).unwrap();
    update(&store, &off).unwrap();
}
