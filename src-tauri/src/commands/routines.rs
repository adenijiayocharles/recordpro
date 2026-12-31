use super::*;
use crate::db::Session;
use crate::db::drivers::mysql::is_system;
use crate::db::routines::RoutineRun;
use crate::db::routines::{self, RoutineDetail, RoutineInfo, RoutineKind, SaveOutcome, SavePlan};
use crate::storage::history::NewEntry;
use sqlx::mysql::MySqlPool;

// ---- functions and stored procedures (MySQL and MariaDB) ----

fn mysql_pool(conn: &OpenConn) -> AppResult<&MySqlPool> {
    match &conn.db {
        Db::MySql(pool) => Ok(pool),
        _ => Err(crate::db::not_sql()),
    }
}

#[tauri::command]
pub async fn list_routines(
    id: String,
    schema: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<RoutineInfo>> {
    let conn = state.conns.get(&id).await?;
    routines::mysql::list(mysql_pool(&conn)?, &schema).await
}

#[tauri::command]
pub async fn routine_detail(
    id: String,
    schema: String,
    name: String,
    kind: RoutineKind,
    state: State<'_, AppState>,
) -> AppResult<RoutineDetail> {
    let conn = state.conns.get(&id).await?;
    routines::mysql::detail(mysql_pool(&conn)?, &schema, &name, kind).await
}

/// Whether routines here may be changed. MySQL's own databases are left alone.
fn may_change(conn: &OpenConn, schema: &str, confirmed: bool) -> AppResult<()> {
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    if is_system(schema) {
        return Err(AppError::Invalid(format!(
            "{schema} is one of the server's own databases"
        )));
    }
    conn.may_change(confirmed)
}

#[tauri::command]
pub async fn preview_routine_save(
    id: String,
    schema: String,
    sql: String,
    original: Option<RoutineDetail>,
    state: State<'_, AppState>,
) -> AppResult<SavePlan> {
    let conn = state.conns.get(&id).await?;
    may_change(&conn, &schema, true)?;
    routines::mysql::save_plan(mysql_pool(&conn)?, &schema, &sql, original.as_ref()).await
}

#[tauri::command]
pub async fn save_routine(
    id: String,
    schema: String,
    sql: String,
    original: Option<RoutineDetail>,
    accept_grant_loss: bool,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<SaveOutcome> {
    let conn = state.conns.get(&id).await?;
    may_change(&conn, &schema, confirmed)?;
    let pool = mysql_pool(&conn)?;
    // A connection of its own, closed afterwards: saving changes its settings.
    let mut own = pool.acquire().await?.detach();
    routines::mysql::save(
        &mut own,
        pool,
        &schema,
        &sql,
        original.as_ref(),
        accept_grant_loss,
    )
    .await
}

#[tauri::command]
pub async fn drop_routine(
    id: String,
    schema: String,
    name: String,
    kind: RoutineKind,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let conn = state.conns.get(&id).await?;
    may_change(&conn, &schema, confirmed)?;
    routines::mysql::drop_routine(mysql_pool(&conn)?, &schema, &name, kind).await
}

/// Runs a routine on a connection of its own, which `cancel_query` with the same
/// `console` stops.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn run_routine(
    id: String,
    schema: String,
    name: String,
    kind: RoutineKind,
    args: Vec<Option<String>>,
    console: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<RoutineRun> {
    let conn = state.conns.get(&id).await?;
    may_change(&conn, &schema, confirmed)?;
    let routine = routines::mysql::detail(mysql_pool(&conn)?, &schema, &name, kind).await?;
    let call =
        routines::mysql::run_statements(&schema, &routine.name, kind, &routine.parameters, &args)?;
    let limit = Duration::from_secs(conn.config.advanced.query_timeout_secs.max(1));
    let started = std::time::Instant::now();
    let session = state.conns.session(&id, &console).await?;
    let work = async {
        match &mut *session.lock().await {
            Session::MySql(c) => {
                Ok(routines::mysql::execute(c, &call, conn.config.advanced.fetch_size).await)
            }
            _ => Err(crate::db::not_sql()),
        }
    };
    let ran = tokio::time::timeout(limit, work).await;
    // Dropping our side does not stop it on the server.
    let stopped = ran.is_err() && state.conns.kill(&id, &console).await.unwrap_or(false);
    state.conns.end_session(&id, &console).await;
    let ran = match ran {
        Ok(ran) => ran?,
        Err(_) => RoutineRun {
            results: Vec::new(),
            output: None,
            more_results: false,
            error: Some(QueryError::plain(if stopped {
                format!(
                    "The routine was stopped after the {} s time limit",
                    limit.as_secs()
                )
            } else {
                format!(
                    "The {} s time limit passed, but the routine could not be stopped and may still be running",
                    limit.as_secs()
                )
            })),
        },
    };
    if conn.config.advanced.record_history {
        // A server's error can repeat a value it was given.
        let message = ran.error.as_ref().map(|e| {
            if args.iter().any(Option::is_some) {
                "Failed. The message is not kept, because it can repeat a value you gave"
            } else {
                e.message.as_str()
            }
        });
        let rows = ran.results.iter().map(|r| r.rows.len() as u64).sum();
        // A failure to write history must never hide what the routine did.
        let _ = state
            .history
            .add(NewEntry {
                connection_id: &id,
                connection: &conn.config.name,
                database: &schema,
                sql: &call.recorded,
                ok: ran.error.is_none(),
                duration_ms: started.elapsed().as_millis() as u64,
                rows: Some(rows),
                message,
                client: None,
            })
            .await;
    }
    Ok(ran)
}

/// Stops the run that `console` names.
#[tauri::command]
pub async fn stop_routine(
    id: String,
    console: String,
    state: State<'_, AppState>,
) -> AppResult<bool> {
    state.conns.kill(&id, &console).await
}
