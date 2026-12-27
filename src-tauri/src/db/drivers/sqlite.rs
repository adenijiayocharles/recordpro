use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions, SqliteRow};
use sqlx::{
    AssertSqlSafe, Column, Either, Executor, Row, SqlSafeStr, Statement, TypeInfo, ValueRef,
};
use std::str::FromStr;

use crate::db::{
    ColumnInfo, Page, QueryError, QueryResult, Schema, SchemaInfo, Sort, TableInfo, TableKind,
    all_columns_tie_break, binary, clamp_paging, order_clause, query_error,
    watch::{Watch, watched},
    where_clause,
};
use crate::error::{AppError, AppResult};

/// Largest integer a JavaScript number holds exactly. Bigger values go to the
/// front end as strings so they are not silently rounded.
const JS_SAFE_INT: i64 = 9_007_199_254_740_991;

/// Open an existing database file. Never creates one: a mistyped path should
/// be an error, not a new empty file.
pub async fn open_file(
    path: &Path,
    read_only: bool,
    connect_timeout: Duration,
    reconnect: bool,
) -> AppResult<SqlitePool> {
    if !path.is_file() {
        return Err(AppError::Invalid(format!(
            "{} is not a file",
            path.display()
        )));
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .read_only(read_only);
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .acquire_timeout(connect_timeout)
        .test_before_acquire(reconnect)
        .connect_with(options)
        .await?;
    // A file that is not a database only fails on first use.
    sqlx::query("SELECT count(*) FROM sqlite_master")
        .fetch_one(&pool)
        .await?;
    Ok(pool)
}

/// An in-memory database, shared by the connections of this one pool. It lasts
/// as long as one of them is open, so one is never recycled.
pub async fn open_memory() -> AppResult<SqlitePool> {
    // This form gives each call a database of its own, shared by name.
    let options = SqliteConnectOptions::from_str("sqlite::memory:")?;
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await?;
    Ok(pool)
}

pub async fn version(pool: &SqlitePool) -> AppResult<String> {
    let row = sqlx::query("SELECT sqlite_version()")
        .fetch_one(pool)
        .await?;
    Ok(row.try_get::<String, _>(0)?)
}

pub async fn schema(pool: &SqlitePool) -> AppResult<Schema> {
    let rows = sqlx::query(
        "SELECT name, type FROM sqlite_master \
         WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
         ORDER BY type, name",
    )
    .fetch_all(pool)
    .await?;

    let mut tables = Vec::with_capacity(rows.len());
    for row in rows {
        let name: String = row.try_get("name")?;
        let kind = match row.try_get::<String, _>("type")?.as_str() {
            "view" => TableKind::View,
            _ => TableKind::Table,
        };
        let columns = columns(pool, &name).await?;
        tables.push(TableInfo {
            name,
            kind,
            columns,
            documents: None,
        });
    }
    Ok(Schema {
        version: version(pool).await?,
        database: "main".into(),
        schemas: vec![SchemaInfo {
            name: "main".into(),
            tables,
        }],
    })
}

async fn columns(pool: &SqlitePool, table: &str) -> AppResult<Vec<ColumnInfo>> {
    let info = sqlx::query(AssertSqlSafe(format!(
        // table_info leaves out generated columns, which SELECT * returns.
        "PRAGMA table_xinfo({})",
        quote_ident(table)
    )))
    .fetch_all(pool)
    .await?;
    let fks = sqlx::query(AssertSqlSafe(format!(
        "PRAGMA foreign_key_list({})",
        quote_ident(table)
    )))
    .fetch_all(pool)
    .await?;
    let fk_columns: Vec<String> = fks
        .iter()
        .filter_map(|r| r.try_get::<String, _>("from").ok())
        .collect();

    info.iter()
        // 1 marks a hidden column of a virtual table.
        .filter(|r| r.try_get::<i64, _>("hidden").ok() != Some(1))
        .map(|r| {
            let name: String = r.try_get("name")?;
            Ok(ColumnInfo {
                foreign_key: fk_columns.contains(&name),
                data_type: r.try_get("type")?,
                not_null: r.try_get::<i64, _>("notnull")? != 0,
                primary_key: r.try_get::<i64, _>("pk")? > 0,
                name,
            })
        })
        .collect()
}

/// The columns of one table or view, or `UnknownTable` if there is none.
async fn table_columns(pool: &SqlitePool, table: &str) -> AppResult<Vec<ColumnInfo>> {
    let exists =
        sqlx::query("SELECT 1 FROM sqlite_master WHERE type IN ('table', 'view') AND name = ?1")
            .bind(table)
            .fetch_optional(pool)
            .await?
            .is_some();
    if !exists {
        return Err(AppError::UnknownTable(table.to_string()));
    }
    columns(pool, table).await
}

/// What fixes the row order of a table: its primary key, else the row id, and
/// for a view (which has neither) every column.
async fn tie_break(pool: &SqlitePool, table: &str, cols: &[ColumnInfo]) -> AppResult<Vec<String>> {
    let key: Vec<String> =
        sqlx::query("SELECT name FROM pragma_table_info(?1) WHERE pk > 0 ORDER BY pk")
            .bind(table)
            .fetch_all(pool)
            .await?
            .iter()
            .map(|r| r.try_get::<String, _>(0).map(|n| quote_ident(&n)))
            .collect::<Result<_, _>>()?;
    if !key.is_empty() {
        return Ok(key);
    }
    let kind: Option<String> = sqlx::query("SELECT type FROM sqlite_master WHERE name = ?1")
        .bind(table)
        .fetch_optional(pool)
        .await?
        .map(|r| r.try_get(0))
        .transpose()?;
    Ok(if kind.as_deref() == Some("table") {
        vec!["rowid".into()]
    } else {
        all_columns_tie_break(cols, quote_ident)
    })
}

/// The only row a query finds, as `page` would give it.
pub async fn read_one(
    conn: &mut sqlx::SqliteConnection,
    sql: &str,
) -> Result<Option<Vec<Value>>, sqlx::Error> {
    let rows = sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .fetch_all(conn)
        .await?;
    Ok(match rows.as_slice() {
        [r] => Some(row_values(r, SHOWN)),
        _ => None,
    })
}

/// Every row of a table in a fixed order, chunk by chunk. See `Db::stream_table`.
pub async fn stream_table(
    pool: &SqlitePool,
    _schema: &str,
    table: &str,
    chunk: usize,
    sink: crate::db::RowSink<'_>,
) -> AppResult<u64> {
    let cols = table_columns(pool, table).await?;
    let tie_break = tie_break(pool, table, &cols).await?;
    let order = order_clause(&cols, None, quote_ident, &tie_break)?;
    let sql = format!("SELECT * FROM {}{order}", quote_ident(table));
    let mut stream = sqlx::query(AssertSqlSafe(sql)).fetch(pool);
    let (mut buf, mut total) = (Vec::with_capacity(chunk.min(1000)), 0u64);
    while let Some(row) = stream.next().await {
        buf.push(row_values(&row?, None));
        if buf.len() >= chunk {
            total += buf.len() as u64;
            sink(&buf)?;
            buf.clear();
        }
    }
    if !buf.is_empty() {
        total += buf.len() as u64;
        sink(&buf)?;
    }
    Ok(total)
}

/// One page of a table or view. The table is looked up in the database and the
/// sort column is checked against its real columns before either is quoted into
/// the statement; that check plus `quote_ident` is what makes `AssertSqlSafe`
/// sound here.
#[allow(clippy::too_many_arguments)]
pub async fn page(
    pool: &SqlitePool,
    schema: &str,
    table: &str,
    sort: Option<&Sort>,
    offset: i64,
    limit: i64,
    known_total: Option<i64>,
    filter: Option<&str>,
) -> AppResult<Page> {
    page_watched(
        pool,
        schema,
        table,
        sort,
        offset,
        limit,
        known_total,
        filter,
        Watch::default(),
    )
    .await
}

/// `page`, ended early when `watch` says so.
#[allow(clippy::too_many_arguments)]
pub async fn page_watched(
    pool: &SqlitePool,
    _schema: &str,
    table: &str,
    sort: Option<&Sort>,
    offset: i64,
    limit: i64,
    known_total: Option<i64>,
    filter: Option<&str>,
    watch: Watch<'_>,
) -> AppResult<Page> {
    let cols = table_columns(pool, table).await?;
    let tie_break = tie_break(pool, table, &cols).await?;
    let order = order_clause(&cols, sort, quote_ident, &tie_break)?;
    let (offset, limit) = clamp_paging(offset, limit);
    let wher = where_clause(filter)?;

    let quoted = quote_ident(table);
    let mut conn = pool.acquire().await?;
    let stopped = Arc::new(AtomicBool::new(false));
    if !watch.is_off() {
        let asked = stopped.clone();
        // Returning false interrupts the statement.
        conn.lock_handle()
            .await?
            .set_progress_handler(1000, move || !asked.load(Ordering::SeqCst));
    }
    let cancel = || async { stopped.store(true, Ordering::SeqCst) };
    let work = async {
        // A count of every row is the slow part of a big table, so a page turn reuses the
        // count the caller already has. Reload and every write ask for a fresh one.
        let total: i64 = match known_total {
            Some(t) if t >= 0 => t,
            _ => sqlx::query(AssertSqlSafe(format!(
                "SELECT count(*) FROM {quoted}{wher}"
            )))
            .fetch_one(&mut *conn)
            .await?
            .try_get(0)?,
        };
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT * FROM {quoted}{wher}{order} LIMIT ?1 OFFSET ?2"
        )))
        .bind(limit)
        .bind(offset)
        .fetch_all(&mut *conn)
        .await?;
        Ok(Page {
            rows: rows.iter().map(|r| row_values(r, SHOWN)).collect(),
            total,
        })
    };
    let page = watched(watch, work, cancel).await;
    if !watch.is_off() {
        let removed = conn
            .lock_handle()
            .await
            .map(|mut handle| handle.remove_progress_handler());
        // A connection that may still be interrupted is not kept.
        if removed.is_err() {
            conn.close_on_drop();
        }
    }
    page
}

