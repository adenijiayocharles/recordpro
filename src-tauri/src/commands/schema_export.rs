//! Exporting a schema to a file.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tauri::State;
use tauri::ipc::Channel;

use crate::connection::state::AppState;
use crate::error::AppResult;
use crate::transfer::schema_export::output::{Output, Progress};
use crate::transfer::schema_export::{self, ExportInfo, ExportReport, ExportRequest};

#[tauri::command]
pub async fn schema_export_info(
    id: String,
    schema: String,
    state: State<'_, AppState>,
) -> AppResult<ExportInfo> {
    let conn = state.conns.get(&id).await?;
    schema_export::info(&conn.db, &schema).await
}

const PREVIEW_LIMIT: usize = 2 * 1024 * 1024;

#[tauri::command]
pub async fn schema_preview(
    id: String,
    request: ExportRequest,
    state: State<'_, AppState>,
) -> AppResult<String> {
    let conn = state.conns.get(&id).await?;
    schema_export::preview(&conn.db, request, PREVIEW_LIMIT).await
}

/// Write the schema to `path`. `job` names the run so `cancel_export` can stop it.
#[tauri::command]
pub async fn schema_export(
    id: String,
    job: String,
    request: ExportRequest,
    path: String,
    overwrite: bool,
    on_progress: Channel<Progress>,
    state: State<'_, AppState>,
) -> AppResult<ExportReport> {
    let conn = state.conns.get(&id).await?;
    let cancel = Arc::new(AtomicBool::new(false));
    let _running = state.exports.start(job, cancel.clone());
    // A closed dialog is not a reason to stop writing, so a failed send is ignored.
    let mut out = Output::create(&path, overwrite, cancel, Box::new(move |p| {
        let _ = on_progress.send(p);
    }))?;
    let exporter = schema_export::export(&conn.db, &request, &mut out).await?;
    let (written, bytes) = out.finish()?;
    Ok(ExportReport {
        path: written.display().to_string(),
        bytes,
        exporter,
    })
}

#[tauri::command]
pub async fn cancel_export(job: String, state: State<'_, AppState>) -> AppResult<()> {
    state.exports.cancel(&job);
    Ok(())
}
