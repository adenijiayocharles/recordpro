use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::Value;
use sqlx::mysql::{
    MySqlConnectOptions, MySqlDatabaseError, MySqlPool, MySqlPoolOptions, MySqlRow, MySqlSslMode,
};
use sqlx::{
    AssertSqlSafe, Column, Either, Executor, Row, SqlSafeStr, Statement, TypeInfo, ValueRef,
};

use crate::db::{
    ColumnInfo, Page, QueryError, QueryResult, Schema, SchemaInfo, Sort, TableInfo, TableKind,
    all_columns_tie_break, clamp_paging, order_clause, query_error, where_clause,
};
use crate::connection::config::{ConnectionConfig, SslMode};
use crate::error::{AppError, AppResult};
use crate::connection::tunnel::expand_home;

fn ssl_mode(cfg: &ConnectionConfig) -> MySqlSslMode {
    if !cfg.ssl.enabled {
        return MySqlSslMode::Disabled;
    }
    match cfg.ssl.mode {
        SslMode::Disable => MySqlSslMode::Disabled,
        SslMode::Prefer => MySqlSslMode::Preferred,
        SslMode::Require => MySqlSslMode::Required,
        SslMode::VerifyCa => MySqlSslMode::VerifyCa,
        SslMode::VerifyFull => MySqlSslMode::VerifyIdentity,
    }
}

/// SQL run on every new connection: the options from the Advanced tab, then the
/// user's own script. Time zone names were validated when the config was.
pub fn session_script(cfg: &ConnectionConfig) -> String {
    let mut script = String::new();
    if let Some(tz) = &cfg.advanced.time_zone {
        script.push_str(&format!("SET time_zone = '{}';\n", tz.replace('\'', "")));
    }
    // Row edits double backslashes inside string literals, which is only right
    // while this mode is off.
    script.push_str("SET SESSION sql_mode = REPLACE(@@sql_mode, 'NO_BACKSLASH_ESCAPES', '');\n");
    if cfg.advanced.read_only {
        script.push_str("SET SESSION TRANSACTION READ ONLY;\n");
    }
    script.push_str(&cfg.advanced.on_connect);
    script
}

pub async fn connect(
    cfg: &ConnectionConfig,
    password: Option<&str>,
    tunnel_port: Option<u16>,
) -> AppResult<MySqlPool> {
    let (host, port) = match tunnel_port {
        Some(p) => ("127.0.0.1".to_string(), p),
        None => (cfg.host.clone(), cfg.port),
    };
    let mut options = MySqlConnectOptions::new()
        .host(&host)
        .port(port)
        .username(&cfg.user)
        .ssl_mode(ssl_mode(cfg));
    if !cfg.database.is_empty() {
        options = options.database(&cfg.database);
    }
    if let Some(pw) = password {
        options = options.password(pw);
    }
    if cfg.ssl.enabled {
        if let Some(ca) = cfg.ssl.ca_cert.as_deref().filter(|s| !s.trim().is_empty()) {
            options = options.ssl_ca(expand_home(ca));
        }
        if let Some(cert) = cfg
            .ssl
            .client_cert
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            options = options.ssl_client_cert(expand_home(cert));
        }
        if let Some(key) = cfg
            .ssl
            .client_key
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            options = options.ssl_client_key(expand_home(key));
        }
    }

    let script = session_script(cfg);
    // sqlx retries a connection whose setup failed until the pool times out, and
    // then only says "pool timed out"; keep the real error to report instead.
    let setup_error: std::sync::Arc<std::sync::Mutex<Option<String>>> = Default::default();
    let setup_seen = setup_error.clone();
    let pool = MySqlPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(
            cfg.advanced.connect_timeout_secs.max(1),
        ))
        .test_before_acquire(cfg.advanced.reconnect)
        .after_connect(move |conn, _meta| {
            let script = script.clone();
            let setup_seen = setup_seen.clone();
            Box::pin(async move {
                if !script.trim().is_empty() {
                    // The user's own setup SQL for their own session.
                    if let Err(e) = sqlx::raw_sql(AssertSqlSafe(script))
                        .execute(&mut *conn)
                        .await
                    {
                        let mut seen = setup_seen.lock().unwrap_or_else(|p| p.into_inner());
                        seen.get_or_insert_with(|| e.to_string());
                        return Err(e);
                    }
                }
                Ok(())
            })
        })
        .connect_with(options)
        .await
        .map_err(|e| {
            let seen = setup_error.lock().unwrap_or_else(|p| p.into_inner()).take();
            match seen {
                Some(msg) => AppError::Invalid(format!("The \"Session setup SQL\" failed: {msg}")),
                None => e.into(),
            }
        })?;
    Ok(pool)
}

