use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    Database(#[from] sqlx::Error),
    #[error("unknown connection: {0}")]
    UnknownConnection(String),
    #[error("no such table: {0}")]
    UnknownTable(String),
    #[error("no such column: {0}")]
    UnknownColumn(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("Keychain: {0}")]
    Secret(String),
    #[error("SSH tunnel: {0}")]
    Tunnel(String),
}

impl AppError {
    /// The kind, for the window to act on without reading the message.
    fn code(&self) -> &'static str {
        match self {
            Self::Database(_) => "database",
            Self::UnknownConnection(_) => "unknown_connection",
            Self::UnknownTable(_) => "unknown_table",
            Self::UnknownColumn(_) => "unknown_column",
            Self::Invalid(_) => "invalid",
            Self::Io(_) => "io",
            Self::Secret(_) => "secret",
            Self::Tunnel(_) => "tunnel",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("AppError", 2)?;
        out.serialize_field("code", self.code())?;
        out.serialize_field("message", &self.to_string())?;
        out.end()
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
#[path = "../tests/unit/error.rs"]
mod tests;
