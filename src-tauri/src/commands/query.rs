use super::*;
use crate::connection::run;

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
    let request = run::Request {
        sql: &sql,
        console: console.as_deref(),
        skip: skip.unwrap_or(0),
        confirmed: confirmed.unwrap_or(false),
    };
    run::run(&state.conns, &state.history, &id, request).await
}

/// Check statements for syntax errors while the user types. Nothing runs: the
/// server only parses each one. One answer per statement, in order; a statement
/// that is too long, or past the limit, is not checked.
#[tauri::command]
pub async fn check_sql(
    id: String,
    statements: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Option<QueryError>>> {
    const MAX_STATEMENTS: usize = 50;
    const MAX_CHARS: usize = 100_000;
    let conn = state.conns.get(&id).await?;
    let work = async {
        let mut out = Vec::with_capacity(statements.len());
        for (i, sql) in statements.iter().enumerate() {
            if i >= MAX_STATEMENTS || sql.len() > MAX_CHARS {
                out.push(None);
            } else {
                out.push(conn.db.check_syntax(sql).await);
            }
        }
        out
    };
    // A slow server must not pile checks up behind the typing.
    Ok(tokio::time::timeout(Duration::from_secs(5), work)
        .await
        .unwrap_or_else(|_| vec![None; statements.len()]))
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

/// The name a damaged history file was given when a new one replaced it, while
/// that file is still there.
#[tauri::command]
pub async fn history_set_aside(state: State<'_, AppState>) -> AppResult<Option<String>> {
    Ok(state
        .history_set_aside
        .clone()
        .filter(|name| state.dir.join(name).exists()))
}

#[tauri::command]
pub async fn history_clear(state: State<'_, AppState>) -> AppResult<()> {
    state.history.clear().await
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
    match outcome {
        Ok(()) => Ok(()),
        Err(e) if state.conns.drop_dead_session(&id, &console).await => {
            Err(AppError::SessionLost(e.message))
        }
        Err(e) => Err(AppError::Invalid(e.message)),
    }
}

/// Drop history older than `days` (the Settings choice).
#[tauri::command]
pub async fn history_keep(days: i64, state: State<'_, AppState>) -> AppResult<()> {
    state
        .history
        .purge_days(crate::storage::history::now_ms(), days)
        .await?;
    Ok(())
}
