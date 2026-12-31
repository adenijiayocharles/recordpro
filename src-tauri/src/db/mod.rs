//! Database layer. Each driver module has the same functions; `Db` picks one.
//! Table data and editor results use the same row format, so one grid shows both.

pub mod binary;
pub mod change;
pub mod detail;
pub mod drivers;
pub mod edit;
pub mod query_error;
pub mod quote;
pub mod routines;
pub mod sample;
pub mod watch;
pub mod words;

use drivers::{mongo, mysql, postgres, redis_console, redisdb, sqlite};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use sqlx::AssertSqlSafe;
use sqlx::{Connection, MySqlConnection, MySqlPool, PgConnection, PgPool, SqlitePool};

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ColumnInfo {
    pub name: String,
    /// Declared type, as the database prints it (may be empty in SQLite).
    pub data_type: String,
    pub not_null: bool,
    pub primary_key: bool,
    pub foreign_key: bool,
}

impl ColumnInfo {
    /// A column of a query result: only a name and a type are known.
    pub fn result(name: String, data_type: String) -> Self {
        Self {
            name,
            data_type,
            not_null: false,
            primary_key: false,
            foreign_key: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TableKind {
    Table,
    View,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TableInfo {
    pub name: String,
    pub kind: TableKind,
    pub columns: Vec<ColumnInfo>,
    /// Rough number of documents in a MongoDB collection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documents: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SchemaInfo {
    pub name: String,
    pub tables: Vec<TableInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Schema {
    pub version: String,
    /// The database this connection is on (`main` for SQLite).
    pub database: String,
    pub schemas: Vec<SchemaInfo>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SortDir {
    Asc,
    Desc,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sort {
    pub column: String,
    pub dir: SortDir,
}

#[derive(Debug, Clone, Serialize)]
pub struct Page {
    pub rows: Vec<Vec<serde_json::Value>>,
    /// Rows in the whole table, ignoring paging.
    pub total: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueryResult {
    /// Empty for a statement that returns no rows (INSERT, CREATE, ...).
    pub columns: Vec<ColumnInfo>,
    pub rows: Vec<Vec<serde_json::Value>>,
    /// More rows were available than the fetch size allowed.
    pub truncated: bool,
    /// Later pages can be fetched by running the statement again.
    pub pageable: bool,
    /// Rows changed, for statements that change rows.
    pub affected: Option<u64>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct QueryError {
    pub message: String,
    /// SQLSTATE or the database's own code.
    pub code: Option<String>,
    /// Where the error is, in UTF-16 units from the start of the statement
    /// (what the editor counts in), when the database says.
    pub position: Option<usize>,
    pub hint: Option<String>,
}

impl QueryError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            position: None,
            hint: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum QueryRun {
    Ok { result: QueryResult },
    Error { error: QueryError },
}

/// Requests to stop what a SQLite session is running, counted so that one made
/// as a statement starts is not mistaken for one made for the statement before.
#[derive(Default)]
pub struct Stop {
    asked: AtomicU64,
    /// How many had been made when the current statement started.
    before: AtomicU64,
}

impl Stop {
    pub fn request(&self) {
        self.asked.fetch_add(1, Ordering::SeqCst);
    }

    fn raised(&self) -> bool {
        self.asked.load(Ordering::SeqCst) > self.before.load(Ordering::SeqCst)
    }
}

/// One pinned connection. Closed, not returned to the pool, when it is
/// dropped, so an open transaction or a changed setting cannot leak to the
/// next user of the pool.
pub enum Session {
    /// With the flag that stops what it is running: SQLite has no server to ask.
    Sqlite(sqlx::SqliteConnection, Arc<Stop>),
    Postgres(sqlx::PgConnection),
    MySql(sqlx::MySqlConnection),
}

impl Session {
    /// Whether the connection still answers. SQLite is a file, so it always does.
    pub async fn alive(&mut self) -> bool {
        use sqlx::Connection;
        match self {
            Session::Sqlite(..) => true,
            Session::Postgres(c) => c.ping().await.is_ok(),
            Session::MySql(c) => c.ping().await.is_ok(),
        }
    }

    /// The server's id for this connection, which another connection can use
    /// to stop what it is running (`None` for SQLite, which has no server).
    pub async fn backend_id(&mut self) -> Option<i64> {
        use sqlx::Row;
        match self {
            Session::Postgres(c) => sqlx::query("SELECT pg_backend_pid()::bigint")
                .fetch_one(&mut *c)
                .await
                .ok()?
                .try_get(0)
                .ok(),
            Session::MySql(c) => sqlx::query("SELECT CAST(CONNECTION_ID() AS SIGNED)")
                .fetch_one(&mut *c)
                .await
                .ok()?
                .try_get(0)
                .ok(),
            Session::Sqlite(..) => None,
        }
    }

    /// Setting this stops the statement a SQLite session is running.
    pub fn stopper(&self) -> Option<Arc<Stop>> {
        match self {
            Session::Sqlite(_, stop) => Some(stop.clone()),
            Session::Postgres(_) | Session::MySql(_) => None,
        }
    }

    /// Begin, commit or roll back on this connection.
    pub async fn txn(&mut self, statements: &[String]) -> Result<(), QueryError> {
        for s in statements {
            if let QueryRun::Error { error } = self.run_from(s, 0, 1).await {
                return Err(error);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub async fn run(&mut self, sql: &str, fetch_size: usize) -> QueryRun {
        self.run_from(sql, 0, fetch_size).await
    }

    /// `run`, leaving out the first `skip` rows.
    pub async fn run_from(&mut self, sql: &str, skip: u64, fetch_size: usize) -> QueryRun {
        let outcome = match self {
            Session::Sqlite(c, stop) => {
                // Only requests made from here on are for this statement.
                let asked = stop.asked.load(Ordering::SeqCst);
                // Waits for a statement still being stopped, which must go on
                // seeing its own request.
                let _ = c.lock_handle().await;
                stop.before.store(asked, Ordering::SeqCst);
                sqlite::run_from(c, sql, skip, fetch_size).await
            }
            Session::Postgres(c) => postgres::run_from(c, sql, skip, fetch_size).await,
            Session::MySql(c) => mysql::run_from(c, sql, skip, fetch_size).await,
        };
        match outcome {
            Ok(result) => QueryRun::Ok { result },
            Err(error) => QueryRun::Error { error },
        }
    }
}

/// What a console does to its transaction. The front end never sends SQL: it
/// names one of these, so nothing but the statements below can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TxnAction {
    Begin,
    Commit,
    Rollback,
}

/// Isolation level for the next transaction (SQLite has only one, so it is ignored there).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Isolation {
    Default,
    ReadCommitted,
    RepeatableRead,
    Serializable,
}

impl Isolation {
    fn sql(self) -> Option<&'static str> {
        match self {
            Isolation::Default => None,
            Isolation::ReadCommitted => Some("READ COMMITTED"),
            Isolation::RepeatableRead => Some("REPEATABLE READ"),
            Isolation::Serializable => Some("SERIALIZABLE"),
        }
    }
}

/// The statements, in order, that carry out `action` on this kind of database.
pub fn txn_statements(
    driver: &crate::connection::config::Driver,
    action: TxnAction,
    iso: Isolation,
) -> Vec<String> {
    use crate::connection::config::Driver;
    match (action, driver) {
        (TxnAction::Commit, _) => vec!["COMMIT".into()],
        (TxnAction::Rollback, _) => vec!["ROLLBACK".into()],
        (TxnAction::Begin, Driver::Postgres) => vec![match iso.sql() {
            Some(l) => format!("BEGIN ISOLATION LEVEL {l}"),
            None => "BEGIN".into(),
        }],
        (TxnAction::Begin, Driver::Mysql) => {
            let mut v = Vec::new();
            if let Some(l) = iso.sql() {
                v.push(format!("SET TRANSACTION ISOLATION LEVEL {l}"));
            }
            v.push("START TRANSACTION".into());
            v
        }
        (TxnAction::Begin, _) => vec!["BEGIN".into()],
    }
}

/// Largest page of table data asked for in one go.
pub const MAX_PAGE_SIZE: i64 = 1000;

#[derive(Clone)]
pub enum Db {
    Sqlite(SqlitePool),
    Postgres(PgPool),
    MySql(MySqlPool),
    Mongo(mongo::Mongo),
    /// Behind an `Arc` because it holds the login and certificates, which would make every variant large.
    Redis(Arc<redisdb::Redis>),
}

/// What SQL-only operations say about a MongoDB or Redis data source.
pub fn not_sql() -> AppError {
    AppError::Invalid("This is not available for this kind of data source".into())
}

impl Db {
    pub async fn version(&self) -> AppResult<String> {
        match self {
            Db::Sqlite(p) => sqlite::version(p).await,
            Db::Postgres(p) => postgres::version(p).await,
            Db::MySql(p) => mysql::version(p).await,
            Db::Mongo(m) => m.version().await,
            Db::Redis(r) => r.version().await,
        }
    }

    pub async fn schema(&self) -> AppResult<Schema> {
        match self {
            Db::Sqlite(p) => sqlite::schema(p).await,
            Db::Postgres(p) => postgres::schema(p).await,
            Db::MySql(p) => mysql::schema(p).await,
            Db::Mongo(m) => m.schema().await,
            Db::Redis(r) => r.schema().await,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn page(
        &self,
        schema: &str,
        table: &str,
        sort: Option<&Sort>,
        offset: i64,
        limit: i64,
        known_total: Option<i64>,
        filter: Option<&str>,
    ) -> AppResult<Page> {
        match self {
            Db::Sqlite(p) => {
                sqlite::page(p, schema, table, sort, offset, limit, known_total, filter).await
            }
            Db::Postgres(p) => {
                postgres::page(p, schema, table, sort, offset, limit, known_total, filter).await
            }
            Db::MySql(p) => {
                mysql::page(p, schema, table, sort, offset, limit, known_total, filter).await
            }
            Db::Mongo(_) | Db::Redis(_) => Err(not_sql()),
        }
    }

    /// Every row of a table in one fixed order, handed to `sink` in chunks as
    /// they arrive, so nothing but one chunk is held in memory. One statement
    /// is one snapshot, so rows are neither repeated nor skipped.
    pub async fn stream_table(
        &self,
        schema: &str,
        table: &str,
        chunk: usize,
        sink: RowSink<'_>,
    ) -> AppResult<u64> {
        match self {
            Db::Sqlite(p) => sqlite::stream_table(p, schema, table, chunk, sink).await,
            Db::Postgres(p) => postgres::stream_table(p, schema, table, chunk, sink).await,
            Db::MySql(p) => mysql::stream_table(p, schema, table, chunk, sink).await,
            Db::Mongo(_) | Db::Redis(_) => Err(not_sql()),
        }
    }

    /// Run SQL typed by the user. Failures of the statement itself come back
    /// as `QueryRun::Error`; only a broken connection is an `Err`.
    pub async fn run(&self, sql: &str, fetch_size: usize) -> QueryRun {
        let outcome = match self {
            Db::Sqlite(p) => sqlite::run(p, sql, fetch_size).await,
            Db::Postgres(p) => postgres::run(p, sql, fetch_size).await,
            Db::MySql(p) => mysql::run(p, sql, fetch_size).await,
            Db::Mongo(_) | Db::Redis(_) => Err(QueryError::plain(not_sql().to_string())),
        };
        match outcome {
            Ok(result) => QueryRun::Ok { result },
            Err(error) => QueryRun::Error { error },
        }
    }

    /// Whether the server can parse one statement, found without running it.
    /// `Some` is a syntax error; anything else, including a check that could
    /// not be made, is `None`.
    pub async fn check_syntax(&self, sql: &str) -> Option<QueryError> {
        match self {
            Db::Sqlite(p) => sqlite::check(p, sql).await,
            Db::Postgres(p) => postgres::check(p, sql).await,
            Db::MySql(p) => mysql::check(p, sql).await,
            Db::Mongo(_) | Db::Redis(_) => None,
        }
    }

    /// A connection kept for one console, so `BEGIN`, `SET` and temporary
    /// tables last from one run to the next.
    /// A connection for one console. It is set up like any other from the pool
    /// and then taken out of it, so that consoles held open do not use up the
    /// connections that tables and exports need. Dropping it closes it, and
    /// with it any open transaction.
    pub async fn open_session(&self) -> AppResult<Session> {
        Ok(match self {
            Db::Sqlite(p) => {
                let mut conn = p.acquire().await?.detach();
                let stop = Arc::new(Stop::default());
                let asked = stop.clone();
                // Returning false interrupts the statement, which undoes it.
                conn.lock_handle()
                    .await?
                    .set_progress_handler(1000, move || !asked.raised());
                // The sample lives in memory only while a connection to it is
                // open, so the pool gets its own back before this one is used.
                drop(p.acquire().await?);
                Session::Sqlite(conn, stop)
            }
            Db::Postgres(p) => Session::Postgres(p.acquire().await?.detach()),
            Db::MySql(p) => Session::MySql(p.acquire().await?.detach()),
            Db::Mongo(_) | Db::Redis(_) => return Err(not_sql()),
        })
    }

    /// Ask the server to stop the statement a connection is running (the
    /// connection itself stays open). Used when a query hits its time limit or
    /// the user presses Stop; dropping the client side alone would leave the
    /// statement running on the server.
    pub async fn kill(&self, backend: i64) -> AppResult<()> {
        let Db::MySql(p) = self else {
            return self.cancel(backend).await;
        };
        // `KILL QUERY` ends only the statement a procedure is on, which then
        // carries on; closing its connection ends the procedure.
        let limit = p.options().get_acquire_timeout();
        let mut conn = within(limit, MySqlConnection::connect_with(&p.connect_options())).await?;
        sqlx::raw_sql(AssertSqlSafe(format!("KILL CONNECTION {backend}")))
            .execute(&mut conn)
            .await?;
        conn.close().await?;
        Ok(())
    }

    pub async fn cancel(&self, backend: i64) -> AppResult<()> {
        // On a connection of its own: the pool may be full of the very
        // statements that are making someone press Stop.
        match self {
            Db::Postgres(p) => {
                let limit = p.options().get_acquire_timeout();
                let mut conn =
                    within(limit, PgConnection::connect_with(&p.connect_options())).await?;
                sqlx::query("SELECT pg_cancel_backend($1::int4)")
                    .bind(i32::try_from(backend).unwrap_or(0))
                    .execute(&mut conn)
                    .await?;
                conn.close().await?;
            }
            Db::MySql(p) => {
                let limit = p.options().get_acquire_timeout();
                let mut conn =
                    within(limit, MySqlConnection::connect_with(&p.connect_options())).await?;
                // KILL takes no bind parameter; the id is a number we read from the server.
                sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                    "KILL QUERY {}",
                    backend.max(0)
                )))
                .execute(&mut conn)
                .await?;
                conn.close().await?;
            }
            Db::Sqlite(_) | Db::Mongo(_) | Db::Redis(_) => {}
        }
        Ok(())
    }

    pub async fn ping(&self) -> AppResult<()> {
        match self {
            Db::Sqlite(p) => sqlx::query("SELECT 1").execute(p).await.map(|_| ()),
            Db::Postgres(p) => sqlx::query("SELECT 1").execute(p).await.map(|_| ()),
            Db::MySql(p) => sqlx::query("SELECT 1").execute(p).await.map(|_| ()),
            Db::Mongo(m) => return m.ping().await,
            Db::Redis(r) => return r.ping().await,
        }
        .map_err(AppError::from)
    }

    pub async fn close(&self) {
        match self {
            Db::Sqlite(p) => p.close().await,
            Db::Postgres(p) => p.close().await,
            Db::MySql(p) => p.close().await,
            Db::Mongo(m) => m.close().await,
            Db::Redis(r) => r.close().await,
        }
    }
}

/// The most a statement's result may weigh before the rest is left out and
/// the result is marked truncated, so the data sent to the window stays bounded.
pub const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;

/// About how much a row weighs on its way to the window.
pub fn row_bytes(row: &[serde_json::Value]) -> usize {
    use serde_json::Value;
    row.iter()
        .map(|v| match v {
            Value::String(s) => s.len() + 2,
            Value::Null => 4,
            other => other.to_string().len(),
        })
        .sum()
}

/// Where `stream_table` puts each chunk of rows. Returning an error stops the read.
pub type RowSink<'a> = &'a mut (dyn FnMut(&[Vec<serde_json::Value>]) -> AppResult<()> + Send);

/// The ` WHERE (...)` for a filter typed above the grid, or nothing for a blank one.
/// It must be one expression (no `;`, no comments, balanced quotes and brackets), so it
/// cannot end the statement it sits in. It goes on its own lines inside the brackets.
pub fn where_clause(filter: Option<&str>) -> AppResult<String> {
    let f = filter.map(str::trim).unwrap_or("");
    if f.is_empty() {
        return Ok(String::new());
    }
    if f.len() > 4000 {
        return Err(AppError::Invalid("The filter is too long".into()));
    }
    change::check_fragment("The filter", f)?;
    Ok(format!(" WHERE (\n{f}\n)"))
}

/// `ORDER BY` for a table page: the sort the caller asked for (checked against
/// the table's real columns first), then `tie_break`, so that two pages never
/// overlap and none is skipped. `quote` is the driver's identifier quoting;
/// `tie_break` holds already-quoted expressions (primary key columns, or a
/// row id when there is no key). With no sort and no tie-break the order is
/// whatever the database returns, which is the best a keyless view can do.
pub fn order_clause(
    columns: &[ColumnInfo],
    sort: Option<&Sort>,
    quote: fn(&str) -> String,
    tie_break: &[String],
) -> AppResult<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(s) = sort {
        if !columns.iter().any(|c| c.name == s.column) {
            return Err(AppError::UnknownColumn(s.column.clone()));
        }
        let dir = match s.dir {
            SortDir::Asc => "ASC",
            SortDir::Desc => "DESC",
        };
        parts.push(format!("{} {}", quote(&s.column), dir));
    }
    let sorted_on = sort.map(|s| quote(&s.column));
    for t in tie_break {
        if sorted_on.as_ref() != Some(t) {
            parts.push(t.clone());
        }
    }
    if parts.is_empty() {
        Ok(String::new())
    } else {
        Ok(format!(" ORDER BY {}", parts.join(", ")))
    }
}

/// Every column, quoted: the last-resort tie-break for a table with no key.
pub fn all_columns_tie_break(columns: &[ColumnInfo], quote: fn(&str) -> String) -> Vec<String> {
    columns.iter().map(|c| quote(&c.name)).collect()
}

pub fn clamp_paging(offset: i64, limit: i64) -> (i64, i64) {
    (offset.max(0), limit.clamp(1, MAX_PAGE_SIZE))
}

/// Connecting outside a pool has no time limit of its own.
async fn within<T>(
    limit: std::time::Duration,
    connect: impl std::future::Future<Output = Result<T, sqlx::Error>>,
) -> AppResult<T> {
    match tokio::time::timeout(limit, connect).await {
        Ok(connected) => Ok(connected?),
        Err(_) => Err(AppError::from(sqlx::Error::PoolTimedOut)),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/db/db.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/db/db_txn.rs"]
mod txn_tests;
