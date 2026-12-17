use std::time::Duration;

use crate::compare::{self, Diff, DiffKind, DiffRow, Script, Target};
use crate::db::change::{self, ApplyReport, Change, Planned};
use crate::db::detail::can_page;
use crate::db::detail::{DdlOptions, ForeignKey, Plan, TableDetail};
use crate::db::edit::{self, RowEdit};
use crate::db::mongo::{
    AggregateResult, ExportRequest, FindRequest, FindResult, IndexInfo, IndexRequest, Mongo,
};
use crate::db::redisdb::{ConsoleReply, KeyDetail, Redis, RedisEdit, ScanResult};
use crate::export::{self, ExportOptions, Exporter};
use crate::import::{self, ColumnMapping, Guess, ImportOptions};
use crate::mongo_export::{self, DocFormat};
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

/// Run work that waits on the disk, the Keychain or a lot of CPU off the async
/// threads, so a slow Keychain prompt or a large file cannot stall other commands.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| AppError::Invalid(format!("A background task failed: {e}")))?
}

// ---- saved data sources ----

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
    let account = config.id.clone();
    blocking(move || secrets::save(store.as_ref(), &account, &secrets)).await?;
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
        let (account, given) = (config.id.clone(), secrets);
        blocking(move || secrets::resolve(store.as_ref(), &account, &given)).await?
    };
    let outcome = state::test(
        &config,
        secrets::exposed(&password),
        secrets::exposed(&ssh),
        &state.dir,
    )
    .await?;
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
        let (account, given) = (config.id.clone(), secrets);
        blocking(move || secrets::resolve(store.as_ref(), &account, &given)).await?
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
    let (password, ssh) = {
        let store = state.secrets.clone();
        let account = id.clone();
        blocking(move || secrets::resolve(store.as_ref(), &account, &Secrets::default())).await?
    };
    let conn = state::open(
        &config,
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
    skip: Option<u64>,
    confirmed: Option<bool>,
    state: State<'_, AppState>,
) -> AppResult<QueryRun> {
    let conn = state.conns.get(&id).await?;
    if sql.trim().is_empty() {
        return Ok(QueryRun::Error {
            error: QueryError::plain("There is nothing to run"),
        });
    }

    // DROP, TRUNCATE and a DELETE or UPDATE with no WHERE wait for a yes. The
    // front end asks and sends the statement again with `confirmed`.
    if !confirmed.unwrap_or(false)
        && let Some(why) = crate::db::detail::destructive_reason(&sql)
    {
        return Ok(QueryRun::Error {
            error: QueryError {
                code: Some("needs_confirm".into()),
                ..QueryError::plain(why)
            },
        });
    }
    // The database's read-only setting can be undone from a console, so a
    // read-only source only runs plain reads, inside a read-only transaction.
    let read_only = conn.config.advanced.read_only
        && matches!(conn.config.driver, Driver::Postgres | Driver::Mysql);
    if read_only && let Some(why) = crate::db::detail::read_only_violation(&sql) {
        return Ok(QueryRun::Error {
            error: QueryError::plain(why),
        });
    }
    // Each statement runs inside a READ ONLY transaction that the app opens
    // and always rolls back. A statement cannot undo that (PostgreSQL and
    // MySQL both refuse READ WRITE inside it), whatever the earlier session
    // settings were, so the checks above are a second line, not the only one.
    let (begin, end) = match conn.config.driver {
        Driver::Postgres => ("BEGIN READ ONLY", "ROLLBACK"),
        _ => ("START TRANSACTION READ ONLY", "ROLLBACK"),
    };

    let skip = skip.unwrap_or(0);
    // A later page runs the statement again, which must never repeat a change.
    let pageable = can_page(&sql);
    if skip > 0 && !pageable {
        return Ok(QueryRun::Error {
            error: QueryError::plain("Only a plain SELECT can be paged through"),
        });
    }

    let limit = Duration::from_secs(conn.config.advanced.query_timeout_secs.max(1));
    let started = std::time::Instant::now();
    let fetch_size = conn.config.advanced.fetch_size;
    // A console runs on its own pinned connection, so BEGIN and SET last between
    // runs. A later page needs one too, so that rows can be skipped.
    let session = match &console {
        Some(c) => Some(state.conns.session(&id, c).await?),
        None if skip > 0 => {
            return Err(AppError::Invalid("Paging needs a console".into()));
        }
        None => None,
    };
    let work = async {
        match (&session, read_only) {
            (Some(s), true) => {
                let mut s = s.lock().await;
                let _ = s.run_from(end, 0, 1).await;
                // Fail closed: without the read-only transaction nothing runs.
                if let err @ QueryRun::Error { .. } = s.run_from(begin, 0, 1).await {
                    return err;
                }
                let run = s.run_from(&sql, skip, fetch_size).await;
                let _ = s.run_from(end, 0, 1).await;
                run
            }
            (Some(s), false) => s.lock().await.run_from(&sql, skip, fetch_size).await,
            (None, true) => match conn.db.open_session().await {
                Ok(mut s) => {
                    if let err @ QueryRun::Error { .. } = s.run_from(begin, 0, 1).await {
                        return err;
                    }
                    let run = s.run_from(&sql, 0, fetch_size).await;
                    let _ = s.run_from(end, 0, 1).await;
                    run
                }
                Err(e) => QueryRun::Error {
                    error: QueryError::plain(e.to_string()),
                },
            },
            (None, false) => conn.db.run(&sql, fetch_size).await,
        }
    };
    let mut run = match tokio::time::timeout(limit, work).await {
        Ok(run) => run,
        Err(_) => {
            // Dropping our side does not stop the statement on the server, so
            // ask the server to stop it, which also frees the connection.
            if let Some(c) = &console {
                let _ = state.conns.cancel(&id, c).await;
            }
            QueryRun::Error {
                error: QueryError::plain(format!(
                    "The query was stopped after the {} s time limit",
                    limit.as_secs()
                )),
            }
        }
    };
    let elapsed = started.elapsed().as_millis() as u64;
    if let QueryRun::Ok { result } = &mut run {
        result.pageable = pageable;
    }
    // Turning a page is not a new query, so it is not logged again, and a data
    // source can opt out of history altogether.
    if skip > 0 || !conn.config.advanced.record_history {
        return Ok(run);
    }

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

/// Stop the statement a console is running. The console stays open; the run
/// that was waiting comes back with the server's "cancelled" error.
#[tauri::command]
pub async fn cancel_query(
    id: String,
    console: String,
    state: State<'_, AppState>,
) -> AppResult<bool> {
    state.conns.cancel(&id, &console).await
}

/// Begin, commit or roll back a console's transaction (the "manual commit" mode).
#[tauri::command]
pub async fn console_txn(
    id: String,
    console: String,
    action: crate::db::TxnAction,
    isolation: Option<crate::db::Isolation>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let conn = state.conns.get(&id).await?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid(
            "A read-only data source runs each statement on its own, so there is nothing to commit"
                .into(),
        ));
    }
    let statements = crate::db::txn_statements(
        &conn.config.driver,
        action,
        isolation.unwrap_or(crate::db::Isolation::Default),
    );
    let session = state.conns.session(&id, &console).await?;
    let outcome = session.lock().await.txn(&statements).await;
    outcome.map_err(|e| AppError::Invalid(e.message))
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

