//! Running a dump tool so that cancelling stops it.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

use crate::cleanup;
use crate::error::{AppError, AppResult};
use crate::transfer::schema_export::output::Output;

/// A tool to run with only the connection given to it, never whatever settings
/// with these prefixes the app itself was started with.
pub fn command(tool: &Path, prefixes: &[&str]) -> Command {
    let mut command = Command::new(tool);
    for (key, _) in std::env::vars_os() {
        if prefixes
            .iter()
            .any(|p| key.to_string_lossy().starts_with(p))
        {
            command.env_remove(key);
        }
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Cancelling drops the child, which must stop it.
        .kill_on_drop(true);
    crate::platform::no_window(command.as_std_mut());
    command
}

pub struct Running {
    name: &'static str,
    child: Child,
    errors: JoinHandle<String>,
    /// Stops the tool if the app quits while it runs.
    _listed: Option<cleanup::Guard>,
}

pub fn start(mut command: Command, name: &'static str) -> AppResult<Running> {
    let mut child = command
        .spawn()
        .map_err(|e| AppError::Invalid(format!("Could not start {name}: {e}")))?;
    let stderr = child.stderr.take();
    // Read as it runs: a full pipe would stall the tool.
    let errors = tokio::spawn(async move {
        let mut said = Vec::new();
        if let Some(mut pipe) = stderr {
            let _ = pipe.read_to_end(&mut said).await;
        }
        let said = String::from_utf8_lossy(&said).into_owned();
        let from = said.ceil_char_boundary(said.len().saturating_sub(2000));
        said[from..].trim().to_string()
    });
    let listed = cleanup::process(child.id());
    Ok(Running {
        _listed: listed,
        name,
        child,
        errors,
    })
}

const CHECK_EVERY: Duration = Duration::from_millis(100);

impl Running {
    /// Wait for the tool to end, stopping it if the export is cancelled.
    pub async fn finish(mut self, out: &Output) -> AppResult<()> {
        let status = loop {
            out.check_cancelled()?;
            if let Ok(status) = tokio::time::timeout(CHECK_EVERY, self.child.wait()).await {
                break status?;
            }
        };
        if status.success() {
            return Ok(());
        }
        let said = self.errors.await.unwrap_or_default();
        Err(AppError::Invalid(format!("{} failed: {said}", self.name)))
    }

    /// Everything the tool prints.
    pub async fn read(mut self, out: &Output) -> AppResult<String> {
        let stdout = self.child.stdout.take();
        let reading = tokio::spawn(async move {
            let mut text = Vec::new();
            if let Some(mut pipe) = stdout {
                pipe.read_to_end(&mut text).await?;
            }
            Ok::<_, std::io::Error>(text)
        });
        self.finish(out).await?;
        let text = reading
            .await
            .map_err(|e| AppError::Invalid(e.to_string()))??;
        Ok(String::from_utf8_lossy(&text).into_owned())
    }

    /// Put what the tool prints into the script, each line as `change` has it.
    pub async fn copy(
        mut self,
        out: &mut Output,
        mut change: impl FnMut(&str) -> String,
    ) -> AppResult<()> {
        let Some(stdout) = self.child.stdout.take() else {
            return Err(AppError::Invalid(format!("{} gave no output", self.name)));
        };
        let mut stdout = BufReader::new(stdout);
        let mut line = Vec::new();
        loop {
            out.check_cancelled()?;
            // What a timed-out read already took stays in `line`.
            let Ok(read) =
                tokio::time::timeout(CHECK_EVERY, stdout.read_until(b'\n', &mut line)).await
            else {
                continue;
            };
            read?;
            if line.is_empty() {
                break;
            }
            let text = std::str::from_utf8(&line).map_err(|_| {
                AppError::Invalid("The database holds text that is not UTF-8".into())
            })?;
            out.write(&change(text))?;
            line.clear();
        }
        self.finish(out).await
    }
}
