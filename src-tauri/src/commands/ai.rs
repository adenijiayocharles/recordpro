//! What the window sees of AI assistants: what waits, what they did, and the
//! switch that stops them.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use serde::Serialize;
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::mcp::approval::{Answer, Broker, Waiting};
use crate::mcp::paths;
use crate::mcp::service::{Activity, Service};

/// The app's side of AI access.
pub struct AiHub {
    dir: PathBuf,
    pub broker: Arc<Broker>,
    /// Set once the app is listening for assistants.
    pub service: OnceLock<Arc<Service>>,
}

#[derive(Debug, Serialize)]
pub struct AiState {
    pub stopped: bool,
    pub waiting: Vec<Waiting>,
    pub activity: Vec<Activity>,
}

impl AiHub {
    pub fn new(dir: PathBuf, broker: Arc<Broker>) -> Self {
        Self {
            dir,
            broker,
            service: OnceLock::new(),
        }
    }

    pub fn state(&self) -> AiState {
        AiState {
            stopped: paths::stopped(&self.dir),
            waiting: self.broker.waiting(),
            activity: self.broker.history(),
        }
    }

    pub async fn stop(&self, stopped: bool) -> AppResult<()> {
        let written = paths::set_stopped(&self.dir, stopped);
        // What is under way stops whether or not the choice could be kept.
        if stopped {
            self.broker.refuse_all();
            if let Some(service) = self.service.get() {
                service.cancel_all();
            }
        }
        self.broker.notify();
        written.map_err(|e| AppError::Invalid(format!("The choice could not be saved: {e}")))
    }
}

#[tauri::command]
pub async fn ai_state(hub: State<'_, AiHub>) -> AppResult<AiState> {
    Ok(hub.state())
}

#[tauri::command]
pub async fn ai_decide(request: String, answer: Answer, hub: State<'_, AiHub>) -> AppResult<()> {
    hub.broker.decide(&request, answer);
    Ok(())
}

/// Stop a query an assistant is running.
#[tauri::command]
pub async fn ai_cancel(request: String, hub: State<'_, AiHub>) -> AppResult<()> {
    if let Some(service) = hub.service.get() {
        service.cancel(&request);
    }
    Ok(())
}

#[tauri::command]
pub async fn ai_stop(stopped: bool, hub: State<'_, AiHub>) -> AppResult<()> {
    hub.stop(stopped).await
}

/// The path of this program, for the line that adds it to an assistant.
#[tauri::command]
pub async fn ai_command() -> AppResult<String> {
    let exe = std::env::current_exe()
        .map_err(|e| AppError::Invalid(format!("Could not find the program: {e}")))?;
    lasting(&exe)
}

/// macOS runs a downloaded app that was never moved from a temporary copy,
/// whose path is gone once the app quits.
fn lasting(exe: &std::path::Path) -> AppResult<String> {
    let path = exe.display().to_string();
    if path.contains("/AppTranslocation/") {
        return Err(AppError::Invalid(
            "Move RecordPro to your Applications folder and open it again to get the setup line. macOS is running it from a temporary copy.".into(),
        ));
    }
    Ok(path)
}

#[cfg(test)]
#[path = "../../tests/unit/commands/ai.rs"]
mod tests;