/// Run SQL typed by the user.
pub async fn run(
    pool: &SqlitePool,
    sql: &str,
    fetch_size: usize,
) -> Result<QueryResult, QueryError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| QueryError::plain(e.to_string()))?;
    run_on(&mut conn, sql, fetch_size).await
}

/// Ask SQLite whether it can parse one statement, without running it: the
/// statement is only compiled (prepared), never stepped. Only syntax errors come back.
pub async fn check(pool: &SqlitePool, sql: &str) -> Option<QueryError> {
    let body = sql.trim_end().trim_end_matches(';');
    if body.trim().is_empty() {
        return None;
    }
    let mut conn = pool.acquire().await.ok()?;
    let err = (&mut *conn)
        .prepare(AssertSqlSafe(body.to_string()).into_sql_str())
        .await
        .err()?;
    let err = to_query_error(err, body);
    let syntax = err.message.contains("syntax error") || err.message.contains("incomplete input");
    syntax.then_some(err)
}

/// Run on one given connection, so a pinned session keeps its transaction.
pub async fn run_on(
    conn: &mut sqlx::SqliteConnection,
    sql: &str,
    fetch_size: usize,
) -> Result<QueryResult, QueryError> {
    run_from(conn, sql, 0, fetch_size).await
}

/// `run_on`, leaving out the first `skip` rows: a later page of the same query.
/// The statement runs again, so callers only ask this of plain reads.
pub async fn run_from(
    conn: &mut sqlx::SqliteConnection,
    sql: &str,
    skip: u64,
    fetch_size: usize,
) -> Result<QueryResult, QueryError> {
    let started = Instant::now();
    // SQLite's "rows changed" figure is per connection and survives the
    // statement, so a CREATE would report the previous UPDATE's count. Pin one
    // connection and count the difference in `total_changes()` instead.
    let before = total_changes(conn).await;
    let statement = AssertSqlSafe(sql.to_string());
    let mut stream = sqlx::raw_sql(statement).fetch_many(&mut *conn);

    let mut columns: Vec<ColumnInfo> = Vec::new();
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut skipped = 0;
    let mut bytes = 0usize;
    let mut affected: Option<u64> = None;
    let mut saw_result = false;

    while let Some(item) = stream.next().await {
        match item.map_err(|e| to_query_error(e, sql))? {
            Either::Left(_) => saw_result = true,
            Either::Right(row) => {
                if columns.is_empty() {
                    columns = row
                        .columns()
                        .iter()
                        .map(|c| {
                            ColumnInfo::result(
                                c.name().to_string(),
                                c.type_info().name().to_string(),
                            )
                        })
                        .collect();
                }
                if skipped < skip {
                    skipped += 1;
                    continue;
                }
                let values = row_values(&row, SHOWN);
                bytes += crate::db::row_bytes(&values);
                // Stop at the row count, or at the byte cap (always keeping one row).
                if rows.len() >= fetch_size
                    || (bytes > crate::db::MAX_RESULT_BYTES && !rows.is_empty())
                {
                    truncated = true;
                    break;
                }
                rows.push(values);
            }
        }
    }
    drop(stream);
    if saw_result {
        let after = total_changes(conn).await;
        affected = Some(after.saturating_sub(before) as u64);
    }

    // A SELECT that matched nothing produced no row to read the columns from.
    if columns.is_empty()
        && rows.is_empty()
        && saw_result
        && let Ok(described) = (&mut *conn)
            .prepare(AssertSqlSafe(sql.to_string()).into_sql_str())
            .await
    {
        columns = described
            .columns()
            .iter()
            .map(|c| ColumnInfo::result(c.name().to_string(), c.type_info().name().to_string()))
            .collect();
    }
    let returns_rows = !columns.is_empty();
    Ok(QueryResult {
        columns,
        rows,
        truncated,
        pageable: false,
        affected: if returns_rows { None } else { affected },
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

async fn total_changes(conn: &mut sqlx::SqliteConnection) -> i64 {
    sqlx::query("SELECT total_changes()")
        .fetch_one(conn)
        .await
        .and_then(|r| r.try_get(0))
        .unwrap_or(0)
}

fn to_query_error(e: sqlx::Error, sql: &str) -> QueryError {
    match &e {
        sqlx::Error::Database(db) => QueryError {
            message: db.message().to_string(),
            code: db.code().map(|c| c.to_string()),
            position: query_error::sqlite_position(db.message(), sql),
            hint: None,
        },
        other => QueryError::plain(other.to_string()),
    }
}

/// What the window shows: long binary values carry only their length.
const SHOWN: Option<usize> = Some(binary::SHOWN_LIMIT);

fn row_values(row: &SqliteRow, limit: Option<usize>) -> Vec<Value> {
    (0..row.len()).map(|i| cell(row, i, limit)).collect()
}

/// SQLite is dynamically typed: a column's declared type says little about
/// what a cell holds, so decode by what is actually stored.
fn cell(row: &SqliteRow, i: usize, limit: Option<usize>) -> Value {
    match row.try_get_raw(i) {
        Ok(raw) if raw.is_null() => return Value::Null,
        Err(_) => return Value::Null,
        Ok(_) => {}
    }
    if let Ok(v) = row.try_get::<i64, _>(i) {
        return if v.abs() > JS_SAFE_INT {
            Value::String(v.to_string())
        } else {
            json!(v)
        };
    }
    if let Ok(v) = row.try_get::<f64, _>(i) {
        return if v.is_infinite() {
            binary::infinite(v)
        } else {
            json!(v)
        };
    }
    if let Ok(v) = row.try_get::<String, _>(i) {
        return Value::String(v);
    }
    if let Ok(v) = row.try_get::<Vec<u8>, _>(i) {
        return binary::cell(&v, limit);
    }
    Value::Null
}

/// Quote an identifier for SQLite: wrap in double quotes, double any inside.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
#[path = "../../../tests/unit/db/drivers/sqlite.rs"]
mod tests;
