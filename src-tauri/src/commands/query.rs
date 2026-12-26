use super::*;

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
    // A production source asks before anything that is not a plain read.
    let production_ask = production_reason(&conn.config, &sql);
    if !confirmed.unwrap_or(false)
        && let Some(why) = crate::db::detail::destructive_reason(conn.config.driver, &sql).or(production_ask)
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
    outcome.map_err(|e| AppError::Invalid(e.message))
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

/// Why a statement must be confirmed on a production source: it is not a plain read.
fn production_reason(config: &ConnectionConfig, sql: &str) -> Option<&'static str> {
    if !config.advanced.production
        || !matches!(
            config.driver,
            Driver::Postgres | Driver::Mysql | Driver::Sqlite
        )
    {
        return None;
    }
    crate::db::detail::read_only_violation(sql)
        .map(|_| "This data source is marked as production, and this statement changes data or structure.")
}

#[cfg(test)]
#[path = "../../tests/unit/commands/query.rs"]
mod tests;
