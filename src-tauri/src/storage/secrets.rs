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
#[path = "../../tests/unit/storage/secrets.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/storage/secrets_zeroizing.rs"]
mod zeroizing_tests;
