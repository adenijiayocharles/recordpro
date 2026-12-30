//! The user's yes to AI access on a data source, kept in the Keychain.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::connection::config::{AiAccess, ConnectionConfig};
use crate::error::{AppError, AppResult};
use crate::storage::secrets::{Secret, SecretStore, ai_account, db_account, ssh_account};

/// What is kept under the source's AI account. Anything able to edit
/// `connections.json` cannot write this without already knowing the password,
/// and `--mcp` uses no other copy of it.
#[derive(Serialize, Deserialize)]
struct Stored {
    /// Fingerprint of the settings the user saved.
    settings: String,
    password: Option<Secret>,
    ssh_secret: Option<Secret>,
}

pub struct Grant {
    pub password: Option<Secret>,
    pub ssh_secret: Option<Secret>,
}

/// Everything that decides where the login goes, what runs on arrival, and what
/// the assistant may do. Listed field by field, so that a setting added later
/// does not end every grant.
pub(crate) fn fingerprint(c: &ConnectionConfig) -> String {
    let settings = serde_json::json!([
        c.id,
        c.driver,
        c.file,
        c.host,
        c.port,
        c.database,
        c.user,
        c.ssl,
        c.ssh,
        c.advanced.on_connect,
        c.advanced.allow_insecure,
        c.advanced.auth_source,
        c.advanced.production,
        c.advanced.ai_access,
    ]);
    Sha256::digest(settings.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Call after the app saves a data source and its secrets.
pub fn update(store: &dyn SecretStore, config: &ConnectionConfig) -> AppResult<()> {
    let account = ai_account(&config.id);
    if config.effective_ai_access() == AiAccess::Off {
        // A leftover no longer matches anyway: the fingerprint holds the choice.
        let _ = store.delete(&account);
        return Ok(());
    }
    let stored = Stored {
        settings: fingerprint(config),
        password: store.get(&db_account(&config.id))?,
        ssh_secret: store.get(&ssh_account(&config.id))?,
    };
    let text = Zeroizing::new(
        serde_json::to_string(&stored).map_err(|e| AppError::Invalid(e.to_string()))?,
    );
    store.set(&account, &text)
}

/// The grant for these settings, if the user gave one for exactly these.
pub fn load(store: &dyn SecretStore, config: &ConnectionConfig) -> Option<Grant> {
    let text = store.get(&ai_account(&config.id)).ok()??;
    let stored: Stored = serde_json::from_str(&text).ok()?;
    (stored.settings == fingerprint(config)).then_some(Grant {
        password: stored.password,
        ssh_secret: stored.ssh_secret,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/grant.rs"]
mod tests;
