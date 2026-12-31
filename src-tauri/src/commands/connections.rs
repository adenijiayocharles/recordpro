use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::*;

const SAMPLE_ID: &str = "sample";

#[derive(Serialize)]
pub struct Opened {
    pub id: String,
    pub schema: Schema,
}

#[derive(Serialize)]
pub struct TestResult {
    pub version: String,
    pub millis: u128,
}

#[derive(Serialize)]
pub struct TunnelResult {
    /// For example `localhost:54012 → db.internal:5432`.
    pub description: String,
}

// ---- saved data sources ----

/// The data source as it was last saved, if it has been.
fn saved_as(state: &AppState, id: &str) -> AppResult<Option<ConnectionConfig>> {
    Ok(state.store.list()?.into_iter().find(|c| c.id == id))
}

#[tauri::command]
pub async fn list_connections(state: State<'_, AppState>) -> AppResult<Vec<ConnectionConfig>> {
    state.store.list()
}

#[tauri::command]
pub async fn secret_status(id: String, state: State<'_, AppState>) -> AppResult<SecretStatus> {
    let store = state.secrets.clone();
    blocking(move || secrets::status(store.as_ref(), &id)).await
}

/// Save a data source and its secrets. A blank `id` means a new data source.
/// Returns the saved config, with its id.
#[tauri::command]
pub async fn save_connection(
    mut config: ConnectionConfig,
    secrets: Secrets,
    state: State<'_, AppState>,
) -> AppResult<ConnectionConfig> {
    config.validate().map_err(AppError::Invalid)?;
    if config.id.trim().is_empty() {
        config.id = uuid::Uuid::new_v4().to_string();
    }
    let store = state.secrets.clone();
    let saved = saved_as(&state, &config.id)?;
    let new = config.clone();
    let connections = state.store.clone();
    blocking(move || {
        secrets::check_password_stays(store.as_ref(), saved.as_ref(), &new, &secrets)?;
        secrets::check_ssh_secret_stays(store.as_ref(), saved.as_ref(), &new, &secrets)?;
        let id = new.id.clone();
        crate::mcp::grant::revoke(store.as_ref(), saved.as_ref(), &new)?;
        secrets::save_with(store.as_ref(), &id, &secrets, || {
            connections.upsert(new.clone())
        })?;
        crate::mcp::grant::update(store.as_ref(), &new)
    })
    .await?;
    Ok(config)
}

