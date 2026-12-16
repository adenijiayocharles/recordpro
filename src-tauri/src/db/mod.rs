//! Database layer. Each driver module has the same functions; `Db` picks one.
//! Table data and editor results use the same row format, so one grid shows both.

pub mod change;
pub mod detail;
pub mod edit;
pub mod mongo;
pub mod mysql;
pub mod postgres;
pub mod query_error;
pub mod sample;
pub mod sqlite;

use serde::{Deserialize, Serialize};
use sqlx::{MySqlPool, PgPool, SqlitePool};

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

/// One pinned connection. Closed, not returned to the pool, when it is
/// dropped, so an open transaction or a changed setting cannot leak to the
/// next user of the pool.
pub enum Session {
    Sqlite(sqlx::pool::PoolConnection<sqlx::Sqlite>),
    Postgres(sqlx::pool::PoolConnection<sqlx::Postgres>),
    MySql(sqlx::pool::PoolConnection<sqlx::MySql>),
}

impl Session {
    #[cfg(test)]
    pub async fn run(&mut self, sql: &str, fetch_size: usize) -> QueryRun {
        self.run_from(sql, 0, fetch_size).await
    }

    /// `run`, leaving out the first `skip` rows.
    pub async fn run_from(&mut self, sql: &str, skip: u64, fetch_size: usize) -> QueryRun {
        let outcome = match self {
            Session::Sqlite(c) => sqlite::run_from(c, sql, skip, fetch_size).await,
            Session::Postgres(c) => postgres::run_from(c, sql, skip, fetch_size).await,
            Session::MySql(c) => mysql::run_from(c, sql, skip, fetch_size).await,
        };
        match outcome {
            Ok(result) => QueryRun::Ok { result },
            Err(error) => QueryRun::Error { error },
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        match self {
            Session::Sqlite(c) => c.close_on_drop(),
            Session::Postgres(c) => c.close_on_drop(),
            Session::MySql(c) => c.close_on_drop(),
        }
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
}

/// What SQL-only operations say about a MongoDB data source.
pub fn not_sql() -> AppError {
    AppError::Invalid("This is not available for MongoDB".into())
}

impl Db {
    pub async fn version(&self) -> AppResult<String> {
        match self {
            Db::Sqlite(p) => sqlite::version(p).await,
            Db::Postgres(p) => postgres::version(p).await,
            Db::MySql(p) => mysql::version(p).await,
            Db::Mongo(m) => m.version().await,
        }
    }

    pub async fn schema(&self) -> AppResult<Schema> {
        match self {
            Db::Sqlite(p) => sqlite::schema(p).await,
            Db::Postgres(p) => postgres::schema(p).await,
            Db::MySql(p) => mysql::schema(p).await,
            Db::Mongo(m) => m.schema().await,
        }
    }

    pub async fn page(
        &self,
        schema: &str,
        table: &str,
        sort: Option<&Sort>,
        offset: i64,
        limit: i64,
    ) -> AppResult<Page> {
        match self {
            Db::Sqlite(p) => sqlite::page(p, schema, table, sort, offset, limit).await,
            Db::Postgres(p) => postgres::page(p, schema, table, sort, offset, limit).await,
            Db::MySql(p) => mysql::page(p, schema, table, sort, offset, limit).await,
            Db::Mongo(_) => Err(not_sql()),
        }
    }

    /// Run SQL typed by the user. Failures of the statement itself come back
    /// as `QueryRun::Error`; only a broken connection is an `Err`.
    pub async fn run(&self, sql: &str, fetch_size: usize) -> QueryRun {
        let outcome = match self {
            Db::Sqlite(p) => sqlite::run(p, sql, fetch_size).await,
            Db::Postgres(p) => postgres::run(p, sql, fetch_size).await,
            Db::MySql(p) => mysql::run(p, sql, fetch_size).await,
            Db::Mongo(_) => Err(QueryError::plain(not_sql().to_string())),
        };
        match outcome {
            Ok(result) => QueryRun::Ok { result },
            Err(error) => QueryRun::Error { error },
        }
    }

    /// A connection kept for one console, so `BEGIN`, `SET` and temporary
    /// tables last from one run to the next.
    pub async fn open_session(&self) -> AppResult<Session> {
        Ok(match self {
            Db::Sqlite(p) => Session::Sqlite(p.acquire().await?),
            Db::Postgres(p) => Session::Postgres(p.acquire().await?),
            Db::MySql(p) => Session::MySql(p.acquire().await?),
            Db::Mongo(_) => return Err(not_sql()),
        })
    }

    pub async fn ping(&self) -> AppResult<()> {
        match self {
            Db::Sqlite(p) => sqlx::query("SELECT 1").execute(p).await.map(|_| ()),
            Db::Postgres(p) => sqlx::query("SELECT 1").execute(p).await.map(|_| ()),
            Db::MySql(p) => sqlx::query("SELECT 1").execute(p).await.map(|_| ()),
            Db::Mongo(m) => return m.ping().await,
        }
        .map_err(AppError::from)
    }

    pub async fn close(&self) {
        match self {
            Db::Sqlite(p) => p.close().await,
            Db::Postgres(p) => p.close().await,
            Db::MySql(p) => p.close().await,
            Db::Mongo(m) => m.close().await,
        }
    }
}

/// `ORDER BY` for a sort the caller asked for, checked against the table's
/// real columns first. `quote` is the driver's identifier quoting.
pub fn order_clause(
    columns: &[ColumnInfo],
    sort: Option<&Sort>,
    quote: fn(&str) -> String,
) -> AppResult<String> {
    let Some(s) = sort else {
        return Ok(String::new());
    };
    if !columns.iter().any(|c| c.name == s.column) {
        return Err(AppError::UnknownColumn(s.column.clone()));
    }
    let dir = match s.dir {
        SortDir::Asc => "ASC",
        SortDir::Desc => "DESC",
    };
    Ok(format!(" ORDER BY {} {}", quote(&s.column), dir))
}

pub fn clamp_paging(offset: i64, limit: i64) -> (i64, i64) {
    (offset.max(0), limit.clamp(1, MAX_PAGE_SIZE))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols(names: &[&str]) -> Vec<ColumnInfo> {
        names
            .iter()
            .map(|n| ColumnInfo::result((*n).into(), String::new()))
            .collect()
    }

    #[test]
    fn order_clause_only_accepts_real_columns() {
        let q = |s: &str| format!("\"{s}\"");
        let sort = |c: &str| Sort {
            column: c.into(),
            dir: SortDir::Desc,
        };
        assert_eq!(order_clause(&cols(&["a"]), None, q).unwrap(), "");
        assert_eq!(
            order_clause(&cols(&["a"]), Some(&sort("a")), q).unwrap(),
            " ORDER BY \"a\" DESC"
        );
        assert!(matches!(
            order_clause(&cols(&["a"]), Some(&sort("a\"; DROP TABLE t; --")), q),
            Err(AppError::UnknownColumn(_))
        ));
    }

    #[test]
    fn paging_is_clamped() {
        assert_eq!(clamp_paging(-5, 0), (0, 1));
        assert_eq!(clamp_paging(10, 5000), (10, MAX_PAGE_SIZE));
    }

    #[test]
    fn query_run_serialises_with_a_status_tag() {
        let run = QueryRun::Error {
            error: QueryError::plain("boom"),
        };
        let json = serde_json::to_value(&run).unwrap();
        assert_eq!(json["status"], "error");
        assert_eq!(json["error"]["message"], "boom");
        let ok = QueryRun::Ok {
            result: QueryResult {
                columns: vec![],
                rows: vec![],
                truncated: false,
                pageable: false,
                affected: Some(2),
                elapsed_ms: 3,
            },
        };
        assert_eq!(serde_json::to_value(&ok).unwrap()["status"], "ok");
    }
}
