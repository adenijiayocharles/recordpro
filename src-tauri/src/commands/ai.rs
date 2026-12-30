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
        paths::set_stopped(&self.dir, stopped)?;
        if stopped {
            self.broker.refuse_all();
            for (source, job) in self.broker.running() {
                self.cancel_job(&source, &job).await;
            }
        }
        Ok(())
    }

    async fn cancel_job(&self, source: &str, job: &str) {
        if let Some(service) = self.service.get() {
            service.cancel(source, job).await;
        }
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
    if let Some((source, job)) = hub
        .broker
        .running()
        .into_iter()
        .find(|(_, j)| *j == request)
    {
        hub.cancel_job(&source, &job).await;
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
    std::env::current_exe()
        .map(|p| p.display().to_string())
        .map_err(|e| AppError::Invalid(format!("Could not find the program: {e}")))
}

#[cfg(test)]
#[path = "../../tests/unit/commands/ai.rs"]
mod tests;
