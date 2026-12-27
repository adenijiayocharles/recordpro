use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::Value;
use sqlx::postgres::{
    PgConnectOptions, PgDatabaseError, PgErrorPosition, PgPool, PgPoolOptions, PgRow, PgSslMode,
};
use sqlx::{
    AssertSqlSafe, Column, Connection, Either, Executor, Row, SqlSafeStr, Statement, TypeInfo,
    ValueRef,
};

use crate::connection::config::{ConnectionConfig, SslMode};
use crate::connection::tunnel::expand_home;
use crate::db::{
    ColumnInfo, Db, Page, QueryError, QueryResult, Schema, SchemaInfo, Sort, TableInfo, TableKind,
    clamp_paging, order_clause, query_error,
    watch::{Watch, watched},
    where_clause,
};
use crate::error::{AppError, AppResult};

fn ssl_mode(cfg: &ConnectionConfig) -> PgSslMode {
    if !cfg.ssl.enabled {
        return PgSslMode::Disable;
    }
    match cfg.ssl.mode {
        SslMode::Disable => PgSslMode::Disable,
        SslMode::Prefer => PgSslMode::Prefer,
        SslMode::Require => PgSslMode::Require,
        SslMode::VerifyCa => PgSslMode::VerifyCa,
        SslMode::VerifyFull => PgSslMode::VerifyFull,
    }
}

/// The name the server's certificate is checked against, where to dial instead
/// when there is a tunnel, and the port.
fn address(cfg: &ConnectionConfig, tunnel_port: Option<u16>) -> (String, Option<IpAddr>, u16) {
    match tunnel_port {
        Some(p) => (cfg.host.clone(), Some(Ipv4Addr::LOCALHOST.into()), p),
        None => (cfg.host.clone(), None, cfg.port),
    }
}

