//! A record of what went wrong short of a crash: connections that failed and
//! screen errors, in `errors.log`.
//!
//! Only the kind of failure is written. An error's message can quote a host, a
//! user, a statement or a row's value, so none of it is kept.

use std::path::PathBuf;

use crate::connection::config::Driver;
use crate::error::AppError;
use crate::storage::crashlog::append;

pub struct ErrorLog {
    path: PathBuf,
    version: String,
}

impl ErrorLog {
    pub fn new(path: PathBuf, version: String) -> Self {
        Self { path, version }
    }

    /// `what` is what was being done: `connect`, `test` or `tunnel`.
    pub fn connection_failed(&self, what: &str, driver: Driver, error: &AppError) {
        let driver = format!("{driver:?}").to_lowercase();
        self.write(&format!("{what} {driver} failed: {}", kind(error)));
    }

    /// An error the window caught. All three come from the page, so each is
    /// checked before it is written.
    /// The app could not start listening for assistants.
    pub fn ai_listen_failed(&self, error: &AppError) {
        self.write(&format!("ai listen failed: {}", kind(error)));
    }

    pub fn screen_failed(&self, source: &str, name: &str, place: &str) {
        let source = match source {
            "draw" | "event" | "promise" => source,
            _ => "screen",
        };
        let word = |s: &str, more: &str| {
            !s.is_empty()
                && s.len() <= 80
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
        };
        let name = if word(name, "_") { name } else { "Error" };
        let place = if word(place, "._-:") {
            place
        } else {
            "unknown place"
        };
        self.write(&format!("{source} error: {name} at {place}"));
    }

    fn write(&self, what: &str) {
        // There is nowhere left to report a failure to.
        let _ = append(&self.path, &self.version, what);
    }
}

/// The kind of a failure, in words chosen here.
fn kind(error: &AppError) -> String {
    match error {
        AppError::Database(e) => match e {
            sqlx::Error::Database(db) => match db.code() {
                Some(code) if code.chars().all(|c| c.is_ascii_alphanumeric()) => {
                    format!("refused by the server, code {code}")
                }
                _ => "refused by the server".into(),
            },
            sqlx::Error::Io(e) => format!("network, {:?}", e.kind()),
            sqlx::Error::Tls(_) => "TLS".into(),
            sqlx::Error::PoolTimedOut => "timed out".into(),
            sqlx::Error::Protocol(_) => "protocol".into(),
            sqlx::Error::Configuration(_) => "settings".into(),
            _ => "database".into(),
        },
        AppError::Io(e) => format!("file or network, {:?}", e.kind()),
        AppError::Secret(_) => "Keychain".into(),
        AppError::Tunnel(message) => format!("SSH tunnel{}", hint(message)),
        other => format!("other{}", hint(&other.to_string())),
    }
}

/// The MongoDB and Redis libraries and `ssh` only give text, so look in it for
/// the usual causes and write the cause's name, never the text.
fn hint(message: &str) -> &'static str {
    let text = message.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if has(&["timed out", "timeout", "did not answer"]) {
        ", timed out"
    } else if has(&["refused"]) {
        ", connection refused"
    } else if has(&["certificate", "tls", "ssl"]) {
        ", TLS"
    } else if has(&["auth", "password", "permission denied"]) {
        ", sign-in"
    } else {
        ""
    }
}

#[cfg(test)]
#[path = "../../tests/unit/storage/errorlog.rs"]
mod tests;
