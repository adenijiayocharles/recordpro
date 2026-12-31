//! Passwords and SSH passphrases. They go to the macOS Keychain and nowhere
//! else: not to the connections file, not to history, not to logs.

use crate::connection::config::{
    ConnectionConfig, Driver, SecretStatus, Secrets, SshAuth, SslMode,
};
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

/// The user's yes to AI access, with the login it covers (see `mcp::grant`).
pub fn ai_account(id: &str) -> String {
    format!("{id}:ai")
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

/// `save`, then `then`. If either fails, the secrets are put back as they were,
/// so a new password is never left beside the old server's settings.
pub fn save_with(
    store: &dyn SecretStore,
    id: &str,
    secrets: &Secrets,
    then: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    let (password, ssh_secret) = resolve(store, id, &Secrets::default())?;
    // Only what this save touches is put back; an empty one means it was not there.
    let before = Secrets {
        password: secrets
            .password
            .as_ref()
            .map(|_| password.unwrap_or_default()),
        ssh_secret: secrets
            .ssh_secret
            .as_ref()
            .map(|_| ssh_secret.unwrap_or_default()),
    };
    let done = save(store, id, secrets).and_then(|()| then());
    if done.is_err() {
        // The first failure is the one to report.
        let _ = save(store, id, &before);
    }
    done
}

pub fn status(store: &dyn SecretStore, id: &str) -> AppResult<SecretStatus> {
    Ok(SecretStatus {
        password: store.get(&db_account(id))?.is_some(),
        ssh_secret: store.get(&ssh_account(id))?.is_some(),
    })
}

pub fn remove_all(store: &dyn SecretStore, id: &str) -> AppResult<()> {
    store.delete(&db_account(id))?;
    store.delete(&ssh_account(id))?;
    store.delete(&ai_account(id))
}

fn same_host(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn same_bastion(a: &ConnectionConfig, b: &ConnectionConfig) -> bool {
    same_host(&a.ssh.host, &b.ssh.host) && a.ssh.port == b.ssh.port && a.ssh.user == b.ssh.user
}

/// How much a connection proves about who is at the other end, as each driver
/// reads the mode.
fn server_check(c: &ConnectionConfig) -> u8 {
    // MongoDB and Redis verify fully under every mode but "require".
    let verifies_under_prefer = matches!(c.driver, Driver::Mongodb | Driver::Redis);
    match c.ssl.mode {
        _ if !c.ssl.enabled => 0,
        SslMode::Disable => 0,
        SslMode::Require => 2,
        _ if verifies_under_prefer => 4,
        SslMode::Prefer => 1,
        SslMode::VerifyCa => 3,
        SslMode::VerifyFull => 4,
    }
}

/// Whether the server is now checked less, or against another authority.
fn trusts_more(saved: &ConnectionConfig, now: &ConnectionConfig) -> bool {
    let (before, after) = (server_check(saved), server_check(now));
    after < before || (after >= 3 && before >= 3 && saved.ssl.ca_cert != now.ssl.ca_cert)
}

/// A saved password belongs to the server and user it was saved for. Refuses
/// to use it anywhere else, so changing the host of a data source (by hand or
/// by pasting a URL) cannot hand the password to another server.
pub fn check_password_stays(
    store: &dyn SecretStore,
    saved: Option<&ConnectionConfig>,
    now: &ConnectionConfig,
    typed: &Secrets,
) -> AppResult<()> {
    let Some(saved) = saved else { return Ok(()) };
    if typed.password.is_some() || now.driver == Driver::Sqlite {
        return Ok(());
    }
    let same = saved.driver == now.driver
        && same_host(&saved.host, &now.host)
        && saved.port == now.port
        && saved.user == now.user
        // Anyone able to pose as the server would be handed the password.
        && !trusts_more(saved, now)
        // Through a tunnel the host name is looked up on the SSH server.
        && saved.ssh.enabled == now.ssh.enabled
        && (!now.ssh.enabled || same_bastion(saved, now));
    if same || store.get(&db_account(&saved.id))?.is_none() {
        return Ok(());
    }
    Err(AppError::Invalid(
        "The server, user or SSL settings changed, so the saved password was not used. Type the password again, or remove it.".into(),
    ))
}

/// The same for an SSH password. A key passphrase only unlocks a file on this
/// machine, so it is not held back.
pub fn check_ssh_secret_stays(
    store: &dyn SecretStore,
    saved: Option<&ConnectionConfig>,
    now: &ConnectionConfig,
    typed: &Secrets,
) -> AppResult<()> {
    let Some(saved) = saved else { return Ok(()) };
    if typed.ssh_secret.is_some() || !now.ssh.enabled || now.ssh.auth != SshAuth::Password {
        return Ok(());
    }
    let same = saved.ssh.enabled && saved.ssh.auth == SshAuth::Password && same_bastion(saved, now);
    if same || store.get(&ssh_account(&saved.id))?.is_none() {
        return Ok(());
    }
    Err(AppError::Invalid(
        "The SSH server or user changed, so the saved SSH password was not used. Type it again, or remove it.".into(),
    ))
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
