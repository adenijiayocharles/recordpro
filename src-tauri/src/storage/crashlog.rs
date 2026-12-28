//! A record of crashes. A release build aborts on a panic and says nothing, so
//! the place it happened is written to `crash.log` first.
//!
//! The panic's message is left out: it can quote a statement, a value or an
//! address from whatever was being worked on.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Past this the log starts again.
const MAX_BYTES: u64 = 64 * 1024;

/// `version` is the app's, which a release takes from its tag, not from Cargo.
pub fn install(path: PathBuf, version: String) {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        // There is nowhere left to report a failure to.
        let _ = record(&path, &version, place.as_deref().unwrap_or("unknown place"));
        usual(info);
    }));
}

fn record(path: &Path, version: &str, place: &str) -> std::io::Result<()> {
    append(path, version, &format!("crashed at {place}"))
}

/// Add a dated line to a log that only its owner can read, starting it again
/// once it is full.
pub(crate) fn append(path: &Path, version: &str, what: &str) -> std::io::Result<()> {
    let full = std::fs::metadata(path).is_ok_and(|m| m.len() >= MAX_BYTES);
    let mut options = std::fs::OpenOptions::new();
    options.create(true);
    if full {
        options.write(true).truncate(true);
    } else {
        options.append(true);
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    // Seconds since 1970, so that no date library is needed.
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    writeln!(options.open(path)?, "{at} RecordPro {version} {what}")
}

#[cfg(test)]
#[path = "../../tests/unit/storage/crashlog.rs"]
mod tests;
