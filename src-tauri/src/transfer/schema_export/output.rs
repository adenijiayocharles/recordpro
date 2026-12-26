//! The file an export writes, with progress and cancelling. A cancelled or
//! failed export leaves nothing behind, because the sink is only moved into
//! place by `finish`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::transfer::export::FileSink;

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub bytes: u64,
    pub object: String,
}

/// How often progress is reported while one object is being written.
const EVERY: u64 = 256 * 1024;

pub struct Output {
    sink: FileSink,
    cancel: Arc<AtomicBool>,
    on_progress: Box<dyn FnMut(Progress) + Send>,
    object: String,
    reported: u64,
}

impl Output {
    pub fn create(
        path: &str,
        overwrite: bool,
        cancel: Arc<AtomicBool>,
        on_progress: Box<dyn FnMut(Progress) + Send>,
    ) -> AppResult<Self> {
        Ok(Self {
            sink: FileSink::create(path, overwrite)?,
            cancel,
            on_progress,
            object: String::new(),
            reported: 0,
        })
    }

    /// Name what is being written now.
    pub fn object(&mut self, name: &str) {
        self.object = name.to_string();
        self.report();
    }

    fn report(&mut self) {
        self.reported = self.sink.bytes();
        (self.on_progress)(Progress {
            bytes: self.reported,
            object: self.object.clone(),
        });
    }

    /// Whether the user asked to stop. `write` checks it too.
    pub fn check_cancelled(&self) -> AppResult<()> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(AppError::Invalid("Export cancelled".into()));
        }
        Ok(())
    }

    pub fn write(&mut self, text: &str) -> AppResult<()> {
        self.check_cancelled()?;
        self.sink.write(text.as_bytes())?;
        if self.sink.bytes() - self.reported >= EVERY {
            self.report();
        }
        Ok(())
    }

    /// Move the finished file into place. Returns its path and size.
    pub fn finish(self) -> AppResult<(PathBuf, u64)> {
        self.check_cancelled()?;
        let bytes = self.sink.bytes();
        Ok((self.sink.finish()?, bytes))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/transfer/schema_export/output.rs"]
mod tests;
