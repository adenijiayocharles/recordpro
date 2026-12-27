//! The saved data sources, as one JSON file in the app data folder. No secrets.

use std::fs;
use std::path::PathBuf;

use crate::connection::config::ConnectionConfig;
use crate::error::{AppError, AppResult};

pub struct ConnectionStore {
    path: PathBuf,
    /// Held from reading the list to writing it back, so that of two saves at
    /// once neither is lost.
    writing: std::sync::Mutex<()>,
}

impl ConnectionStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            writing: Default::default(),
        }
    }

    pub fn list(&self) -> AppResult<Vec<ConnectionConfig>> {
        match fs::read_to_string(&self.path) {
            Ok(text) if text.trim().is_empty() => Ok(vec![]),
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| AppError::Invalid(format!("{} is damaged: {e}", self.path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(e.into()),
        }
    }

    pub fn get(&self, id: &str) -> AppResult<ConnectionConfig> {
        self.list()?
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| AppError::UnknownConnection(id.to_string()))
    }

    /// Add a data source, or replace the one with the same id.
    pub fn upsert(&self, config: ConnectionConfig) -> AppResult<()> {
        let _writing = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.list()?;
        match all.iter_mut().find(|c| c.id == config.id) {
            Some(slot) => *slot = config,
            None => all.push(config),
        }
        self.write(&all)
    }

    pub fn remove(&self, id: &str) -> AppResult<()> {
        let _writing = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.list()?;
        all.retain(|c| c.id != id);
        self.write(&all)
    }

    /// Write to a temporary file and rename it over the real one, so a crash
    /// halfway never leaves a half-written list behind.
    fn write(&self, all: &[ConnectionConfig]) -> AppResult<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        fs::write(
            &tmp,
            serde_json::to_string_pretty(all).map_err(|e| AppError::Invalid(e.to_string()))?,
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        }
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/storage/store.rs"]
mod tests;
