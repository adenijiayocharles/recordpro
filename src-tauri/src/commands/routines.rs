use super::*;
use crate::db::routines::{self, RoutineDetail, RoutineInfo, RoutineKind};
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
