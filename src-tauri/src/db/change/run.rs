use super::*;

// ---- running them ----

fn outcomes(planned: &[Planned]) -> Vec<StatementOutcome> {
    planned
        .iter()
        .map(|p| StatementOutcome {
            sql: p.sql.clone(),
            ran: false,
            error: None,
        })
        .collect()
}

/// A schema change needs the table to itself. Without a limit it waits for any open
/// transaction that touched the table, for ever on PostgreSQL, behind a dialog that
/// cannot be closed while it runs.
const PG_BEGIN: &str = "BEGIN; SET LOCAL lock_timeout = '10s'";
/// The same limit when the statements run one by one; undone, as the connection is pooled.
const PG_SHORT_WAIT: &str = "SET lock_timeout = '10s'";
const PG_USUAL_WAIT: &str = "RESET lock_timeout";
const MYSQL_SHORT_WAIT: &str = "SET SESSION lock_wait_timeout = 10";
/// The connection goes back to the pool, so the short wait is undone.
const MYSQL_USUAL_WAIT: &str = "SET SESSION lock_wait_timeout = DEFAULT";

macro_rules! run_on {
    ($pool:expr, $planned:expr, $one_tx:expr, $begin:expr, $before:expr, $after:expr, $kept:expr, $read:path) => {{
        let planned: &[Planned] = $planned;
        let mut report = ApplyReport {
            statements: outcomes(planned),
            committed: false,
            rolled_back: false,
            note: None,
        };
        let mut conn = $pool.acquire().await?;
        if let Some(sql) = $before {
            sqlx::raw_sql(sql).execute(&mut *conn).await?;
        }
        if $one_tx {
            sqlx::raw_sql($begin).execute(&mut *conn).await?;
        }
        let mut failed = false;
        for (i, p) in planned.iter().enumerate() {
            // Without one transaction for all, a checked statement still needs
            // its own, or the lock is let go between the check and the change.
            let own = p.guard.is_some() && !$one_tx;
            if own {
                sqlx::raw_sql($begin).execute(&mut *conn).await?;
            }
            if let Some(guard) = &p.guard {
                let problem = match $read(&mut conn, &guard.sql).await {
                    Ok(Some(now)) => crate::db::edit::stale(&guard.expected, &now),
                    // Gone, or not one row: the statement's own count says so.
                    Ok(None) => None,
                    Err(e) => Some(e.to_string()),
                };
                if let Some(problem) = problem {
                    report.statements[i].error = Some(problem);
                    failed = true;
                    break;
                }
            }
            match sqlx::raw_sql(AssertSqlSafe(p.sql.clone()))
                .execute(&mut *conn)
                .await
            {
                Ok(done) => {
                    match crate::db::edit::row_count_problem(&p.label, done.rows_affected()) {
                        None => {
                            if own {
                                if let Err(e) = sqlx::raw_sql("COMMIT").execute(&mut *conn).await {
                                    report.statements[i].error = Some(e.to_string());
                                    failed = true;
                                    break;
                                }
                            }
                            report.statements[i].ran = true;
                        }
                        Some(problem) => {
                            let outcome = match (done.rows_affected(), $one_tx || own) {
                                (0, _) => "",
                                (_, true) => " Nothing was changed by it.",
                                (_, false) => {
                                    " They have been changed, and this cannot be undone."
                                }
                            };
                            report.statements[i].error = Some(format!("{problem}{outcome}"));
                            failed = true;
                            break;
                        }
                    }
                }
                Err(e) => {
                    report.statements[i].error = Some(e.to_string());
                    failed = true;
                    break;
                }
            }
        }
        // A commit can fail (a deferred constraint), and SQLite then keeps the
        // transaction open.
        if $one_tx && !failed {
            match sqlx::raw_sql("COMMIT").execute(&mut *conn).await {
                Ok(_) => report.committed = true,
                Err(e) => {
                    if let Some(last) = report.statements.last_mut() {
                        last.error = Some(e.to_string());
                    }
                    failed = true;
                }
            }
        }
        if $one_tx {
            if failed {
                let _ = sqlx::raw_sql("ROLLBACK").execute(&mut *conn).await;
                // A warning here means some changes were not undone.
                let kept = match $kept {
                    Some(sql) => sqlx::raw_sql(sql)
                        .fetch_all(&mut *conn)
                        .await
                        .is_ok_and(|warnings| !warnings.is_empty()),
                    None => false,
                };
                if kept {
                    report.note = Some("This table does not support transactions, so the changes made before the failure are saved and cannot be undone.".into());
                } else {
                    report.rolled_back = true;
                    for s in &mut report.statements {
                        s.ran = false;
                    }
                }
            }
        } else {
            // Ends the failed statement's own transaction, if it had one.
            if failed && planned.iter().any(|p| p.guard.is_some()) {
                // After a failed commit there may be nothing to roll back.
                let _ = sqlx::raw_sql("ROLLBACK").execute(&mut *conn).await;
            }
            report.committed = !failed;
        }
        if let Some(sql) = $after {
            // A connection that will not take this is not worth keeping.
            if sqlx::raw_sql(sql).execute(&mut *conn).await.is_err() {
                conn.close_on_drop();
            }
        }
        // A connection still inside a transaction must not go back to the pool.
        // One that can begin and end another is not.
        if failed
            && (sqlx::raw_sql($begin).execute(&mut *conn).await.is_err()
                || sqlx::raw_sql("ROLLBACK").execute(&mut *conn).await.is_err())
        {
            conn.close_on_drop();
        }
        report
    }};
}

