//! Where the app keeps its data, for a process that has no window to ask.

use std::path::{Path, PathBuf};

/// The identifier in `tauri.conf.json`, which names the folder (tested).
const IDENTIFIER: &str = "com.recordpro.app";

/// While this file is in the data folder, no assistant gets anything.
pub const STOP_FILE: &str = "ai-access-off";

/// The folder the window uses: the same one Tauri's `app_data_dir` gives.
pub fn data_dir() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    // Asks the system when the variable is missing.
    let home = || crate::platform::home_dir().unwrap_or_default();
    let base = if cfg!(target_os = "macos") {
        home().join("Library/Application Support")
    } else if cfg!(windows) {
        var("APPDATA").unwrap_or_else(|| home().join("AppData/Roaming"))
    } else {
        var("XDG_DATA_HOME")
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home().join(".local/share"))
    };
    crate::data_dir(base.join(IDENTIFIER))
}

/// Whether the user has stopped all AI access.
pub fn stopped(dir: &Path) -> bool {
    dir.join(STOP_FILE).exists()
}

pub fn set_stopped(dir: &Path, stop: bool) -> std::io::Result<()> {
    let file = dir.join(STOP_FILE);
    if stop {
        return std::fs::write(file, "");
    }
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/paths.rs"]
mod tests;
