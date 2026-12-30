use super::*;
use crate::db::drivers::mysql::is_system;
use crate::db::routines::{self, RoutineDetail, RoutineInfo, RoutineKind, SaveOutcome, SavePlan};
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
