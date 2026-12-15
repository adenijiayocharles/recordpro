use std::time::Duration;

use crate::db::change::{self, ApplyReport, Change, Planned};
use crate::db::detail::{DdlOptions, ForeignKey, Plan, TableDetail};
use crate::db::edit::{self, RowEdit};
use crate::export::{self, ExportOptions, Exporter};
use crate::import::{self, ColumnMapping, Guess, ImportOptions};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::config::{ConnectionConfig, Driver, SecretStatus, Secrets};
use crate::db::{Db, Page, QueryError, QueryRun, Schema, Sort, sample};
use crate::error::{AppError, AppResult};
use crate::history::{HistoryEntry, NewEntry};
use crate::state::{self, AppState, OpenConn};
use crate::{secrets, tunnel};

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

#[tauri::command]
pub async fn list_connections(state: State<'_, AppState>) -> AppResult<Vec<ConnectionConfig>> {
    state.store.list()
}

#[tauri::command]
pub async fn secret_status(id: String, state: State<'_, AppState>) -> AppResult<SecretStatus> {
    secrets::status(state.secrets.as_ref(), &id)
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
    secrets::save(state.secrets.as_ref(), &config.id, &secrets)?;
    state.store.upsert(config.clone())?;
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
    secrets::remove_all(state.secrets.as_ref(), &id)?;
    state.store.remove(&id)
}

// ---- trying settings out ----

