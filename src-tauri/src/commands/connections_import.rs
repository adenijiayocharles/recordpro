use super::*;
use crate::transfer::connections_import::{self as imp, Candidate, Tool};

/// What one file held, ready to show in the import dialog.
#[derive(Serialize)]
pub struct Found {
    pub tool: Tool,
    pub path: String,
    pub items: Vec<Candidate>,
    pub skipped: usize,
    /// Set when the file could not be read; `items` is then empty.
    pub error: Option<String>,
}

fn home() -> AppResult<std::path::PathBuf> {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| AppError::Invalid("The home folder is unknown".into()))
}

async fn read(tool: Option<Tool>, path: std::path::PathBuf, state: &AppState) -> AppResult<Found> {
    let saved = state.store.list()?;
    let (tool, mut parsed, error) = match imp::load(&path).await {
        Ok((t, p)) => (t, p, None),
        Err(e) => match tool {
            Some(t) => (t, Default::default(), Some(e.to_string())),
            None => return Err(e),
        },
    };
    imp::mark_existing(&mut parsed.items, &saved);
    Ok(Found {
        tool,
        path: path.to_string_lossy().into_owned(),
        items: parsed.items,
        skipped: parsed.skipped,
        error,
    })
}

/// Looks for other tools' connection files in their usual places.
#[tauri::command]
pub async fn import_scan(state: State<'_, AppState>) -> AppResult<Vec<Found>> {
    let home = home()?;
    let files = blocking(move || Ok(imp::well_known(&home))).await?;
    let mut out = Vec::new();
    for (tool, path) in files {
        out.push(read(Some(tool), path, &state).await?);
    }
    Ok(out)
}

/// Reads a file the user chose.
#[tauri::command]
pub async fn import_read_file(path: String, state: State<'_, AppState>) -> AppResult<Found> {
    let path = std::path::PathBuf::from(path);
    if !path.is_absolute() {
        return Err(AppError::Invalid(
            "Choose a file from the file picker".into(),
        ));
    }
    read(None, path, &state).await
}

/// Saves the chosen connections as new data sources. No password is stored: each
/// asks for one the first time it connects. A source that cannot be saved is
/// left out and named in the error.
#[tauri::command]
pub async fn import_connections(
    items: Vec<Candidate>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ConnectionConfig>> {
    let configs: Vec<ConnectionConfig> = items
        .iter()
        .map(|c| imp::to_config(c, uuid::Uuid::new_v4().to_string()))
        .collect();
    for c in &configs {
        imp::importable(c).map_err(|e| AppError::Invalid(format!("{}: {e}", c.name)))?;
    }
    for c in &configs {
        state.store.upsert(c.clone())?;
    }
    Ok(configs)
}
