//! What must not outlive the app.
//!
//! Tauri ends the process without dropping anything, so a child process or a
//! temporary file that relies on `Drop` is left behind on quit. Each is listed
//! here while it lives, and `run` deals with what is listed. A crash or a force
//! quit runs nothing.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub enum Left {
    Process(u32),
    /// A file or a folder.
    Path(PathBuf),
}

pub struct Registry {
    next: AtomicU64,
    listed: Mutex<Vec<(u64, Left)>>,
}

/// Takes its entry off the list when dropped. Drop it as soon as the process
/// has been waited for: its number can then be given to another program.
pub struct Guard {
    registry: &'static Registry,
    id: u64,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.registry.listed().retain(|(id, _)| *id != self.id);
    }
}

impl Registry {
    pub const fn new() -> Self {
        Self {
            next: AtomicU64::new(0),
            listed: Mutex::new(Vec::new()),
        }
    }

    fn listed(&self) -> MutexGuard<'_, Vec<(u64, Left)>> {
        self.listed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add(&'static self, left: Left) -> Guard {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.listed().push((id, left));
        Guard { registry: self, id }
    }

    #[cfg(test)]
    pub fn holds_process(&self, pid: u32) -> bool {
        self.listed()
            .iter()
            .any(|(_, left)| matches!(left, Left::Process(p) if *p == pid))
    }

    /// Stop the processes first, so that none is still writing, then remove the files.
    pub fn run(&self) {
        let listed = self.listed();
        for (_, left) in listed.iter() {
            if let Left::Process(pid) = left {
                // The app is closing: there is nowhere to report a failure to.
                let _ = Command::new("kill")
                    .args(["-KILL", &pid.to_string()])
                    .status();
            }
        }
        for (_, left) in listed.iter() {
            if let Left::Path(path) = left {
                let _ = std::fs::remove_dir_all(path).or_else(|_| std::fs::remove_file(path));
            }
        }
    }
}

pub static LEFT: Registry = Registry::new();

/// List a child process, by the id it was started with.
pub fn process(pid: Option<u32>) -> Option<Guard> {
    pid.map(|pid| LEFT.add(Left::Process(pid)))
}

#[cfg(test)]
#[path = "../tests/unit/cleanup.rs"]
mod tests;