pub async fn version(pool: &MySqlPool) -> AppResult<String> {
    Ok(sqlx::query("SELECT CAST(VERSION() AS CHAR)")
        .fetch_one(pool)
        .await?
        .try_get(0)?)
}

/// In MySQL a "schema" is a database. With one selected only that one is
/// shown; with none selected every database except the system ones is.
const SCOPE: &str = "((DATABASE() IS NOT NULL AND {col} = DATABASE()) \
                      OR (DATABASE() IS NULL AND {col} NOT IN ('mysql', 'sys', 'information_schema', 'performance_schema')))";

fn scoped(col: &str) -> String {
    SCOPE.replace("{col}", col)
}

pub async fn schema(pool: &MySqlPool) -> AppResult<Schema> {
    let database: Option<String> = sqlx::query("SELECT CAST(DATABASE() AS CHAR)")
        .fetch_one(pool)
        .await?
        .try_get(0)?;

    let table_rows = sqlx::query(AssertSqlSafe(format!(
        "SELECT CAST(TABLE_SCHEMA AS CHAR), CAST(TABLE_NAME AS CHAR), CAST(TABLE_TYPE AS CHAR) \
         FROM information_schema.TABLES WHERE {} ORDER BY 1, 2",
        scoped("TABLE_SCHEMA")
    )))
    .fetch_all(pool)
    .await?;
    let column_rows = sqlx::query(AssertSqlSafe(format!(
        "SELECT CAST(TABLE_SCHEMA AS CHAR), CAST(TABLE_NAME AS CHAR), CAST(COLUMN_NAME AS CHAR), \
                CAST(COLUMN_TYPE AS CHAR), IS_NULLABLE = 'NO', COLUMN_KEY = 'PRI' \
         FROM information_schema.COLUMNS WHERE {} ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION",
        scoped("TABLE_SCHEMA")
    )))
    .fetch_all(pool)
    .await?;
    let fk_rows = sqlx::query(AssertSqlSafe(format!(
        "SELECT DISTINCT CAST(TABLE_SCHEMA AS CHAR), CAST(TABLE_NAME AS CHAR), CAST(COLUMN_NAME AS CHAR) \
         FROM information_schema.KEY_COLUMN_USAGE WHERE REFERENCED_TABLE_NAME IS NOT NULL AND {}",
        scoped("TABLE_SCHEMA")
    )))
    .fetch_all(pool)
    .await?;
    let mut fks: Vec<(String, String, String)> = Vec::new();
    for r in &fk_rows {
        fks.push((r.try_get(0)?, r.try_get(1)?, r.try_get(2)?));
    }

    let mut schemas: Vec<SchemaInfo> = Vec::new();
    for r in &table_rows {
        let (sname, tname, ttype): (String, String, String) =
            (r.try_get(0)?, r.try_get(1)?, r.try_get(2)?);
        let kind = if ttype.contains("VIEW") {
            TableKind::View
        } else {
            TableKind::Table
        };
        let idx = match schemas.iter().position(|s| s.name == sname) {
            Some(i) => i,
            None => {
                schemas.push(SchemaInfo {
                    name: sname,
                    tables: vec![],
                });
                schemas.len() - 1
            }
        };
        schemas[idx].tables.push(TableInfo {
            name: tname,
            kind,
            columns: vec![],
            documents: None,
        });
    }
    // The database in use appears even when it has no tables.
    if let Some(db) = &database
        && !schemas.iter().any(|s| &s.name == db)
    {
        schemas.push(SchemaInfo {
            name: db.clone(),
            tables: vec![],
        });
    }
    for r in &column_rows {
        let (sname, tname, cname): (String, String, String) =
            (r.try_get(0)?, r.try_get(1)?, r.try_get(2)?);
        let column = ColumnInfo {
            data_type: r.try_get(3)?,
            not_null: r.try_get::<i64, _>(4)? != 0,
            primary_key: r.try_get::<i64, _>(5)? != 0,
            foreign_key: fks
                .iter()
                .any(|(s, t, c)| *s == sname && *t == tname && *c == cname),
            name: cname,
        };
        if let Some(table) = schemas
            .iter_mut()
            .find(|s| s.name == sname)
            .and_then(|s| s.tables.iter_mut().find(|t| t.name == tname))
        {
            table.columns.push(column);
        }
    }
    Ok(Schema {
        version: version(pool).await?,
        database: database.unwrap_or_default(),
        schemas,
    })
}

