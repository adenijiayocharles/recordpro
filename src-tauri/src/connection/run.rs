//! Running a statement from a console: what has to be confirmed, what a
//! read-only source may run, the time limit and the history entry. The command
//! layer only hands it the arguments.

use std::time::Duration;

use crate::connection::config::{ConnectionConfig, Driver};
use crate::connection::state::Connections;
use crate::db::detail::can_page;
use crate::db::{QueryError, QueryRun};
use crate::error::{AppError, AppResult, SESSION_LOST};
use crate::storage::history::{History, NewEntry};

/// What the window asked to run.
#[derive(Debug, Default)]
pub struct Request<'a> {
    pub sql: &'a str,
    /// The console tab, which has its own connection.
    pub console: Option<&'a str>,
    /// Rows to pass over, for a later page.
    pub skip: u64,
    /// The user has said yes to this statement.
    pub confirmed: bool,
}

pub async fn run(
    conns: &Connections,
    history: &History,
    id: &str,
    request: Request<'_>,
) -> AppResult<QueryRun> {
    let Request {
        sql,
        console,
        skip,
        confirmed,
    } = request;
    let conn = conns.get(id).await?;
    if sql.trim().is_empty() {
        return Ok(QueryRun::Error {
            error: QueryError::plain("There is nothing to run"),
        });
    }

    // DROP, TRUNCATE and a DELETE or UPDATE with no WHERE wait for a yes. The
    // front end asks and sends the statement again with `confirmed`.
    // A production source asks before anything that is not a plain read.
    let production_ask = production_reason(&conn.config, sql);
    if !confirmed
        && let Some(why) =
            crate::db::detail::destructive_reason(conn.config.driver, sql).or(production_ask)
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
    if read_only && let Some(why) = crate::db::detail::read_only_violation(sql) {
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

    // A later page runs the statement again, which must never repeat a change.
    let pageable = can_page(sql);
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
    let session = match console {
        Some(c) => Some(conns.session(id, c).await?),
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
                let run = s.run_from(sql, skip, fetch_size).await;
                // The rest of a long result would be read and thrown away, on
                // this query's time. Stopping it loses nothing, since the
                // transaction is rolled back either way.
                if cut_short(&run)
                    && let Some(c) = console
                {
                    let _ = conns.cancel(id, c).await;
                }
                // After a cancel the first try can meet its error instead.
                if let QueryRun::Error { .. } = s.run_from(end, 0, 1).await {
                    let _ = s.run_from(end, 0, 1).await;
                }
                run
            }
            (Some(s), false) => s.lock().await.run_from(sql, skip, fetch_size).await,
            (None, true) => match conn.db.open_session().await {
                Ok(mut s) => {
                    if let err @ QueryRun::Error { .. } = s.run_from(begin, 0, 1).await {
                        return err;
                    }
                    let run = s.run_from(sql, 0, fetch_size).await;
                    // Cut short, the connection is closed with the rest unread.
                    if !cut_short(&run) {
                        let _ = s.run_from(end, 0, 1).await;
                    }
                    run
                }
                Err(e) => QueryRun::Error {
                    error: QueryError::plain(e.to_string()),
                },
            },
            (None, false) => conn.db.run(sql, fetch_size).await,
        }
    };
    let mut run = match tokio::time::timeout(limit, work).await {
        Ok(run) => run,
        Err(_) => {
            // Dropping our side does not stop the statement on the server, so
            // ask the server to stop it, which also frees the connection.
            if let Some(c) = console {
                let _ = conns.cancel(id, c).await;
            }
            QueryRun::Error {
                error: QueryError::plain(format!(
                    "The query was stopped after the {} s time limit",
                    limit.as_secs()
                )),
            }
        }
    };
    if let (Some(c), QueryRun::Error { error }) = (console, &mut run)
        && session.is_some()
        && conns.drop_dead_session(id, c).await
    {
        error.message = format!("{} {SESSION_LOST}", error.message);
        error.code = Some("session_lost".into());
        error.position = None;
    }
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
    let _ = history
        .add(NewEntry {
            connection_id: id,
            connection: &conn.config.name,
            database: &database,
            sql,
            ok,
            duration_ms: ms,
            rows,
            message: message.as_deref(),
            client: None,
        })
        .await;
    Ok(run)
}

/// Whether rows were left over after the page that is shown.
fn cut_short(run: &QueryRun) -> bool {
    matches!(run, QueryRun::Ok { result } if result.truncated)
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
#[path = "../../tests/unit/connection/run.rs"]
mod tests;