#[tauri::command]
pub async fn test_connection(
    config: ConnectionConfig,
    secrets: Secrets,
    state: State<'_, AppState>,
) -> AppResult<TestResult> {
    let (password, ssh) = secrets::resolve(state.secrets.as_ref(), &config.id, &secrets)?;
    let outcome = state::test(&config, password.as_deref(), ssh.as_deref(), &state.dir).await?;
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
    let (_, ssh) = secrets::resolve(state.secrets.as_ref(), &config.id, &secrets)?;
    let t = tunnel::open(
        &config.ssh,
        &config.host,
        config.port,
        ssh.as_deref(),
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
    let (password, ssh) = secrets::resolve(state.secrets.as_ref(), &id, &Secrets::default())?;
    let conn = state::open(&config, password.as_deref(), ssh.as_deref(), &state.dir).await?;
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

#[tauri::command]
pub async fn table_page(
    id: String,
    schema: String,
    table: String,
    sort: Option<Sort>,
    offset: i64,
    limit: i64,
    state: State<'_, AppState>,
) -> AppResult<Page> {
    state
        .conns
        .get(&id)
        .await?
        .db
        .page(&schema, &table, sort.as_ref(), offset, limit)
        .await
}

// ---- schema tools (read-only) ----

#[tauri::command]
pub async fn table_detail(
    id: String,
    schema: String,
    table: String,
    state: State<'_, AppState>,
) -> AppResult<TableDetail> {
    state
        .conns
        .get(&id)
        .await?
        .db
        .table_detail(&schema, &table)
        .await
}

#[tauri::command]
pub async fn table_ddl(
    id: String,
    schema: String,
    table: String,
    options: Option<DdlOptions>,
    state: State<'_, AppState>,
) -> AppResult<String> {
    state
        .conns
        .get(&id)
        .await?
        .db
        .table_ddl(&schema, &table, options.unwrap_or_default())
        .await
}

#[tauri::command]
pub async fn schema_relations(
    id: String,
    schema: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<ForeignKey>> {
    state.conns.get(&id).await?.db.relations(&schema).await
}

#[tauri::command]
pub async fn explain_query(
    id: String,
    sql: String,
    analyze: bool,
    state: State<'_, AppState>,
) -> AppResult<Plan> {
    state.conns.get(&id).await?.db.explain(&sql, analyze).await
}

/// The SQL for pending structure changes, written and checked by the backend.
#[tauri::command]
pub async fn preview_changes(
    id: String,
    schema: String,
    table: String,
    changes: Vec<Change>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Planned>> {
    let conn = state.conns.get(&id).await?;
    plan_changes(&conn, &schema, &table, &changes).await
}

/// Look up what the changes depend on (the table, and tables a new foreign key
/// points at), then plan.
async fn plan_changes(
    conn: &crate::state::OpenConn,
    schema: &str,
    table: &str,
    changes: &[Change],
) -> AppResult<Vec<Planned>> {
    let existing = conn.db.table_detail(schema, table).await?;
    let driver = conn.config.driver;
    let mut refs = change::RefColumns::new();
    for (s, t) in change::referenced_tables(driver, schema, changes) {
        if t == table && s == schema {
            continue;
        }
        // A missing table is reported by the planner, so a failed lookup is not fatal here.
        if let Ok(d) = conn.db.table_detail(&s, &t).await {
            refs.insert(
                change::ref_key(driver, Some(&s), schema, &t),
                d.columns.into_iter().map(|c| c.name).collect(),
            );
        }
    }
    change::plan(driver, schema, table, &existing, changes, &refs)
}

/// Runs pending structure changes. The statements are written again here from
/// the structured changes; no SQL text from the front end is executed.
#[tauri::command]
pub async fn apply_changes(
    id: String,
    schema: String,
    table: String,
    changes: Vec<Change>,
    one_transaction: bool,
    confirm_destructive: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let planned = plan_changes(&conn, &schema, &table, &changes).await?;
    if planned.is_empty() {
        return Err(AppError::Invalid("There is nothing to apply".into()));
    }
    if planned.iter().any(|p| p.destructive) && !confirm_destructive {
        return Err(AppError::Invalid(
            "These changes drop or rename something, or convert data, and need to be confirmed first".into(),
        ));
    }
    conn.db.apply_planned(&planned, one_transaction).await
}

/// The SQL for pending row edits.
#[tauri::command]
pub async fn preview_edits(
    id: String,
    schema: String,
    table: String,
    edits: Vec<RowEdit>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Planned>> {
    let conn = state.conns.get(&id).await?;
    let existing = conn.db.table_detail(&schema, &table).await?;
    edit::plan_edits(conn.config.driver, &schema, &table, &existing, &edits)
}

/// Runs pending row edits, written again here from the structured edits.
#[tauri::command]
pub async fn apply_edits(
    id: String,
    schema: String,
    table: String,
    edits: Vec<RowEdit>,
    one_transaction: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let existing = conn.db.table_detail(&schema, &table).await?;
    let planned = edit::plan_edits(conn.config.driver, &schema, &table, &existing, &edits)?;
    if planned.is_empty() {
        return Err(AppError::Invalid("There is nothing to apply".into()));
    }
    conn.db.apply_planned(&planned, one_transaction).await
}

/// The row each update or delete would touch, as it is now ("show affected rows first").
#[derive(serde::Serialize)]
pub struct CurrentRow {
    pub columns: Vec<String>,
    pub row: Option<Vec<serde_json::Value>>,
}

#[tauri::command]
pub async fn edit_current_rows(
    id: String,
    schema: String,
    table: String,
    edits: Vec<RowEdit>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Option<CurrentRow>>> {
    let conn = state.conns.get(&id).await?;
    let existing = conn.db.table_detail(&schema, &table).await?;
    let queries =
        edit::current_row_queries(conn.config.driver, &schema, &table, &existing, &edits)?;
    let mut out = Vec::new();
    for q in queries {
        out.push(match q {
            None => None,
            Some(sql) => match conn.db.run(&sql, 2).await {
                QueryRun::Ok { result } => Some(CurrentRow {
                    columns: result.columns.into_iter().map(|c| c.name).collect(),
                    row: result.rows.into_iter().next(),
                }),
                QueryRun::Error { error } => return Err(AppError::Invalid(error.message)),
            },
        });
    }
    Ok(out)
}

// ---- the SQL editor ----

#[tauri::command]
pub async fn run_query(
    id: String,
    sql: String,
    console: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<QueryRun> {
    let conn = state.conns.get(&id).await?;
    if sql.trim().is_empty() {
        return Ok(QueryRun::Error {
            error: QueryError::plain("There is nothing to run"),
        });
    }

    let limit = Duration::from_secs(conn.config.advanced.query_timeout_secs.max(1));
    let started = std::time::Instant::now();
    let fetch_size = conn.config.advanced.fetch_size;
    // A console runs on its own pinned connection, so BEGIN and SET last between runs.
    let session = match &console {
        Some(c) => Some(state.conns.session(&id, c).await?),
        None => None,
    };
    let work = async {
        match &session {
            Some(s) => s.lock().await.run(&sql, fetch_size).await,
            None => conn.db.run(&sql, fetch_size).await,
        }
    };
    let run = match tokio::time::timeout(limit, work).await {
        Ok(run) => run,
        Err(_) => QueryRun::Error {
            error: QueryError::plain(format!(
                "The query was stopped after the {} s time limit",
                limit.as_secs()
            )),
        },
    };
    let elapsed = started.elapsed().as_millis() as u64;

    let database = match conn.config.driver {
        Driver::Sqlite => "main".to_string(),
        _ => conn.config.database.clone(),
    };
    let (ok, rows, message, ms) = match &run {
        QueryRun::Ok { result } => (
            true,
            Some(result.affected.unwrap_or(result.rows.len() as u64)),
            None,
            result.elapsed_ms,
        ),
        QueryRun::Error { error } => (false, None, Some(error.message.clone()), elapsed),
    };
    // A failure to write history must never hide the query's own result.
    let _ = state
        .history
        .add(NewEntry {
            connection: &conn.config.name,
            database: &database,
            sql: &sql,
            ok,
            duration_ms: ms,
            rows,
            message: message.as_deref(),
        })
        .await;
    Ok(run)
}

/// Close a console's pinned connection. Anything left open in it is rolled back.
#[tauri::command]
pub async fn end_session(id: String, console: String, state: State<'_, AppState>) -> AppResult<()> {
    state.conns.end_session(&id, &console).await;
    Ok(())
}

#[tauri::command]
pub async fn history_list(
    search: Option<String>,
    limit: i64,
    state: State<'_, AppState>,
) -> AppResult<Vec<HistoryEntry>> {
    state.history.list(search.as_deref(), limit).await
}

#[tauri::command]
pub async fn history_clear(state: State<'_, AppState>) -> AppResult<()> {
    state.history.clear().await
}

// ---- export ----

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Destination {
    File { path: String, overwrite: bool },
    Clipboard,
}

#[derive(Serialize)]
pub struct ExportOutcome {
    pub rows: u64,
    pub bytes: u64,
    /// Where the file went.
    pub path: Option<String>,
    /// The text, for the clipboard (the front end puts it there).
    pub text: Option<String>,
}

const MAX_EXPORT_BYTES: usize = 256 * 1024 * 1024;
const MAX_CLIPBOARD_BYTES: usize = 16 * 1024 * 1024;

fn deliver(
    text: String,
    rows: u64,
    options: &ExportOptions,
    to: &Destination,
) -> AppResult<ExportOutcome> {
    match to {
        Destination::File { path, overwrite } => {
            let bytes = export::encode(&text, options.encoding);
            let written = export::write_file(path, &bytes, *overwrite)?;
            Ok(ExportOutcome {
                rows,
                bytes: bytes.len() as u64,
                path: Some(written.display().to_string()),
                text: None,
            })
        }
        Destination::Clipboard => {
            if text.len() > MAX_CLIPBOARD_BYTES {
                return Err(AppError::Invalid(
                    "That is too much to copy. Save it to a file instead.".into(),
                ));
            }
            Ok(ExportOutcome {
                rows,
                bytes: text.len() as u64,
                path: None,
                text: Some(text),
            })
        }
    }
}

/// Export a whole table, read a page at a time.
#[tauri::command]
pub async fn export_table(
    id: String,
    schema: String,
    table: String,
    options: ExportOptions,
    to: Destination,
    state: State<'_, AppState>,
) -> AppResult<ExportOutcome> {
    let conn = state.conns.get(&id).await?;
    let detail = conn.db.table_detail(&schema, &table).await?;
    let columns: Vec<String> = detail.columns.iter().map(|c| c.name.clone()).collect();
    let driver = conn.config.driver;
    let mut exporter = Exporter::new(
        options.clone(),
        columns,
        driver,
        crate::db::change::qualified(driver, &schema, &table),
    )?;
    let mut text = exporter.begin();
    let (mut offset, mut count) = (0i64, 0u64);
    loop {
        let page = conn
            .db
            .page(&schema, &table, None, offset, crate::db::MAX_PAGE_SIZE)
            .await?;
        if page.rows.is_empty() {
            break;
        }
        count += page.rows.len() as u64;
        text.push_str(&exporter.rows(&page.rows));
        if text.len() > MAX_EXPORT_BYTES {
            return Err(AppError::Invalid(
                "The export is larger than 256 MB. Export part of the table from a query instead."
                    .into(),
            ));
        }
        offset += page.rows.len() as i64;
        if offset >= page.total {
            break;
        }
    }
    text.push_str(&exporter.end());
    deliver(text, count, &options, &to)
}

/// Export rows the front end already has, such as a query result.
#[tauri::command]
pub async fn export_rows(
    id: String,
    name: String,
    columns: Vec<String>,
    rows: Vec<Vec<serde_json::Value>>,
    options: ExportOptions,
    to: Destination,
    state: State<'_, AppState>,
) -> AppResult<ExportOutcome> {
    let driver = state.conns.get(&id).await?.config.driver;
    let mut exporter = Exporter::new(
        options.clone(),
        columns,
        driver,
        crate::db::change::q(driver, &name),
    )?;
    let mut text = exporter.begin();
    text.push_str(&exporter.rows(&rows));
    text.push_str(&exporter.end());
    deliver(text, rows.len() as u64, &options, &to)
}

/// What the first rows will look like, for the dialog's preview.
#[tauri::command]
pub async fn export_preview(
    id: String,
    name: String,
    columns: Vec<String>,
    rows: Vec<Vec<serde_json::Value>>,
    options: ExportOptions,
    state: State<'_, AppState>,
) -> AppResult<String> {
    let driver = state.conns.get(&id).await?.config.driver;
    let mut exporter = Exporter::new(options, columns, driver, name)?;
    let mut text = exporter.begin();
    text.push_str(&exporter.rows(&rows));
    text.push_str(&exporter.end());
    Ok(text)
}

/// Save text the user asked to save (a table's DDL, for one), to a path they chose.
#[tauri::command]
pub async fn save_text(path: String, text: String, overwrite: bool) -> AppResult<String> {
    Ok(export::write_file(&path, text.as_bytes(), overwrite)?
        .display()
        .to_string())
}

// ---- import ----

#[derive(Serialize)]
pub struct FileInfo {
    pub headers: Vec<String>,
    pub sample: Vec<Vec<String>>,
    pub total_rows: usize,
    pub delimiter: String,
    pub encoding: &'static str,
    /// One per column: what clean-up its first values seem to need.
    pub guesses: Vec<Guess>,
}

fn read_csv(path: &str, delimiter: Option<&str>) -> AppResult<import::Parsed> {
    let delimiter = match delimiter.filter(|d| !d.is_empty()) {
        None => None,
        Some("\\t") => Some('\t'),
        Some(d) => {
            let mut it = d.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => Some(c),
                _ => {
                    return Err(AppError::Invalid(
                        "The delimiter must be one character".into(),
                    ));
                }
            }
        }
    };
    let (text, encoding) = import::read_text(path)?;
    let mut parsed = import::parse(&text, delimiter)?;
    parsed.encoding = encoding;
    Ok(parsed)
}

/// Look at a file before importing it: its columns, a few rows, the delimiter.
#[tauri::command]
pub async fn import_inspect(path: String, delimiter: Option<String>) -> AppResult<FileInfo> {
    let parsed = read_csv(&path, delimiter.as_deref())?;
    let guesses = (0..parsed.headers.len())
        .map(|i| {
            let values: Vec<&str> = parsed
                .rows
                .iter()
                .take(50)
                .map(|r| r.get(i).map(String::as_str).unwrap_or(""))
                .collect();
            import::guess(&values)
        })
        .collect();
    Ok(FileInfo {
        sample: parsed.rows.iter().take(5).cloned().collect(),
        total_rows: parsed.rows.len(),
        delimiter: if parsed.delimiter == '\t' {
            "\\t".into()
        } else {
            parsed.delimiter.to_string()
        },
        encoding: parsed.encoding,
        headers: parsed.headers,
        guesses,
    })
}

#[derive(Serialize)]
pub struct ImportSample {
    pub rows: usize,
    /// The first few INSERT statements, as they will run.
    pub statements: Vec<Planned>,
    /// Rows that cannot be converted. The import is refused while there are any.
    pub problems: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
async fn plan_import(
    conn: &crate::state::OpenConn,
    schema: &str,
    table: &str,
    path: &str,
    delimiter: Option<&str>,
    mappings: &[ColumnMapping],
    options: &ImportOptions,
    only: Option<usize>,
) -> AppResult<(usize, Vec<Planned>, Vec<String>)> {
    if mappings.iter().all(|m| m.column.is_none()) {
        return Err(AppError::Invalid("Match at least one column".into()));
    }
    let parsed = read_csv(path, delimiter)?;
    let existing = conn.db.table_detail(schema, table).await?;
    let (mut edits, problems) = import::to_inserts(&parsed, mappings, options);
    let rows = parsed.rows.len();
    if let Some(n) = only {
        edits.truncate(n);
    }
    let planned = edit::plan_edits(conn.config.driver, schema, table, &existing, &edits)?;
    Ok((rows, planned, problems))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn import_sample(
    id: String,
    schema: String,
    table: String,
    path: String,
    delimiter: Option<String>,
    mappings: Vec<ColumnMapping>,
    options: ImportOptions,
    state: State<'_, AppState>,
) -> AppResult<ImportSample> {
    let conn = state.conns.get(&id).await?;
    let (rows, statements, problems) = plan_import(
        &conn,
        &schema,
        &table,
        &path,
        delimiter.as_deref(),
        &mappings,
        &options,
        Some(5),
    )
    .await?;
    Ok(ImportSample {
        rows,
        statements,
        problems,
    })
}

/// Insert the file's rows. Nothing is imported if any row cannot be converted.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn import_apply(
    id: String,
    schema: String,
    table: String,
    path: String,
    delimiter: Option<String>,
    mappings: Vec<ColumnMapping>,
    options: ImportOptions,
    one_transaction: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let (_, planned, problems) = plan_import(
        &conn,
        &schema,
        &table,
        &path,
        delimiter.as_deref(),
        &mappings,
        &options,
        None,
    )
    .await?;
    if !problems.is_empty() {
        return Err(AppError::Invalid(format!(
            "Nothing was imported. {}",
            problems.join(" ")
        )));
    }
    if planned.is_empty() {
        return Err(AppError::Invalid("The file has no rows to import".into()));
    }
    conn.db.apply_planned(&planned, one_transaction).await
}