async fn table_columns(pool: &MySqlPool, schema: &str, table: &str) -> AppResult<Vec<ColumnInfo>> {
    let rows = sqlx::query(
        "SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), IS_NULLABLE = 'NO' \
         FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Err(AppError::UnknownTable(format!("{schema}.{table}")));
    }
    rows.iter()
        .map(|r| {
            Ok(ColumnInfo {
                name: r.try_get(0)?,
                data_type: r.try_get(1)?,
                not_null: r.try_get::<i64, _>(2)? != 0,
                primary_key: false,
                foreign_key: false,
            })
        })
        .collect()
}

/// What fixes the row order of a table: its primary key, else every column
/// (InnoDB's hidden row id cannot be named).
async fn tie_break(
    pool: &MySqlPool,
    schema: &str,
    table: &str,
    cols: &[ColumnInfo],
) -> AppResult<Vec<String>> {
    let key: Vec<String> = sqlx::query(
        "SELECT CAST(COLUMN_NAME AS CHAR) FROM information_schema.STATISTICS \
         WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? AND INDEX_NAME = 'PRIMARY' \
         ORDER BY SEQ_IN_INDEX",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|r| r.try_get::<String, _>(0).map(|n| quote_ident(&n)))
    .collect::<Result<_, _>>()?;
    Ok(if key.is_empty() {
        all_columns_tie_break(cols, quote_ident)
    } else {
        key
    })
}

/// See `sqlite::page` for why `AssertSqlSafe` is sound here.
#[allow(clippy::too_many_arguments)]
pub async fn page(
    pool: &MySqlPool,
    schema: &str,
    table: &str,
    sort: Option<&Sort>,
    offset: i64,
    limit: i64,
    known_total: Option<i64>,
    filter: Option<&str>,
) -> AppResult<Page> {
    let cols = table_columns(pool, schema, table).await?;
    let tie_break = tie_break(pool, schema, table, &cols).await?;
    let order = order_clause(&cols, sort, quote_ident, &tie_break)?;
    let (offset, limit) = clamp_paging(offset, limit);
    let wher = where_clause(filter)?;
    let qualified = format!("{}.{}", quote_ident(schema), quote_ident(table));

    // A count of every row is the slow part of a big table, so a page turn reuses the
    // count the caller already has. Reload and every write ask for a fresh one.
    let total: i64 = match known_total {
        Some(t) if t >= 0 => t,
        _ => sqlx::query(AssertSqlSafe(format!(
            "SELECT count(*) FROM {qualified}{wher}"
        )))
        .fetch_one(pool)
        .await?
        .try_get(0)?,
    };
    let rows = sqlx::raw_sql(AssertSqlSafe(format!(
        "SELECT * FROM {qualified}{wher}{order} LIMIT {limit} OFFSET {offset}"
    )))
    .fetch_all(pool)
    .await?;
    Ok(Page {
        rows: rows.iter().map(row_values).collect(),
        total,
    })
}