pub async fn apply_pg(pool: &PgPool, planned: &[Planned], one_tx: bool) -> AppResult<ApplyReport> {
    if one_tx && planned.iter().any(|p| p.no_transaction) {
        return invalid(
            "CREATE INDEX CONCURRENTLY cannot run inside a transaction. Turn off \"Run as one transaction\" or drop CONCURRENTLY.",
        );
    }
    // CREATE INDEX CONCURRENTLY waits for older transactions by design, and a
    // timeout would leave an invalid index behind.
    let limit = !one_tx && !planned.iter().any(|p| p.no_transaction);
    Ok(run_on!(
        pool,
        planned,
        one_tx,
        PG_BEGIN,
        limit.then_some(PG_SHORT_WAIT),
        limit.then_some(PG_USUAL_WAIT),
        None::<&str>,
        crate::db::drivers::postgres::read_one
    ))
}

pub async fn apply_sqlite(
    pool: &SqlitePool,
    planned: &[Planned],
    one_tx: bool,
) -> AppResult<ApplyReport> {
    Ok(run_on!(
        pool,
        planned,
        one_tx,
        "BEGIN",
        None::<&str>,
        None::<&str>,
        None::<&str>,
        crate::db::drivers::sqlite::read_one
    ))
}

/// MySQL commits every ALTER and CREATE INDEX as it runs, so a transaction
/// would not undo those: they run one by one and the report says so. Row edits
/// (InnoDB) do run in a transaction when asked.
pub async fn apply_mysql(
    pool: &MySqlPool,
    planned: &[Planned],
    one_tx: bool,
) -> AppResult<ApplyReport> {
    let only_rows = planned
        .iter()
        .all(|p| matches!(p.label.as_str(), "UPDATE" | "INSERT" | "DELETE"));
    let mut report = run_on!(
        pool,
        planned,
        one_tx && only_rows,
        "START TRANSACTION",
        Some(MYSQL_SHORT_WAIT),
        Some(MYSQL_USUAL_WAIT),
        Some("SHOW WARNINGS"),
        crate::db::drivers::mysql::read_one
    );
    if one_tx && !only_rows && planned.len() > 1 {
        report.note = Some("MySQL commits each statement on its own, so statements that ran before a failure stay applied.".into());
    }
    Ok(report)
}

impl crate::db::Db {
    /// Whether table names that differ only in case are different tables.
    pub async fn exact_table_names(&self) -> AppResult<bool> {
        match self {
            crate::db::Db::Postgres(_) => Ok(true),
            crate::db::Db::MySql(p) => crate::db::drivers::mysql::exact_table_names(p).await,
            crate::db::Db::Sqlite(_) => Ok(false),
            crate::db::Db::Mongo(_) | crate::db::Db::Redis(_) => Err(crate::db::not_sql()),
        }
    }

    pub async fn apply_planned(&self, planned: &[Planned], one_tx: bool) -> AppResult<ApplyReport> {
        match self {
            crate::db::Db::Sqlite(p) => apply_sqlite(p, planned, one_tx).await,
            crate::db::Db::Postgres(p) => apply_pg(p, planned, one_tx).await,
            crate::db::Db::MySql(p) => apply_mysql(p, planned, one_tx).await,
            crate::db::Db::Mongo(_) | crate::db::Db::Redis(_) => Err(crate::db::not_sql()),
        }
    }
}