/// Connect, going through `tunnel_port` on this machine when there is a tunnel.
pub async fn connect(
    cfg: &ConnectionConfig,
    password: Option<&str>,
    tunnel_port: Option<u16>,
) -> AppResult<PgPool> {
    let (host, addr, port) = address(cfg, tunnel_port);
    let mut options = PgConnectOptions::new()
        .host(&host)
        .port(port)
        .username(&cfg.user)
        .application_name("RecordPro")
        .ssl_mode(ssl_mode(cfg));
    if let Some(addr) = addr {
        options = options.hostaddr(addr);
    }
    if !cfg.database.is_empty() {
        options = options.database(&cfg.database);
    }
    if let Some(pw) = password {
        options = options.password(pw);
    }
    if cfg.ssl.enabled {
        if let Some(ca) = cfg.ssl.ca_cert.as_deref().filter(|s| !s.trim().is_empty()) {
            options = options.ssl_root_cert(expand_home(ca));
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
    // sqlx sends its own TimeZone in the startup packet and it wins over an
    // `options` entry, so session settings are applied after connecting instead.
    let mut settings: Vec<(&'static str, String)> = Vec::new();
    if let Some(tz) = cfg.advanced.time_zone.clone() {
        settings.push(("timezone", tz));
    }
    if cfg.advanced.read_only {
        settings.push(("default_transaction_read_only", "on".into()));
    }

    let script = cfg.advanced.on_connect.clone();
    // sqlx retries a connection whose setup failed until the pool times out, and
    // then only says "pool timed out"; keep the real error to report instead.
    let setup_error: std::sync::Arc<std::sync::Mutex<Option<String>>> = Default::default();
    let setup_seen = setup_error.clone();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(
            cfg.advanced.connect_timeout_secs.max(1),
        ))
        .test_before_acquire(cfg.advanced.reconnect)
        .after_connect(move |conn, _meta| {
            let script = script.clone();
            let setup_seen = setup_seen.clone();
            let settings = settings.clone();
            Box::pin(async move {
                for (name, value) in &settings {
                    sqlx::query("SELECT set_config($1, $2, false)")
                        .bind(*name)
                        .bind(value)
                        .execute(&mut *conn)
                        .await?;
                }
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

pub async fn version(pool: &PgPool) -> AppResult<String> {
    let v: String = sqlx::query("SHOW server_version")
        .fetch_one(pool)
        .await?
        .try_get(0)?;
    Ok(v.split_whitespace().next().unwrap_or(&v).to_string())
}

pub async fn schema(pool: &PgPool) -> AppResult<Schema> {
    let database: String = sqlx::query("SELECT pg_catalog.current_database()::text")
        .fetch_one(pool)
        .await?
        .try_get(0)?;

    let mut schemas: Vec<SchemaInfo> = sqlx::query(
        "SELECT nspname::text FROM pg_namespace \
         WHERE nspname::text NOT LIKE 'pg\\_%' AND nspname <> 'information_schema' ORDER BY 1",
    )
    .fetch_all(pool)
    .await?
    .iter()
    .map(|r| {
        Ok(SchemaInfo {
            name: r.try_get(0)?,
            tables: vec![],
        })
    })
    .collect::<AppResult<_>>()?;

    let column_rows = sqlx::query(
        "SELECT n.nspname::text, c.relname::text, c.relkind::text, a.attname::text, \
                pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull \
         FROM pg_class c \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_attribute a ON a.attrelid = c.oid \
         WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') \
           AND a.attnum > 0 AND NOT a.attisdropped \
           AND n.nspname::text NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema' \
         ORDER BY n.nspname, c.relname, a.attnum",
    )
    .fetch_all(pool)
    .await?;

    let key_rows = sqlx::query(
        "SELECT n.nspname::text, c.relname::text, a.attname::text, con.contype::text \
         FROM pg_constraint con \
         JOIN pg_class c ON c.oid = con.conrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = ANY (con.conkey) \
         WHERE con.contype IN ('p', 'f') \
           AND n.nspname::text NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema'",
    )
    .fetch_all(pool)
    .await?;
    let mut keys: std::collections::HashSet<(String, String, String, String)> =
        std::collections::HashSet::new();
    for r in &key_rows {
        keys.insert((r.try_get(0)?, r.try_get(1)?, r.try_get(2)?, r.try_get(3)?));
    }
    // A set, not a scan: a big catalog has thousands of keys and columns.
    let has_key = |schema: &str, table: &str, column: &str, kind: &str| {
        keys.contains(&(
            schema.to_string(),
            table.to_string(),
            column.to_string(),
            kind.to_string(),
        ))
    };

    for r in &column_rows {
        let (sname, tname): (String, String) = (r.try_get(0)?, r.try_get(1)?);
        let kind = match r.try_get::<String, _>(2)?.as_str() {
            "v" | "m" => TableKind::View,
            _ => TableKind::Table,
        };
        let cname: String = r.try_get(3)?;
        let column = ColumnInfo {
            data_type: r.try_get(4)?,
            not_null: r.try_get(5)?,
            primary_key: has_key(&sname, &tname, &cname, "p"),
            foreign_key: has_key(&sname, &tname, &cname, "f"),
            name: cname,
        };
        let Some(schema) = schemas.iter_mut().find(|s| s.name == sname) else {
            continue;
        };
        match schema.tables.last_mut().filter(|t| t.name == tname) {
            Some(t) => t.columns.push(column),
            None => schema.tables.push(TableInfo {
                name: tname,
                kind,
                columns: vec![column],
                documents: None,
            }),
        }
    }
    Ok(Schema {
        version: version(pool).await?,
        database,
        schemas,
    })
}

async fn table_columns(pool: &PgPool, schema: &str, table: &str) -> AppResult<Vec<ColumnInfo>> {
    let rows = sqlx::query(
        "SELECT a.attname::text, pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull \
         FROM pg_attribute a \
         JOIN pg_class c ON c.oid = a.attrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') \
           AND a.attnum > 0 AND NOT a.attisdropped \
         ORDER BY a.attnum",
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
                not_null: r.try_get(2)?,
                primary_key: false,
                foreign_key: false,
            })
        })
        .collect()
}

/// What fixes the row order of a table: its primary key, else the physical
/// row address. A view or foreign table has neither, so its order is left to
/// the database (its columns can be types with no ordering, such as json).
async fn tie_break(pool: &PgPool, schema: &str, table: &str) -> AppResult<Vec<String>> {
    let key: Vec<String> = sqlx::query(
        "SELECT a.attname::text FROM pg_index i \
         JOIN pg_class c ON c.oid = i.indrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         CROSS JOIN LATERAL pg_catalog.unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
         JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.attnum \
         WHERE n.nspname = $1 AND c.relname = $2 AND i.indisprimary \
         ORDER BY k.ord",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|r| r.try_get::<String, _>(0).map(|n| quote_ident(&n)))
    .collect::<Result<_, _>>()?;
    if !key.is_empty() {
        return Ok(key);
    }
    let kind: Option<String> = sqlx::query(
        "SELECT c.relkind::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = $2",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(pool)
    .await?
    .map(|r| r.try_get(0))
    .transpose()?;
    Ok(match kind.as_deref() {
        Some("r") => vec!["ctid".into()],
        Some("p") => vec!["tableoid".into(), "ctid".into()],
        _ => Vec::new(),
    })
}

/// See `sqlite::page` for why `AssertSqlSafe` is sound here: the table is
/// looked up in the catalog, the sort column checked against its columns, and
/// both are quoted. Paging numbers are integers.
#[allow(clippy::too_many_arguments)]
pub async fn page(
    pool: &PgPool,
    schema: &str,
    table: &str,
    sort: Option<&Sort>,
    offset: i64,
    limit: i64,
    known_total: Option<i64>,
    filter: Option<&str>,
) -> AppResult<Page> {
    page_in(
        pool,
        false,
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

/// A page, ended early when `watch` says so. With `read_only` it runs in a
/// read-only transaction that is rolled back, so nothing the filter calls can
/// write, or leave a setting behind on the pooled connection.
#[allow(clippy::too_many_arguments)]
pub async fn page_in(
    pool: &PgPool,
    read_only: bool,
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
    let tie_break = tie_break(pool, schema, table).await?;
    let order = order_clause(&cols, sort, quote_ident, &tie_break)?;
    let (offset, limit) = clamp_paging(offset, limit);
    let wher = where_clause(filter)?;
    let qualified = format!("{}.{}", quote_ident(schema), quote_ident(table));

    // A count of every row is the slow part of a big table, so a page turn reuses the
    // count the caller already has. Reload and every write ask for a fresh one.
    let mut conn = pool.acquire().await?;
    let backend: Option<i64> = if watch.is_off() {
        None
    } else {
        Some(
            sqlx::query("SELECT pg_catalog.pg_backend_pid()::bigint")
                .fetch_one(&mut *conn)
                .await?
                .try_get(0)?,
        )
    };
    let server = Db::Postgres(pool.clone());
    let cancel = || async {
        if let Some(backend) = backend {
            // If it cannot be asked, the wait for the query goes on.
            let _ = server.cancel(backend).await;
        }
    };
    let work = async {
        let mut conn = conn
            .begin_with(if read_only {
                "BEGIN READ ONLY"
            } else {
                "BEGIN"
            })
            .await?;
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
        if read_only {
            conn.rollback().await?;
        } else {
            conn.commit().await?;
        }
        Ok(Page {
            rows: rows.iter().map(row_values).collect(),
            total,
        })
    };
    watched(watch, work, cancel).await
}

/// The only row a query finds, as `page` would give it.
pub async fn read_one(
    conn: &mut sqlx::PgConnection,
    sql: &str,
) -> Result<Option<Vec<Value>>, sqlx::Error> {
    let rows = sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .fetch_all(conn)
        .await?;
    Ok(match rows.as_slice() {
        [r] => Some(row_values(r)),
        _ => None,
    })
}

/// Every row of a table in a fixed order, chunk by chunk. See `Db::stream_table`.
pub async fn stream_table(
    pool: &PgPool,
    schema: &str,
    table: &str,
    chunk: usize,
    sink: crate::db::RowSink<'_>,
) -> AppResult<u64> {
    let cols = table_columns(pool, schema, table).await?;
    let tie_break = tie_break(pool, schema, table).await?;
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

/// Run SQL typed by the user. The simple query protocol is used on purpose:
/// every value then arrives as text, which one decoder shows for every type.
pub async fn run(pool: &PgPool, sql: &str, fetch_size: usize) -> Result<QueryResult, QueryError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| QueryError::plain(e.to_string()))?;
    run_on(&mut conn, sql, fetch_size).await
}

/// SQLSTATE for a syntax error, the only kind `check` reports.
const SYNTAX_ERROR: &str = "42601";

/// Ask the server whether it can parse one statement, without running it.
/// This is the protocol's Parse step, which takes exactly one statement and
/// never executes it (two statements are refused as a syntax error), not
/// SQL text sent to be run. Only syntax errors come back, because a missing
/// table may be one the console's own session made. Uses a pool connection, so
/// an open transaction of a console is never touched.
pub async fn check(pool: &PgPool, sql: &str) -> Option<QueryError> {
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
    (err.code.as_deref() == Some(SYNTAX_ERROR)).then_some(err)
}

/// Run on one given connection, so a pinned session keeps its transaction and settings.
pub async fn run_on(
    conn: &mut sqlx::PgConnection,
    sql: &str,
    fetch_size: usize,
) -> Result<QueryResult, QueryError> {
    run_from(conn, sql, 0, fetch_size).await
}

/// `run_on`, leaving out the first `skip` rows: a later page of the same query.
/// The statement runs again, so callers only ask this of plain reads.
pub async fn run_from(
    conn: &mut sqlx::PgConnection,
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

fn result_columns(row: &PgRow) -> Vec<ColumnInfo> {
    row.columns()
        .iter()
        .map(|c| ColumnInfo::result(c.name().to_string(), c.type_info().name().to_string()))
        .collect()
}

fn to_query_error(e: sqlx::Error, sql: &str) -> QueryError {
    match &e {
        sqlx::Error::Database(db) => {
            let pg = db.try_downcast_ref::<PgDatabaseError>();
            let position = pg.and_then(|p| match p.position() {
                Some(PgErrorPosition::Original(n)) if n >= 1 => {
                    Some(query_error::utf16_offset(sql, n - 1))
                }
                _ => None,
            });
            QueryError {
                message: db.message().to_string(),
                code: db.code().map(|c| c.to_string()),
                position,
                hint: pg.and_then(|p| p.hint()).map(String::from),
            }
        }
        other => QueryError::plain(other.to_string()),
    }
}

fn row_values(row: &PgRow) -> Vec<Value> {
    (0..row.len()).map(|i| cell(row, i)).collect()
}

fn cell(row: &PgRow, i: usize) -> Value {
    match row.try_get_raw(i) {
        Ok(raw) if raw.is_null() => return Value::Null,
        Err(_) => return Value::Null,
        Ok(_) => {}
    }
    match row.try_get_unchecked::<String, _>(i) {
        Ok(text) => match (row.column(i).type_info().name(), text.as_str()) {
            ("BOOL", "t") => Value::Bool(true),
            ("BOOL", "f") => Value::Bool(false),
            _ => Value::String(text),
        },
        Err(_) => Value::String(format!(
            "<{}>",
            row.column(i).type_info().name().to_lowercase()
        )),
    }
}

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
#[path = "../../../tests/unit/db/drivers/postgres.rs"]
mod tests;