/// Save a SQLite file as a data source, named after the file.
#[tauri::command]
pub async fn add_sqlite_file(
    path: String,
    state: State<'_, AppState>,
) -> AppResult<ConnectionConfig> {
    let name = std::path::Path::new(&path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    let config = ConnectionConfig::sqlite(uuid::Uuid::new_v4().to_string(), name, path);
    config.validate().map_err(AppError::Invalid)?;
    state.store.upsert(config.clone())?;
    Ok(config)
}

#[tauri::command]
pub async fn remove_connection(id: String, state: State<'_, AppState>) -> AppResult<()> {
    state.conns.remove(&id).await;
    let store = state.secrets.clone();
    let account = id.clone();
    blocking(move || secrets::remove_all(store.as_ref(), &account)).await?;
    state.store.remove(&id)
}

// ---- trying settings out ----

#[tauri::command]
pub async fn test_connection(
    config: ConnectionConfig,
    secrets: Secrets,
    state: State<'_, AppState>,
) -> AppResult<TestResult> {
    let (password, ssh) = {
        let store = state.secrets.clone();
        let saved = saved_as(&state, &config.id)?;
        let (new, given) = (config.clone(), secrets);
        blocking(move || {
            secrets::check_password_stays(store.as_ref(), saved.as_ref(), &new, &given)?;
            secrets::check_ssh_secret_stays(store.as_ref(), saved.as_ref(), &new, &given)?;
            secrets::resolve(store.as_ref(), &new.id, &given)
        })
        .await?
    };
    let outcome = state::test(
        &config,
        secrets::exposed(&password),
        secrets::exposed(&ssh),
        &state.dir,
    )
    .await
    .inspect_err(|e| state.log.connection_failed("test", config.driver, e))?;
    Ok(TestResult {
        version: outcome.version,
        millis: outcome.millis,
    })
}

/// Open the SSH tunnel alone, report where it goes, and close it again.
#[tauri::command]
pub async fn test_tunnel(
    config: ConnectionConfig,
    secrets: Secrets,
    state: State<'_, AppState>,
) -> AppResult<TunnelResult> {
    if !config.ssh.enabled {
        return Err(AppError::Invalid("Turn on the SSH tunnel first".into()));
    }
    if config.host.trim().is_empty() || config.port == 0 {
        return Err(AppError::Invalid(
            "Fill in the host and port on the General tab first".into(),
        ));
    }
    let (_, ssh) = {
        let store = state.secrets.clone();
        let saved = saved_as(&state, &config.id)?;
        let (new, given) = (config.clone(), secrets);
        blocking(move || {
            secrets::check_ssh_secret_stays(store.as_ref(), saved.as_ref(), &new, &given)?;
            secrets::resolve(store.as_ref(), &new.id, &given)
        })
        .await?
    };
    let t = tunnel::open(
        &config.ssh,
        &config.host,
        config.port,
        secrets::exposed(&ssh),
        &state.dir,
        config.advanced.connect_timeout_secs.max(1),
    )
    .await?;
    Ok(TunnelResult {
        description: format!(
            "localhost:{} → {}:{}",
            t.local_port, config.host, config.port
        ),
    })
}

// ---- connected data sources ----

#[tauri::command]
pub async fn connect(id: String, state: State<'_, AppState>) -> AppResult<Opened> {
    let config = state.store.get(&id)?;
    connect_saved(&config, &state)
        .await
        .inspect_err(|e| state.log.connection_failed("connect", config.driver, e))
}

/// Note an error the window caught, by kind and place only.
#[tauri::command]
pub async fn log_screen_error(
    source: String,
    name: String,
    place: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    state.log.screen_failed(&source, &name, &place);
    Ok(())
}

async fn connect_saved(config: &ConnectionConfig, state: &AppState) -> AppResult<Opened> {
    let id = config.id.clone();
    let (password, ssh) = {
        let store = state.secrets.clone();
        let account = id.clone();
        blocking(move || secrets::resolve(store.as_ref(), &account, &Secrets::default())).await?
    };
    let conn = state::open(
        config,
        secrets::exposed(&password),
        secrets::exposed(&ssh),
        &state.dir,
    )
    .await?;
    let schema = match conn.db.schema().await {
        Ok(schema) => schema,
        Err(e) => {
            conn.db.close().await;
            return Err(e);
        }
    };
    state.conns.insert(id.clone(), conn).await;
    Ok(Opened { id, schema })
}

#[tauri::command]
pub async fn open_sample(state: State<'_, AppState>) -> AppResult<Opened> {
    let config = ConnectionConfig::sqlite(SAMPLE_ID.into(), "sample".into(), String::new());
    let conn = OpenConn::new(Db::Sqlite(sample::open().await?), config);
    let schema = conn.db.schema().await?;
    state.conns.insert(SAMPLE_ID.into(), conn).await;
    Ok(Opened {
        id: SAMPLE_ID.into(),
        schema,
    })
}

#[tauri::command]
pub async fn disconnect(id: String, state: State<'_, AppState>) -> AppResult<()> {
    state.conns.remove(&id).await;
    Ok(())
}

#[tauri::command]
pub async fn get_schema(id: String, state: State<'_, AppState>) -> AppResult<Schema> {
    state.conns.get(&id).await?.db.schema().await
}

// Tauri passes each argument by name, so the command cannot take a struct instead.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn table_page(
    id: String,
    schema: String,
    table: String,
    sort: Option<Sort>,
    offset: i64,
    limit: i64,
    known_total: Option<i64>,
    filter: Option<String>,
    job: String,
    state: State<'_, AppState>,
) -> AppResult<Page> {
    let stop = Arc::new(AtomicBool::new(false));
    let _running = state.exports.start(job, stop.clone());
    state
        .conns
        .get(&id)
        .await?
        .page_watched(
            &schema,
            &table,
            sort.as_ref(),
            offset,
            limit,
            known_total,
            filter.as_deref(),
            Some(&stop),
        )
        .await
}

/// Rows in a table, or matching `filter`, asked for apart from the page so that
/// a big table's rows do not wait for it. It runs as a page does, with the same
/// read-only protection for the filter, and `cancel_page` stops it.
#[tauri::command]
pub async fn table_count(
    id: String,
    schema: String,
    table: String,
    filter: Option<String>,
    job: String,
    state: State<'_, AppState>,
) -> AppResult<i64> {
    let stop = Arc::new(AtomicBool::new(false));
    let _running = state.exports.start(job, stop.clone());
    let page = state
        .conns
        .get(&id)
        .await?
        .page_watched(
            &schema,
            &table,
            None,
            0,
            1,
            None,
            filter.as_deref(),
            Some(&stop),
        )
        .await?;
    Ok(page.total)
}

/// Stop the table page `job` is loading.
#[tauri::command]
pub async fn cancel_page(job: String, state: State<'_, AppState>) -> AppResult<()> {
    state.exports.cancel(&job);
    Ok(())
}

/// Stop the tunnels and dump tools and remove unfinished files, before an
/// installer that ends the app without its usual exit.
#[tauri::command]
pub fn stop_leftovers() {
    crate::cleanup::LEFT.run();
}
