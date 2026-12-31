use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::Value;
use sqlx::mysql::{
    MySqlConnectOptions, MySqlDatabaseError, MySqlPool, MySqlPoolOptions, MySqlRow, MySqlSslMode,
};
use sqlx::{
    AssertSqlSafe, Column, Either, Executor, MySql, Row, SqlSafeStr, Statement, Type, TypeInfo,
    ValueRef,
};

use crate::connection::config::{ConnectionConfig, SslMode};
use crate::connection::tunnel::expand_home;
use crate::db::{
    ColumnInfo, Db, Page, QueryError, QueryResult, Schema, SchemaInfo, Sort, TableInfo, TableKind,
    all_columns_tie_break, binary, clamp_paging, order_clause, query_error,
    watch::{Watch, watched},
    where_clause,
};
use crate::error::{AppError, AppResult};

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

/// Whether this server tells `orders` and `Orders` apart, which its
/// `lower_case_table_names` setting decides (0 on Linux, not on macOS or Windows).
pub async fn exact_table_names(pool: &MySqlPool) -> AppResult<bool> {
    let (setting,): (i64,) = sqlx::query_as("SELECT CAST(@@lower_case_table_names AS SIGNED)")
        .fetch_one(pool)
        .await?;
    Ok(setting == 0)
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

/// The server's own databases. The window keeps the same list.
const SYSTEM: [&str; 4] = ["information_schema", "mysql", "performance_schema", "sys"];

pub fn is_system(name: &str) -> bool {
    SYSTEM.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// In MySQL a "schema" is a database. With one selected only that one is
/// read; with none selected every database except the server's own is.
fn scoped(col: &str) -> String {
    format!(
        "((DATABASE() IS NOT NULL AND {col} = DATABASE()) \
         OR (DATABASE() IS NULL AND {col} NOT IN ('{}')))",
        SYSTEM.join("', '")
    )
}

pub async fn schema(pool: &MySqlPool) -> AppResult<Schema> {
    let database: Option<String> = sqlx::query("SELECT CAST(DATABASE() AS CHAR)")
        .fetch_one(pool)
        .await?
        .try_get(0)?;

    let mut schemas = read_schemas(pool, &scoped).await?;
    // Databases with no tables appear too: the one in use, or every one when none is.
    let empty: Vec<String> = match &database {
        Some(db) => vec![db.clone()],
        None => names(pool, &scoped("SCHEMA_NAME")).await?,
    };
    // The server's own are only named here, and read when one is opened.
    let own = format!("SCHEMA_NAME IN ('{}')", SYSTEM.join("', '"));
    for name in empty.into_iter().chain(names(pool, &own).await?) {
        if !schemas.iter().any(|s| s.name == name) {
            schemas.push(SchemaInfo {
                name,
                tables: vec![],
            });
        }
    }
    // The server's own go last, so the first one listed is the user's.
    schemas.sort_by(|a, b| (is_system(&a.name), &a.name).cmp(&(is_system(&b.name), &b.name)));
    Ok(Schema {
        version: version(pool).await?,
        database: database.unwrap_or_default(),
        schemas,
    })
}

/// One of the server's own databases, which `schema` only names.
pub async fn system_schema(pool: &MySqlPool, name: &str) -> AppResult<SchemaInfo> {
    // The name in the query is the one from our own list.
    let Some(own) = SYSTEM.iter().find(|s| s.eq_ignore_ascii_case(name)) else {
        return Err(AppError::Invalid(format!(
            "{name} is not one of the server's own databases"
        )));
    };
    let read = read_schemas(pool, &|col: &str| format!("{col} = '{own}'")).await?;
    Ok(read.into_iter().next().unwrap_or(SchemaInfo {
        name: (*own).into(),
        tables: vec![],
    }))
}

async fn names(pool: &MySqlPool, condition: &str) -> AppResult<Vec<String>> {
    Ok(sqlx::query(AssertSqlSafe(format!(
        "SELECT CAST(SCHEMA_NAME AS CHAR) FROM information_schema.SCHEMATA WHERE {condition}"
    )))
    .fetch_all(pool)
    .await?
    .iter()
    .map(|r| r.try_get(0))
    .collect::<Result<_, _>>()?)
}

/// The tables and columns of the databases `scoped` picks, given the column
/// that holds the database's name.
async fn read_schemas(
    pool: &MySqlPool,
    scoped: &(dyn Fn(&str) -> String + Sync),
) -> AppResult<Vec<SchemaInfo>> {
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
    // Sets and an index, not scans: a big schema has tens of thousands of columns.
    let mut fks: std::collections::HashSet<(String, String, String)> = Default::default();
    for r in &fk_rows {
        fks.insert((r.try_get(0)?, r.try_get(1)?, r.try_get(2)?));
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
    let mut places = std::collections::HashMap::new();
    for (s, schema) in schemas.iter().enumerate() {
        for (t, table) in schema.tables.iter().enumerate() {
            places.insert((schema.name.clone(), table.name.clone()), (s, t));
        }
    }
    for r in &column_rows {
        let (sname, tname, cname): (String, String, String) =
            (r.try_get(0)?, r.try_get(1)?, r.try_get(2)?);
        let column = ColumnInfo {
            data_type: r.try_get(3)?,
            not_null: r.try_get::<i64, _>(4)? != 0,
            primary_key: r.try_get::<i64, _>(5)? != 0,
            foreign_key: fks.contains(&(sname.clone(), tname.clone(), cname.clone())),
            name: cname,
        };
        if let Some(&(s, t)) = places.get(&(sname, tname)) {
            schemas[s].tables[t].columns.push(column);
        }
    }
    Ok(schemas)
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
    pool: &MySqlPool,
    schema: &str,
    table: &str,
    sort: Option<&Sort>,
    offset: i64,
    limit: i64,
    known_total: Option<i64>,
    filter: Option<&str>,
    watch: Watch<'_>,
) -> AppResult<Page> {
    let cols = table_columns(pool, schema, table).await?;
    let tie_break = tie_break(pool, schema, table, &cols).await?;
    let order = order_clause(&cols, sort, quote_ident, &tie_break)?;
    let (offset, limit) = clamp_paging(offset, limit);
    let wher = where_clause(filter)?;
    let qualified = format!("{}.{}", quote_ident(schema), quote_ident(table));

    let mut conn = pool.acquire().await?;
    let backend: Option<i64> = if watch.is_off() {
        None
    } else {
        Some(
            sqlx::query("SELECT CAST(CONNECTION_ID() AS SIGNED)")
                .fetch_one(&mut *conn)
                .await?
                .try_get(0)?,
        )
    };
    let server = Db::MySql(pool.clone());
    let cancel = || async {
        if let Some(backend) = backend {
            // If it cannot be asked, the wait for the query goes on.
            let _ = server.cancel(backend).await;
        }
    };
    let work = async {
        // A count of every row is the slow part of a big table, so a page turn reuses the
        // count the caller already has. Reload and every write ask for a fresh one.
        let total: i64 = match known_total {
            Some(t) if t >= 0 => t,
            _ => sqlx::query(AssertSqlSafe(format!(
                "SELECT count(*) FROM {qualified}{wher}"
            )))
            .fetch_one(&mut *conn)
            .await?
            .try_get(0)?,
        };
        let rows = sqlx::raw_sql(AssertSqlSafe(format!(
            "SELECT * FROM {qualified}{wher}{order} LIMIT {limit} OFFSET {offset}"
        )))
        .fetch_all(&mut *conn)
        .await?;
        Ok(Page {
            rows: rows.iter().map(|r| row_values(r, SHOWN)).collect(),
            total,
        })
    };
    watched(watch, work, cancel).await
}

/// The only row a query finds, as `page` would give it.
pub async fn read_one(
    conn: &mut sqlx::MySqlConnection,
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

/// Ask the server whether it can parse one statement, without running it:
/// PREPARE parses but never executes. Only syntax errors (1064) come back; a
/// statement PREPARE does not support is left alone. The text goes in as a hex
/// literal, so nothing in it can end the string early.
pub async fn check(pool: &MySqlPool, sql: &str) -> Option<QueryError> {
    let body = sql.trim_end().trim_end_matches(';');
    if body.trim().is_empty() {
        return None;
    }
    let hex: String = body.bytes().map(|b| format!("{b:02x}")).collect();
    let mut conn = pool.acquire().await.ok()?;
    sqlx::raw_sql(AssertSqlSafe(format!(
        "SET @rp_check_sql = CONVERT(0x{hex} USING utf8mb4)"
    )))
    .execute(&mut *conn)
    .await
    .ok()?;
    let out = sqlx::raw_sql("PREPARE rp_check FROM @rp_check_sql")
        .execute(&mut *conn)
        .await;
    match out {
        Ok(_) => {
            let _ = sqlx::raw_sql("DEALLOCATE PREPARE rp_check")
                .execute(&mut *conn)
                .await;
            None
        }
        Err(e) => {
            let err = to_query_error(e, body);
            (err.code.as_deref() == Some("1064")).then_some(err)
        }
    }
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

pub(crate) fn result_columns(row: &MySqlRow) -> Vec<ColumnInfo> {
    row.columns()
        .iter()
        .map(|c| ColumnInfo::result(c.name().to_string(), c.type_info().name().to_string()))
        .collect()
}

pub(crate) fn to_query_error(e: sqlx::Error, sql: &str) -> QueryError {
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

/// What the window shows: long binary values carry only their length.
pub(crate) const SHOWN: Option<usize> = Some(binary::SHOWN_LIMIT);

pub(crate) fn row_values(row: &MySqlRow, limit: Option<usize>) -> Vec<Value> {
    (0..row.len()).map(|i| cell(row, i, limit)).collect()
}

fn cell(row: &MySqlRow, i: usize, limit: Option<usize>) -> Value {
    match row.try_get_raw(i) {
        Ok(raw) if raw.is_null() => return Value::Null,
        Err(_) => return Value::Null,
        Ok(_) => {}
    }
    let info = row.column(i).type_info();
    let type_name = info.name();
    // The names also cover text with a `_bin` collation, which is still text:
    // `String` accepts every collation but the binary one.
    let is_bytes = matches!(type_name, "BIT" | "GEOMETRY")
        || ((type_name.contains("BLOB") || type_name.contains("BINARY"))
            && !<String as Type<MySql>>::compatible(info));
    if !is_bytes && let Ok(text) = row.try_get_unchecked::<String, _>(i) {
        return Value::String(text);
    }
    match row.try_get_unchecked::<Vec<u8>, _>(i) {
        Ok(bytes) => binary::cell(&bytes, limit),
        Err(_) => Value::Null,
    }
}

pub fn quote_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

#[cfg(test)]
#[path = "../../../tests/unit/db/drivers/mysql.rs"]
mod tests;
