//! The saved data sources, as one JSON file in the app data folder. No secrets.

use std::fs;
use std::path::PathBuf;

use crate::connection::config::ConnectionConfig;
use crate::error::{AppError, AppResult};

pub struct ConnectionStore {
    path: PathBuf,
}

impl ConnectionStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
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
        let mut all = self.list()?;
        match all.iter_mut().find(|c| c.id == config.id) {
            Some(slot) => *slot = config,
            None => all.push(config),
        }
        self.write(&all)
    }

    pub fn remove(&self, id: &str) -> AppResult<()> {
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
mod tests {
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
}
