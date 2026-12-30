//! Running a query for an assistant: reads only, whatever the data source's own
//! Read-only setting says, and a small answer.

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use super::Refusal;
use crate::connection::config::Driver;
use crate::connection::state::{Connections, OpenConn};
use crate::db::detail::{is_single_statement, read_only_violation};
use crate::db::{QueryRun, binary};

pub const MAX_ROWS: usize = 100;
pub const MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Serialize)]
pub struct Answer {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    /// Rows or values were left out.
    pub truncated: bool,
    pub elapsed_ms: u64,
}

/// Refuse what is not one plain read, before anything reaches the database.
pub(super) fn check(sql: &str) -> Result<(), Refusal> {
    if sql.trim().is_empty() {
        return Err(Refusal::new("There is nothing to run"));
    }
    if !is_single_statement(sql) {
        return Err(Refusal::new("Send one statement at a time"));
    }
    match read_only_violation(sql) {
        Some(why) => Err(Refusal::new(format!("AI access is read-only. {why}."))),
        None => Ok(()),
    }
}

fn time_limit(conn: &OpenConn) -> Duration {
    Duration::from_secs(conn.config.advanced.query_timeout_secs.max(1))
}

fn too_slow(limit: Duration) -> Refusal {
    Refusal::new(format!(
        "The query was stopped after the {} s time limit",
        limit.as_secs()
    ))
}

/// Run one read on a connection of its own, named `job` so that it can be
/// stopped with `Connections::cancel`. A SQLite source must have been opened
/// read-only; PostgreSQL and MySQL run it in a read-only transaction.
pub async fn run_read_only(
    conns: &Connections,
    id: &str,
    job: &str,
    sql: &str,
) -> Result<Answer, Refusal> {
    check(sql)?;
    let conn = conns.get(id).await?;
    let limit = time_limit(&conn);
    let begin = match conn.config.driver {
        Driver::Postgres => Some("BEGIN READ ONLY"),
        Driver::Mysql => Some("START TRANSACTION READ ONLY"),
        _ => None,
    };
    let session = conns.session(id, job).await?;
    let work = async {
        let mut s = session.lock().await;
        // Fail closed: without the read-only transaction nothing runs.
        if let Some(begin) = begin
            && let err @ QueryRun::Error { .. } = s.run_from(begin, 0, 1).await
        {
            return err;
        }
        let run = s.run_from(sql, 0, MAX_ROWS).await;
        // Cut short, the connection is closed with the rest unread, which
        // also ends the transaction.
        let cut_short = matches!(&run, QueryRun::Ok { result } if result.truncated);
        if begin.is_some() && !cut_short {
            let _ = s.run_from("ROLLBACK", 0, 1).await;
        }
        run
    };
    let run = tokio::time::timeout(limit, work).await;
    if run.is_err() {
        // Dropping our side does not stop the statement on the server.
        let _ = conns.cancel(id, job).await;
    }
    conns.end_session(id, job).await;
    match run.map_err(|_| too_slow(limit))? {
        QueryRun::Error { error } => Err(Refusal::new(error.message)),
        QueryRun::Ok { result } => Ok(fit(Answer {
            columns: result.columns.into_iter().map(|c| c.name).collect(),
            rows: result.rows,
            truncated: result.truncated,
            elapsed_ms: result.elapsed_ms,
        })),
    }
}

/// Keep an answer within `MAX_BYTES`: the largest values go first, then rows.
fn fit(mut answer: Answer) -> Answer {
    let weigh = |rows: &[Vec<Value>]| serde_json::to_vec(rows).map_or(usize::MAX, |v| v.len());
    let before = weigh(&answer.rows);
    // Room is left for the column names and the rest of the answer.
    binary::cut_to_fit(&mut answer.rows, MAX_BYTES * 3 / 4);
    answer.truncated |= weigh(&answer.rows) < before;
    while !answer.rows.is_empty()
        && serde_json::to_vec(&answer).map_or(true, |v| v.len() > MAX_BYTES)
    {
        answer.rows.pop();
        answer.truncated = true;
    }
    answer
}

/// The database's plan for one read, which is not run.
pub async fn explain(conns: &Connections, id: &str, sql: &str) -> Result<String, Refusal> {
    check(sql)?;
    let conn = conns.get(id).await?;
    let limit = time_limit(&conn);
    let plan = tokio::time::timeout(limit, conn.db.explain(sql, false))
        .await
        .map_err(|_| too_slow(limit))??;
    let mut raw = plan.raw;
    if raw.len() > MAX_BYTES {
        let mut end = MAX_BYTES;
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
        raw.truncate(end);
    }
    Ok(raw)
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/query.rs"]
mod tests;