/// Every row of a table in a fixed order, chunk by chunk. See `Db::stream_table`.
pub async fn stream_table(
    pool: &MySqlPool,
    schema: &str,
    table: &str,
    chunk: usize,
    sink: crate::db::RowSink<'_>,
) -> AppResult<u64> {
    let cols = table_columns(pool, schema, table).await?;
    let tie_break = tie_break(pool, schema, table, &cols).await?;
    let order = order_clause(&cols, None, quote_ident, &tie_break)?;
    let qualified = format!("{}.{}", quote_ident(schema), quote_ident(table));
    let sql = format!("SELECT * FROM {qualified}{order}");
    let mut stream = sqlx::raw_sql(AssertSqlSafe(sql)).fetch(pool);
    let (mut buf, mut total) = (Vec::with_capacity(chunk.min(1000)), 0u64);
    while let Some(row) = stream.next().await {
        buf.push(row_values(&row?));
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

/// Run SQL typed by the user, over the text protocol so that every value
/// arrives as text.
pub async fn run(
    pool: &MySqlPool,
    sql: &str,
    fetch_size: usize,
) -> Result<QueryResult, QueryError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| QueryError::plain(e.to_string()))?;
    run_on(&mut conn, sql, fetch_size).await
}

/// Run on one given connection, so a pinned session keeps its transaction and settings.
pub async fn run_on(
    conn: &mut sqlx::MySqlConnection,
    sql: &str,
    fetch_size: usize,
) -> Result<QueryResult, QueryError> {
    run_from(conn, sql, 0, fetch_size).await
}

