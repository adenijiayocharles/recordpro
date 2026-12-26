//! INSERT statements from literals the server made.

use crate::error::AppResult;
use crate::transfer::schema_export::output::Output;

/// A statement is closed once it reaches this size, so loading it stays within
/// what servers accept in one packet.
pub const BATCH_BYTES: usize = 512 * 1024;

pub struct Inserts {
    prefix: String,
    buffer: String,
}

impl Inserts {
    /// `prefix` is everything before the first row, up to and including `VALUES `.
    pub fn new(prefix: String) -> Self {
        Self {
            prefix,
            buffer: String::new(),
        }
    }

    pub fn row(&mut self, literals: &[String], out: &mut Output) -> AppResult<()> {
        out.check_cancelled()?;
        let row = format!("({})", literals.join(", "));
        if !self.buffer.is_empty() && self.buffer.len() + row.len() > BATCH_BYTES {
            self.flush(out)?;
        }
        if self.buffer.is_empty() {
            self.buffer.push_str(&self.prefix);
        } else {
            self.buffer.push_str(",\n  ");
        }
        self.buffer.push_str(&row);
        if self.buffer.len() >= BATCH_BYTES {
            self.flush(out)?;
        }
        Ok(())
    }

    /// Write whatever is waiting.
    pub fn flush(&mut self, out: &mut Output) -> AppResult<()> {
        if !self.buffer.is_empty() {
            self.buffer.push_str(";\n");
            out.write(&self.buffer)?;
            self.buffer.clear();
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/transfer/schema_export/data.rs"]
mod tests;