/// Drop history older than `days` (the Settings choice).
#[tauri::command]
pub async fn history_keep(days: i64, state: State<'_, AppState>) -> AppResult<()> {
    state
        .history
        .purge_days(crate::history::now_ms(), days)
        .await?;
    Ok(())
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

/// Export a whole table. The rows stream from one ordered statement straight
/// into the file, a chunk at a time, so memory stays flat however big the table is.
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
    const CHUNK: usize = 1000;
    match &to {
        Destination::File { path, overwrite } => {
            // Checked before any row is read, so a bad path fails at once.
            let mut sink = export::FileSink::create(path, *overwrite)?;
            let enc = options.encoding;
            if enc == export::Encoding::Utf8Bom {
                sink.write(&export::UTF8_BOM)?;
            }
            sink.write(&export::encode_chunk(&exporter.begin(), enc))?;
            let rows = conn
                .db
                .stream_table(&schema, &table, CHUNK, &mut |rows| {
                    sink.write(&export::encode_chunk(&exporter.rows(rows), enc))
                })
                .await?;
            sink.write(&export::encode_chunk(&exporter.end(), enc))?;
            let bytes = sink.bytes();
            let written = sink.finish()?;
            Ok(ExportOutcome {
                rows,
                bytes,
                path: Some(written.display().to_string()),
                text: None,
            })
        }
        Destination::Clipboard => {
            let mut text = exporter.begin();
            let rows = conn
                .db
                .stream_table(&schema, &table, CHUNK, &mut |rows| {
                    text.push_str(&exporter.rows(rows));
                    if text.len() > MAX_CLIPBOARD_BYTES {
                        return Err(AppError::Invalid(
                            "That is too much to copy. Save it to a file instead.".into(),
                        ));
                    }
                    Ok(())
                })
                .await?;
            text.push_str(&exporter.end());
            Ok(ExportOutcome {
                rows,
                bytes: text.len() as u64,
                path: None,
                text: Some(text),
            })
        }
    }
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

/// Read and parse a CSV on a blocking thread: a 64 MB file is a lot of disk and CPU.
async fn read_csv(path: String, delimiter: Option<String>) -> AppResult<import::Parsed> {
    blocking(move || read_csv_now(&path, delimiter.as_deref())).await
}

fn read_csv_now(path: &str, delimiter: Option<&str>) -> AppResult<import::Parsed> {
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
    let parsed = read_csv(path, delimiter).await?;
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
    let parsed = read_csv(path.to_string(), delimiter.map(str::to_string)).await?;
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

// ---- data compare ----

const MAX_COMPARE_ROWS: usize = 100_000;
/// Differences sent to the front end; the counts and the scripts cover all of them.
const MAX_DIFF_ROWS: usize = 1000;

#[derive(Deserialize)]
pub struct Side {
    pub id: String,
    pub schema: String,
    pub table: String,
}

#[derive(Serialize)]
pub struct CompareResult {
    pub columns: Vec<String>,
    pub left_only_columns: Vec<String>,
    pub right_only_columns: Vec<String>,
    pub left_rows: usize,
    pub right_rows: usize,
    pub identical: usize,
    pub changed: usize,
    pub only_left: usize,
    pub only_right: usize,
    /// The first differences, changed rows first.
    pub rows: Vec<DiffRow>,
    pub shown: usize,
    /// Makes the right table match the left one.
    pub left_to_right: Script,
    /// Makes the left table match the right one.
    pub right_to_left: Script,
    pub elapsed_ms: u64,
}

async fn load_side(
    state: &AppState,
    side: &Side,
    key: &[String],
) -> AppResult<(Vec<String>, Vec<Vec<serde_json::Value>>, Driver)> {
    let conn = state.conns.get(&side.id).await?;
    let detail = conn.db.table_detail(&side.schema, &side.table).await?;
    let columns: Vec<String> = detail.columns.iter().map(|c| c.name.clone()).collect();
    // Sorted on the key so that paging neither skips nor repeats a row.
    let sort = key
        .first()
        .and_then(|k| columns.iter().find(|c| c.eq_ignore_ascii_case(k)))
        .map(|column| Sort {
            column: column.clone(),
            dir: crate::db::SortDir::Asc,
        });
    let mut rows = Vec::new();
    loop {
        let page = conn
            .db
            .page(
                &side.schema,
                &side.table,
                sort.as_ref(),
                rows.len() as i64,
                crate::db::MAX_PAGE_SIZE,
            )
            .await?;
        if page.rows.is_empty() {
            break;
        }
        rows.extend(page.rows);
        if rows.len() > MAX_COMPARE_ROWS {
            return Err(AppError::Invalid(format!(
                "{} has more than {MAX_COMPARE_ROWS} rows, which is too many to compare here",
                side.table
            )));
        }
        if rows.len() as i64 >= page.total {
            break;
        }
    }
    Ok((columns, rows, conn.config.driver))
}

/// Compare two tables, on one data source or two. Nothing is changed: the
/// sync scripts are text for the user to read and run themselves.
#[tauri::command]
pub async fn compare_tables(
    left: Side,
    right: Side,
    key: Vec<String>,
    left_name: String,
    right_name: String,
    state: State<'_, AppState>,
) -> AppResult<CompareResult> {
    let started = std::time::Instant::now();
    let (lc, lrows, ldriver) = load_side(&state, &left, &key).await?;
    let (rc, rrows, rdriver) = load_side(&state, &right, &key).await?;
    let diff: Diff = compare::compare(
        compare::Table {
            columns: &lc,
            rows: &lrows,
        },
        compare::Table {
            columns: &rc,
            rows: &rrows,
        },
        &key,
    )?;
    let count = |k: DiffKind| diff.rows.iter().filter(|r| r.kind == k).count();
    let (changed, only_left, only_right) = (
        count(DiffKind::Changed),
        count(DiffKind::OnlyLeft),
        count(DiffKind::OnlyRight),
    );
    let script = |driver: Driver, side: &Side, target: Target, label: String| {
        compare::sync_script(
            &diff,
            &key,
            driver,
            &compare::quoted_table(driver, &side.schema, &side.table),
            target,
            &label,
        )
    };
    let left_to_right = script(
        rdriver,
        &right,
        Target::Right,
        format!("Make {right_name} match {left_name}"),
    );
    let right_to_left = script(
        ldriver,
        &left,
        Target::Left,
        format!("Make {left_name} match {right_name}"),
    );
    let mut rows = diff.rows.clone();
    rows.sort_by_key(|r| match r.kind {
        DiffKind::Changed => 0,
        DiffKind::OnlyLeft => 1,
        DiffKind::OnlyRight => 2,
    });
    let shown = rows.len().min(MAX_DIFF_ROWS);
    rows.truncate(shown);
    Ok(CompareResult {
        columns: diff.columns,
        left_only_columns: diff.left_only_columns,
        right_only_columns: diff.right_only_columns,
        left_rows: lrows.len(),
        right_rows: rrows.len(),
        identical: diff.identical,
        changed,
        only_left,
        only_right,
        rows,
        shown,
        left_to_right,
        right_to_left,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// The Redis client behind a data source.
async fn redis(state: &State<'_, AppState>, id: &str) -> AppResult<std::sync::Arc<Redis>> {
    match &state.conns.get(id).await?.db {
        Db::Redis(r) => Ok(r.clone()),
        _ => Err(AppError::Invalid("This data source is not Redis".into())),
    }
}

/// One batch of keys from a Redis database (`db` is its number), found with `SCAN`.
#[tauri::command]
pub async fn redis_scan(
    id: String,
    db: i64,
    pattern: String,
    kind: Option<String>,
    cursor: String,
    state: State<'_, AppState>,
) -> AppResult<ScanResult> {
    redis(&state, &id)
        .await?
        .scan(db, &pattern, kind.as_deref(), &cursor, 200)
        .await
}

/// A key's type, expiry, size and a bounded part of its value.
#[tauri::command]
pub async fn redis_key(
    id: String,
    db: i64,
    key: String,
    offset: usize,
    state: State<'_, AppState>,
) -> AppResult<KeyDetail> {
    redis(&state, &id).await?.key(db, &key, offset).await
}

/// Change one entry of a key's value.
#[tauri::command]
pub async fn redis_edit(
    id: String,
    db: i64,
    key: String,
    edit: RedisEdit,
    state: State<'_, AppState>,
) -> AppResult<()> {
    redis(&state, &id).await?.edit(db, &key, &edit).await
}

/// Rename a key; refuses to replace one that exists.
#[tauri::command]
pub async fn redis_rename(
    id: String,
    db: i64,
    key: String,
    new_name: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    redis(&state, &id).await?.rename(db, &key, &new_name).await
}

/// Delete a key. The window asks first.
#[tauri::command]
pub async fn redis_delete(
    id: String,
    db: i64,
    key: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    redis(&state, &id).await?.delete(db, &key).await
}

/// Expire a key after `seconds`, or keep it for ever with `None`.
#[tauri::command]
pub async fn redis_ttl(
    id: String,
    db: i64,
    key: String,
    seconds: Option<u64>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    redis(&state, &id).await?.set_ttl(db, &key, seconds).await
}

/// Run a typed redis-cli line. A destructive one comes back with `confirm` set and does not run until sent again with `confirmed`.
#[tauri::command]
pub async fn redis_command(
    id: String,
    db: i64,
    line: String,
    confirmed: Option<bool>,
    state: State<'_, AppState>,
) -> AppResult<ConsoleReply> {
    redis(&state, &id)
        .await?
        .command(db, &line, confirmed.unwrap_or(false))
        .await
}

/// Memory the server reports using, for the status bar; `None` when it will not say.
#[tauri::command]
pub async fn redis_memory(id: String, state: State<'_, AppState>) -> AppResult<Option<String>> {
    Ok(redis(&state, &id).await?.used_memory().await)
}

/// The MongoDB client behind a data source.
async fn mongo(state: &State<'_, AppState>, id: &str) -> AppResult<Mongo> {
    match &state.conns.get(id).await?.db {
        Db::Mongo(m) => Ok(m.clone()),
        _ => Err(AppError::Invalid("This data source is not MongoDB".into())),
    }
}

/// One page of documents from a MongoDB collection.
#[tauri::command]
pub async fn mongo_find(
    id: String,
    request: FindRequest,
    state: State<'_, AppState>,
) -> AppResult<FindResult> {
    mongo(&state, &id).await?.find(&request).await
}

/// Add a document. Returns its `_id`.
#[tauri::command]
pub async fn mongo_insert(
    id: String,
    database: String,
    collection: String,
    document: String,
    state: State<'_, AppState>,
) -> AppResult<serde_json::Value> {
    mongo(&state, &id)
        .await?
        .insert(&database, &collection, &document)
        .await
}

/// Replace the document with this `_id` (Extended JSON) by an edited one.
#[tauri::command]
pub async fn mongo_replace(
    id: String,
    database: String,
    collection: String,
    document_id: String,
    document: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    mongo(&state, &id)
        .await?
        .replace(&database, &collection, &document_id, &document)
        .await
}

#[tauri::command]
pub async fn mongo_delete(
    id: String,
    database: String,
    collection: String,
    document_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    mongo(&state, &id)
        .await?
        .delete(&database, &collection, &document_id)
        .await
}

#[tauri::command]
pub async fn mongo_indexes(
    id: String,
    database: String,
    collection: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<IndexInfo>> {
    mongo(&state, &id)
        .await?
        .indexes(&database, &collection)
        .await
}

#[tauri::command]
pub async fn mongo_create_index(
    id: String,
    request: IndexRequest,
    state: State<'_, AppState>,
) -> AppResult<String> {
    mongo(&state, &id).await?.create_index(&request).await
}

#[tauri::command]
pub async fn mongo_drop_index(
    id: String,
    database: String,
    collection: String,
    name: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    mongo(&state, &id)
        .await?
        .drop_index(&database, &collection, &name)
        .await
}

/// Run a read-only aggregation pipeline (`$out` and `$merge` are refused).
#[tauri::command]
pub async fn mongo_aggregate(
    id: String,
    database: String,
    collection: String,
    pipeline: String,
    state: State<'_, AppState>,
) -> AppResult<AggregateResult> {
    mongo(&state, &id)
        .await?
        .aggregate(&database, &collection, &pipeline)
        .await
}

/// Write every document a query matches to a file or the clipboard.
#[tauri::command]
pub async fn mongo_export(
    id: String,
    request: ExportRequest,
    format: DocFormat,
    encoding: export::Encoding,
    to: Destination,
    state: State<'_, AppState>,
) -> AppResult<ExportOutcome> {
    let documents = mongo(&state, &id).await?.export_documents(&request).await?;
    let text = mongo_export::format_documents(&documents, format)?;
    let mut options: ExportOptions =
        serde_json::from_value(serde_json::json!({ "format": "json" }))
            .map_err(|e| AppError::Invalid(e.to_string()))?;
    options.encoding = encoding;
    deliver(text, documents.len() as u64, &options, &to)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file in a fresh folder whose name does not start with a dot, which the readers refuse.
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn csv_file(name: &str, bytes: &[u8]) -> (Scratch, String) {
        let dir = std::env::temp_dir().join(format!("rp-cmd-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        (Scratch(dir), path.to_string_lossy().into_owned())
    }

    #[test]
    fn a_delimiter_must_be_one_character_and_a_backslash_t_means_tab() {
        let (_d, path) = csv_file("a.csv", b"x\ty\n1\t2\n");
        let tab = read_csv_now(&path, Some("\\t")).unwrap();
        assert_eq!(tab.delimiter, '\t');
        assert_eq!(tab.headers, ["x", "y"]);
        // Blank means "work it out from the file".
        assert_eq!(read_csv_now(&path, Some("")).unwrap().delimiter, '\t');
        assert_eq!(read_csv_now(&path, None).unwrap().delimiter, '\t');
        assert!(read_csv_now(&path, Some(";;")).is_err());
        assert!(read_csv_now(&path, Some("é")).is_err());
    }

    #[test]
    fn a_file_that_is_not_a_data_file_is_refused_before_it_is_read() {
        let (_d, path) = csv_file("key.pem", b"-----BEGIN PRIVATE KEY-----");
        assert!(read_csv_now(&path, None).is_err());
        assert!(read_csv_now("/definitely/not/here.csv", None).is_err());
    }

    #[tokio::test]
    async fn blocking_runs_work_off_the_async_threads_and_passes_errors_on() {
        let thread = blocking(|| Ok(std::thread::current().id())).await.unwrap();
        assert_ne!(thread, std::thread::current().id());
        let err = blocking::<()>(|| Err(AppError::Invalid("nope".into())))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("nope"));
        let panicked = blocking::<()>(|| panic!("boom")).await;
        assert!(panicked.is_err());
    }

    #[tokio::test]
    async fn the_csv_reader_runs_through_the_async_wrapper() {
        let (_d, path) = csv_file("b.csv", "name\ncaf\u{e9}\n".as_bytes());
        let parsed = read_csv(path, None).await.unwrap();
        assert_eq!(parsed.rows, [["café"]]);
    }
}