/// `run_on`, leaving out the first `skip` rows: a later page of the same query.
/// The statement runs again, so callers only ask this of plain reads.
pub async fn run_from(
    conn: &mut sqlx::MySqlConnection,
    sql: &str,
    skip: u64,
    fetch_size: usize,
) -> Result<QueryResult, QueryError> {
    let started = Instant::now();
    let mut stream = sqlx::raw_sql(AssertSqlSafe(sql.to_string())).fetch_many(&mut *conn);

    let mut columns: Vec<ColumnInfo> = Vec::new();
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut skipped = 0;
    let mut bytes = 0usize;
    let mut affected: Option<u64> = None;
    let mut saw_result = false;

    while let Some(item) = stream.next().await {
        match item.map_err(|e| to_query_error(e, sql))? {
            Either::Left(done) => {
                saw_result = true;
                affected = Some(affected.unwrap_or(0) + done.rows_affected());
            }
            Either::Right(row) => {
                if columns.is_empty() {
                    columns = result_columns(&row);
                }
                if skipped < skip {
                    skipped += 1;
                    continue;
                }
                let values = row_values(&row);
                bytes += crate::db::row_bytes(&values);
                // Stop at the row count, or at the byte cap (always keeping one row).
                if rows.len() >= fetch_size || (bytes > crate::db::MAX_RESULT_BYTES && !rows.is_empty())
                {
                    truncated = true;
                    break;
                }
                rows.push(values);
            }
        }
    }
    drop(stream);

    if columns.is_empty() && rows.is_empty() && saw_result {
        // Not every statement can be prepared; for those there is nothing to learn.
        if let Ok(prepared) = (&mut *conn)
            .prepare(AssertSqlSafe(sql.to_string()).into_sql_str())
            .await
        {
            columns = prepared
                .columns()
                .iter()
                .map(|c| ColumnInfo::result(c.name().to_string(), c.type_info().name().to_string()))
                .collect();
        }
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

fn result_columns(row: &MySqlRow) -> Vec<ColumnInfo> {
    row.columns()
        .iter()
        .map(|c| ColumnInfo::result(c.name().to_string(), c.type_info().name().to_string()))
        .collect()
}

fn to_query_error(e: sqlx::Error, sql: &str) -> QueryError {
    match &e {
        sqlx::Error::Database(db) => {
            let my = db.try_downcast_ref::<MySqlDatabaseError>();
            QueryError {
                message: db.message().to_string(),
                code: my
                    .map(|m| m.number().to_string())
                    .or_else(|| db.code().map(|c| c.to_string())),
                position: query_error::mysql_position(db.message(), sql),
                hint: None,
            }
        }
        other => QueryError::plain(other.to_string()),
    }
}

fn row_values(row: &MySqlRow) -> Vec<Value> {
    (0..row.len()).map(|i| cell(row, i)).collect()
}

fn cell(row: &MySqlRow, i: usize) -> Value {
    match row.try_get_raw(i) {
        Ok(raw) if raw.is_null() => return Value::Null,
        Err(_) => return Value::Null,
        Ok(_) => {}
    }
    let type_name = row.column(i).type_info().name();
    let binary = type_name.contains("BLOB") || type_name.contains("BINARY");
    if !binary && let Ok(text) = row.try_get_unchecked::<String, _>(i) {
        return Value::String(text);
    }
    match row.try_get_unchecked::<Vec<u8>, _>(i) {
        Ok(bytes) => Value::String(format!("<binary {} bytes>", bytes.len())),
        Err(_) => Value::Null,
    }
}

pub fn quote_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::config::Driver;
    use serde_json::json;

    #[test]
    fn quoting_doubles_backticks() {
        assert_eq!(quote_ident("a`b"), "`a``b`");
        assert_eq!(
            quote_ident("x`; DROP TABLE t; --"),
            "`x``; DROP TABLE t; --`"
        );
    }

    fn base() -> ConnectionConfig {
        let mut c = ConnectionConfig::sqlite("i".into(), "n".into(), "f".into());
        c.driver = Driver::Mysql;
        c
    }

    #[test]
    fn session_script_combines_options_and_the_users_own_sql() {
        let mut c = base();
        let no_backslash_mode =
            "SET SESSION sql_mode = REPLACE(@@sql_mode, 'NO_BACKSLASH_ESCAPES', '');\n";
        assert_eq!(session_script(&c), no_backslash_mode);
        c.advanced.time_zone = Some("Europe/London".into());
        c.advanced.read_only = true;
        c.advanced.on_connect = "SET sql_mode = '';".into();
        assert_eq!(
            session_script(&c),
            format!(
                "SET time_zone = 'Europe/London';\n{no_backslash_mode}SET SESSION TRANSACTION READ ONLY;\nSET sql_mode = '';"
            )
        );
    }

    #[test]
    fn a_quote_in_a_time_zone_cannot_break_out() {
        let mut c = base();
        c.advanced.time_zone = Some("UTC'; DROP TABLE x; --".into());
        assert!(!session_script(&c).contains("UTC'"));
    }

    #[test]
    fn ssl_modes_map_and_unchecked_means_off() {
        let mut c = base();
        assert!(matches!(ssl_mode(&c), MySqlSslMode::Disabled));
        c.ssl.enabled = true;
        c.ssl.mode = SslMode::VerifyFull;
        assert!(matches!(ssl_mode(&c), MySqlSslMode::VerifyIdentity));
    }

    // The tests below need a real server. Set RECORDPRO_TEST_MYSQL_HOST (and
    // optionally _PORT, _USER, _PASSWORD, _DB); without it they pass trivially.

    fn live_config() -> Option<ConnectionConfig> {
        let host = std::env::var("RECORDPRO_TEST_MYSQL_HOST").ok()?;
        let var = |k: &str, d: &str| {
            std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
        };
        let mut c = base();
        c.file = None;
        c.host = host;
        c.port = var("PORT", "3306").parse().unwrap();
        c.user = var("USER", "root");
        c.database = var("DB", "rp_test");
        Some(c)
    }

    fn password() -> Option<String> {
        std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
    }

    async fn live() -> Option<MySqlPool> {
        let cfg = live_config()?;
        let pool = connect(&cfg, password().as_deref(), None)
            .await
            .expect("connect to the test server");
        for sql in [
            "DROP TABLE IF EXISTS child",
            "DROP VIEW IF EXISTS labels",
            "DROP TABLE IF EXISTS parent",
            "CREATE TABLE parent (id BIGINT PRIMARY KEY, label VARCHAR(20) NOT NULL, amount DECIMAL(12,2), made DATETIME, flag TINYINT(1), doc JSON, raw BLOB)",
            "CREATE TABLE child (id INT AUTO_INCREMENT PRIMARY KEY, parent_id BIGINT, note TEXT, FOREIGN KEY (parent_id) REFERENCES parent(id))",
            "CREATE VIEW labels AS SELECT label FROM parent",
            "INSERT INTO parent VALUES (1, 'b', 1234.50, '2024-03-01 10:00:00', 1, '{\"k\": [1, 2]}', 0x0102), \
               (2, 'a', NULL, NULL, 0, NULL, NULL), (9007199254740993, 'c', 0.10, NULL, NULL, NULL, NULL)",
        ] {
            sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        Some(pool)
    }

    #[tokio::test]
    async fn live_schema_lists_tables_views_and_keys() {
        let Some(pool) = live().await else { return };
        let s = schema(&pool).await.unwrap();
        assert_eq!(s.database, "rp_test");
        assert_eq!(s.schemas.len(), 1);
        let tables = &s.schemas[0].tables;
        let parent = tables.iter().find(|t| t.name == "parent").unwrap();
        assert!(parent.columns[0].primary_key && parent.columns[0].not_null);
        assert_eq!(parent.columns[0].data_type, "bigint");
        assert_eq!(parent.columns[2].data_type, "decimal(12,2)");
        let child = tables.iter().find(|t| t.name == "child").unwrap();
        assert!(
            child
                .columns
                .iter()
                .find(|c| c.name == "parent_id")
                .unwrap()
                .foreign_key
        );
        assert_eq!(
            tables.iter().find(|t| t.name == "labels").unwrap().kind,
            TableKind::View
        );
        assert!(!s.version.is_empty());
    }

    #[tokio::test]
    async fn live_a_read_only_transaction_cannot_be_switched_back_inside() {
        let Some(pool) = live().await else { return };
        let mut conn = pool.acquire().await.unwrap();
        let mut run = async |sql: &str| run_from(&mut conn, sql, 0, 10).await;
        assert!(run("START TRANSACTION READ ONLY").await.is_ok());
        // Neither a write nor a switch to READ WRITE gets through.
        assert!(
            run("INSERT INTO parent (id, label) VALUES (77, 'x')")
                .await
                .is_err()
        );
        assert!(run("SET TRANSACTION READ WRITE").await.is_err());
        assert!(
            run("START TRANSACTION READ WRITE").await.is_ok(),
            "this ends the old transaction, which the app's checks refuse"
        );
        assert!(run("ROLLBACK").await.is_ok());
        let seen = run("SELECT count(*) FROM parent WHERE id = 77")
            .await
            .unwrap();
        assert_eq!(seen.rows[0][0], json!("0"));
    }

    #[tokio::test]
    async fn live_a_running_statement_can_be_stopped_and_the_session_reused() {
        let Some(pool) = live().await else { return };
        let db = crate::db::Db::MySql(pool);
        let mut session = db.open_session().await.unwrap();
        let backend = session.backend_id().await.expect("a connection id");
        let started = std::time::Instant::now();
        let stopper = {
            let db = db.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                db.cancel(backend).await.unwrap();
            })
        };
        let _ = session.run("SELECT SLEEP(20)", 10).await;
        stopper.await.unwrap();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the statement kept running for {:?}",
            started.elapsed()
        );
        // The same connection still works afterwards.
        match session.run("SELECT 1", 10).await {
            crate::db::QueryRun::Ok { result } => assert_eq!(result.rows[0][0], json!("1")),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn live_streams_a_table_in_key_order() {
        let Some(pool) = live().await else { return };
        let mut ids = Vec::new();
        let n = stream_table(&pool, "rp_test", "parent", 2, &mut |rows| {
            ids.extend(rows.iter().map(|r| r[0].clone()));
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(n, 3);
        assert_eq!(ids, [json!("1"), json!("2"), json!("9007199254740993")]);
    }

    #[tokio::test]
    async fn live_unsorted_pages_follow_the_primary_key() {
        let Some(pool) = live().await else { return };
        for sql in [
            "DROP TABLE IF EXISTS keyed",
            "DROP TABLE IF EXISTS loose",
            "CREATE TABLE keyed (k VARCHAR(5) PRIMARY KEY, v INT)",
            "INSERT INTO keyed VALUES ('c', 1), ('a', 2), ('b', 3)",
            "CREATE TABLE loose (v VARCHAR(5), w INT)",
            "INSERT INTO loose VALUES ('z', 1), ('x', 2), ('y', 3)",
        ] {
            sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        let first =
            |p: &crate::db::Page| p.rows.iter().map(|r| r[0].clone()).collect::<Vec<_>>();
        let p = page(&pool, "rp_test", "keyed", None, 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(first(&p), [json!("a"), json!("b"), json!("c")]);
        let mut seen = Vec::new();
        for off in 0..3 {
            let p = page(&pool, "rp_test", "keyed", None, off, 1, None, None)
                .await
                .unwrap();
            seen.extend(first(&p));
        }
        assert_eq!(seen, [json!("a"), json!("b"), json!("c")]);
        // No key: every column decides, so the order is still fixed.
        let p = page(&pool, "rp_test", "loose", None, 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(first(&p), [json!("x"), json!("y"), json!("z")]);
    }

    #[tokio::test]
    async fn live_page_sorts_pages_and_rejects_bad_names() {
        let Some(pool) = live().await else { return };
        let asc = Sort {
            column: "label".into(),
            dir: crate::db::SortDir::Asc,
        };
        let p = page(&pool, "rp_test", "parent", Some(&asc), 0, 2, None, None)
            .await
            .unwrap();
        assert_eq!(p.total, 3);
        assert_eq!(p.rows.len(), 2);
        assert_eq!(p.rows[0][1], json!("a"));
        assert!(matches!(
            page(&pool, "rp_test", "nope", None, 0, 10, None, None).await,
            Err(AppError::UnknownTable(_))
        ));
        let bad = Sort {
            column: "x`; DROP TABLE parent; --".into(),
            dir: crate::db::SortDir::Asc,
        };
        assert!(matches!(
            page(&pool, "rp_test", "parent", Some(&bad), 0, 10, None, None).await,
            Err(AppError::UnknownColumn(_))
        ));
        assert_eq!(
            page(&pool, "rp_test", "parent", None, 0, 10, None, None)
                .await
                .unwrap()
                .total,
            3
        );
    }

    #[tokio::test]
    async fn live_values_arrive_as_text() {
        let Some(pool) = live().await else { return };
        let r = run(&pool, "SELECT * FROM parent WHERE id = 1", 10)
            .await
            .unwrap();
        let row = &r.rows[0];
        assert_eq!(row[0], json!("1"));
        assert_eq!(row[2], json!("1234.50"));
        assert_eq!(row[3], json!("2024-03-01 10:00:00"));
        assert_eq!(row[5], json!("{\"k\": [1, 2]}"));
        assert_eq!(row[6], json!("<binary 2 bytes>"));
        let types: Vec<_> = r.columns.iter().map(|c| c.data_type.as_str()).collect();
        assert_eq!(&types[..4], ["BIGINT", "VARCHAR", "DECIMAL", "DATETIME"]);
        let nulls = run(&pool, "SELECT * FROM parent WHERE id = 2", 10)
            .await
            .unwrap();
        assert_eq!(nulls.rows[0][2], Value::Null);
        let big = run(&pool, "SELECT id FROM parent WHERE label = 'c'", 10)
            .await
            .unwrap();
        assert_eq!(big.rows[0][0], json!("9007199254740993"));
    }

    #[tokio::test]
    async fn live_zero_rows_commands_and_truncation() {
        let Some(pool) = live().await else { return };
        let none = run(&pool, "SELECT id, label FROM parent WHERE id < 0", 10)
            .await
            .unwrap();
        assert!(none.rows.is_empty());
        assert_eq!(
            none.columns
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["id", "label"]
        );

        let upd = run(
            &pool,
            "UPDATE parent SET label = CONCAT(label, 'x') WHERE id < 100",
            10,
        )
        .await
        .unwrap();
        assert!(upd.columns.is_empty());
        assert_eq!(upd.affected, Some(2));

        let big = run(&pool, "WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < 1000) SELECT n FROM s", 25)
            .await
            .unwrap();
        assert_eq!(big.rows.len(), 25);
        assert!(big.truncated);
        assert_eq!(
            run(&pool, "SELECT 1", 5).await.unwrap().rows.len(),
            1,
            "connection reusable after truncating"
        );
    }

    #[tokio::test]
    async fn live_errors_point_at_the_mistake() {
        let Some(pool) = live().await else { return };
        let sql = "SELECT *\nFROM parent\nWHERE id IS NUL";
        let e = run(&pool, sql, 10).await.unwrap_err();
        assert_eq!(e.code.as_deref(), Some("1064"), "{e:?}");
        assert_eq!(e.position, Some(sql.rfind("NUL").unwrap()), "{e:?}");

        let e = run(&pool, "SELECT nope FROM parent", 10).await.unwrap_err();
        assert_eq!(e.code.as_deref(), Some("1054"));
        assert_eq!(e.position, Some(7), "{e:?}");
        assert_eq!(run(&pool, "SELECT 1", 5).await.unwrap().rows.len(), 1);
    }

    #[tokio::test]
    async fn live_failing_startup_script_reports_its_own_error() {
        let Some(mut cfg) = live_config() else { return };
        live().await;
        cfg.advanced.connect_timeout_secs = 3;
        cfg.advanced.on_connect = "SELECT * FROM table_that_is_not_there".into();
        let e = connect(&cfg, password().as_deref(), None)
            .await
            .unwrap_err();
        let msg = e.to_string();
        assert!(msg.contains("Session setup SQL"), "{msg}");
        assert!(!msg.contains("pool timed out"), "{msg}");
    }

    #[tokio::test]
    async fn live_test_connection_skips_the_startup_script() {
        let Some(mut cfg) = live_config() else { return };
        live().await;
        cfg.advanced.on_connect = "SELECT * FROM table_that_is_not_there".into();
        let dir = std::env::temp_dir();
        let out = crate::connection::state::test(&cfg, password().as_deref(), None, &dir).await;
        assert!(out.is_ok(), "{:?}", out.err());
    }

    #[tokio::test]
    async fn live_session_options_apply() {
        let Some(mut cfg) = live_config() else { return };
        live().await;
        cfg.advanced.read_only = true;
        cfg.advanced.time_zone = Some("+09:00".into());
        cfg.advanced.on_connect = "SET @rp = 'script';".into();
        let pool = connect(&cfg, password().as_deref(), None).await.unwrap();

        let tz = run(&pool, "SELECT @@session.time_zone", 1).await.unwrap();
        assert_eq!(tz.rows[0][0], json!("+09:00"));
        let var = run(&pool, "SELECT @rp", 1).await.unwrap();
        assert_eq!(var.rows[0][0], json!("script"));
        let e = run(&pool, "INSERT INTO parent (id, label) VALUES (50, 'z')", 1)
            .await
            .unwrap_err();
        assert_eq!(
            e.code.as_deref(),
            Some("1792"),
            "read-only transaction: {e:?}"
        );
    }

    #[tokio::test]
    async fn live_wrong_password_and_dead_port_fail_cleanly() {
        let Some(mut cfg) = live_config() else { return };
        cfg.advanced.connect_timeout_secs = 3;
        if password().is_some() {
            assert!(connect(&cfg, Some("definitely-wrong"), None).await.is_err());
        }
        cfg.port = 1;
        let started = Instant::now();
        assert!(connect(&cfg, password().as_deref(), None).await.is_err());
        assert!(started.elapsed() < Duration::from_secs(8));
    }
}
