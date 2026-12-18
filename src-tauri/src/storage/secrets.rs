//! Passwords and SSH passphrases. They go to the macOS Keychain and nowhere
//! else: not to the connections file, not to history, not to logs.

use crate::connection::config::{SecretStatus, Secrets};
use crate::error::{AppError, AppResult};

/// A password or passphrase held in memory. Its text is overwritten with zeros
/// when it is dropped, so it does not linger in freed memory.
pub type Secret = zeroize::Zeroizing<String>;

/// The text of a secret, for the driver that needs it.
pub fn exposed(s: &Option<Secret>) -> Option<&str> {
    s.as_ref().map(|v| v.as_str())
}

pub trait SecretStore: Send + Sync {
    fn get(&self, account: &str) -> AppResult<Option<Secret>>;
    fn set(&self, account: &str, value: &str) -> AppResult<()>;
    fn delete(&self, account: &str) -> AppResult<()>;
}

const SERVICE: &str = "RecordPro";

pub fn db_account(id: &str) -> String {
    format!("{id}:db")
}
pub fn ssh_account(id: &str) -> String {
    format!("{id}:ssh")
}

/// The macOS Keychain (or the platform's own store elsewhere).
pub struct Keychain;

impl Keychain {
    fn entry(account: &str) -> AppResult<keyring::Entry> {
        keyring::Entry::new(SERVICE, account).map_err(|e| AppError::Secret(e.to_string()))
    }
}

impl SecretStore for Keychain {
    fn get(&self, account: &str) -> AppResult<Option<Secret>> {
        match Self::entry(account)?.get_password() {
            Ok(v) => Ok(Some(Secret::new(v))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AppError::Secret(e.to_string())),
        }
    }
    fn set(&self, account: &str, value: &str) -> AppResult<()> {
        Self::entry(account)?
            .set_password(value)
            .map_err(|e| AppError::Secret(e.to_string()))
    }
    fn delete(&self, account: &str) -> AppResult<()> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AppError::Secret(e.to_string())),
        }
    }
}

/// For tests, so they never touch the real Keychain.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryStore(std::sync::Mutex<std::collections::HashMap<String, String>>);

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn get(&self, account: &str) -> AppResult<Option<Secret>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(account)
            .cloned()
            .map(Secret::new))
    }
    fn set(&self, account: &str, value: &str) -> AppResult<()> {
        self.0.lock().unwrap().insert(account.into(), value.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> AppResult<()> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

/// Apply the "None = keep, empty = remove, text = replace" rule for one slot.
fn apply(store: &dyn SecretStore, account: &str, incoming: &Option<Secret>) -> AppResult<()> {
    match incoming {
        None => Ok(()),
        Some(v) if v.is_empty() => store.delete(account),
        Some(v) => store.set(account, v),
    }
}

pub fn save(store: &dyn SecretStore, id: &str, secrets: &Secrets) -> AppResult<()> {
    apply(store, &db_account(id), &secrets.password)?;
    apply(store, &ssh_account(id), &secrets.ssh_secret)
}

pub fn status(store: &dyn SecretStore, id: &str) -> AppResult<SecretStatus> {
    Ok(SecretStatus {
        password: store.get(&db_account(id))?.is_some(),
        ssh_secret: store.get(&ssh_account(id))?.is_some(),
    })
}

pub fn remove_all(store: &dyn SecretStore, id: &str) -> AppResult<()> {
    store.delete(&db_account(id))?;
    store.delete(&ssh_account(id))
}

/// The secrets to use for a connection attempt: what the dialog just typed,
/// falling back to what is already stored for a saved data source.
pub fn resolve(
    store: &dyn SecretStore,
    id: &str,
    typed: &Secrets,
) -> AppResult<(Option<Secret>, Option<Secret>)> {
    let pick = |typed: &Option<Secret>, account: String| -> AppResult<Option<Secret>> {
        match typed {
            Some(v) if v.is_empty() => Ok(None),
            Some(v) => Ok(Some(v.clone())),
            None => store.get(&account),
        }
    };
    Ok((
        pick(&typed.password, db_account(id))?,
        pick(&typed.ssh_secret, ssh_account(id))?,
    ))
}

#[cfg(test)]
mod tests {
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
}

#[cfg(test)]
mod zeroizing_tests {
    use super::*;

    #[test]
    fn secrets_are_wiped_when_dropped_and_never_printed() {
        let mut s = Secret::new("hunter2".to_string());
        // `zeroize` overwrites the bytes in place; check that directly on the buffer.
        let ptr = s.as_ptr();
        let len = s.len();
        zeroize::Zeroize::zeroize(&mut *s);
        assert!(s.is_empty());
        // The old bytes are zero (the allocation is still ours until drop).
        let after = unsafe { std::slice::from_raw_parts(ptr, len) };
        assert!(
            after.iter().all(|&b| b == 0),
            "the old bytes were left in memory"
        );
        let shown = format!(
            "{:?}",
            Secrets {
                password: Some(Secret::new("hunter2".into())),
                ssh_secret: None
            }
        );
        assert!(!shown.contains("hunter2"));
    }

    /// Talks to the real macOS Keychain, which may show a permission prompt, so it only
    /// runs on request: `cargo test keychain_round_trip -- --ignored`.
    #[test]
    #[ignore = "uses the real Keychain and may prompt"]
    fn keychain_round_trip() {
        let account = format!("test-{}:db", uuid::Uuid::new_v4());
        let store = Keychain;
        assert!(store.get(&account).unwrap().is_none());
        store.set(&account, "first").unwrap();
        assert_eq!(exposed(&store.get(&account).unwrap()), Some("first"));
        store.set(&account, "second").unwrap();
        assert_eq!(exposed(&store.get(&account).unwrap()), Some("second"));
        store.delete(&account).unwrap();
        assert!(store.get(&account).unwrap().is_none());
        // Removing what is already gone is not an error.
        store.delete(&account).unwrap();
    }
}
