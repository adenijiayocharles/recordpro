//! Exporting a schema to a file.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tauri::State;
use tauri::ipc::Channel;

use crate::commands::blocking;
use crate::connection::config::{Driver, Secrets};
use crate::connection::state::{AppState, OpenConn};
use crate::error::AppResult;
use crate::storage::secrets;
use crate::transfer::schema_export::choose::{self, Access};
use crate::transfer::schema_export::output::{Output, Progress};
use crate::transfer::schema_export::{self, ExportInfo, ExportReport, ExportRequest};

#[tauri::command]
pub async fn schema_export_info(
    id: String,
    schema: String,
    tools_dir: String,
    state: State<'_, AppState>,
) -> AppResult<ExportInfo> {
    let conn = state.conns.get(&id).await?;
    let mut info = schema_export::info(&conn.db, &schema).await?;
    let password = password(&state, &id, &conn).await?;
    let access = access(&conn, secrets::exposed(&password), &tools_dir);
    if let Some((tool, not_included)) = choose::offer(&conn.db, &access, &schema).await? {
        info.tool = Some(tool);
        info.tool_not_included = not_included;
    }
    Ok(info)
}

/// The saved password, for a tool that connects by itself.
async fn password(
    state: &AppState,
    id: &str,
    conn: &OpenConn,
) -> AppResult<Option<secrets::Secret>> {
    if !matches!(conn.config.driver, Driver::Postgres | Driver::Mysql) {
        return Ok(None);
    }
    let store = state.secrets.clone();
    let account = id.to_string();
    let (password, _) =
        blocking(move || secrets::resolve(store.as_ref(), &account, &Secrets::default())).await?;
    Ok(password)
}

fn access<'a>(conn: &'a OpenConn, password: Option<&'a str>, tools_dir: &'a str) -> Access<'a> {
    Access {
        config: &conn.config,
        password,
        tunnel_port: conn.tunnel_port(),
        tools_dir: Some(tools_dir).filter(|d| !d.is_empty()).map(Path::new),
    }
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
#[allow(clippy::too_many_arguments)]
pub async fn schema_export(
    id: String,
    job: String,
    request: ExportRequest,
    path: String,
    overwrite: bool,
    tools_dir: String,
    on_progress: Channel<Progress>,
    state: State<'_, AppState>,
) -> AppResult<ExportReport> {
    let conn = state.conns.get(&id).await?;
    let cancel = Arc::new(AtomicBool::new(false));
    let _running = state.exports.start(job, cancel.clone());
    // A closed dialog is not a reason to stop writing, so a failed send is ignored.
    let mut out = Output::create(
        &path,
        overwrite,
        cancel,
        Box::new(move |p| {
            let _ = on_progress.send(p);
        }),
    )?;
    let password = password(&state, &id, &conn).await?;
    let access = access(&conn, secrets::exposed(&password), &tools_dir);
    let exporter = choose::run(&conn.db, &access, &request, &mut out).await?;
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
