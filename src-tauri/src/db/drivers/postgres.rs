use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::Value;
use sqlx::postgres::{
    PgConnectOptions, PgDatabaseError, PgErrorPosition, PgPool, PgPoolOptions, PgRow, PgSslMode,
};
use sqlx::{
    AssertSqlSafe, Column, Either, Executor, Row, SqlSafeStr, Statement, TypeInfo, ValueRef,
};

use crate::db::{
    ColumnInfo, Page, QueryError, QueryResult, Schema, SchemaInfo, Sort, TableInfo, TableKind,
    clamp_paging, order_clause, query_error, where_clause,
};
use crate::connection::config::{ConnectionConfig, SslMode};
use crate::error::{AppError, AppResult};
use crate::connection::tunnel::expand_home;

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

/// Connect, going through `tunnel_port` on this machine when there is a tunnel.
pub async fn connect(
    cfg: &ConnectionConfig,
    password: Option<&str>,
    tunnel_port: Option<u16>,
) -> AppResult<PgPool> {
    let (host, port) = match tunnel_port {
        Some(p) => ("127.0.0.1".to_string(), p),
        None => (cfg.host.clone(), cfg.port),
    };
    let mut options = PgConnectOptions::new()
        .host(&host)
        .port(port)
        .username(&cfg.user)
        .application_name("RecordPro")
        .ssl_mode(ssl_mode(cfg));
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
    let database: String = sqlx::query("SELECT current_database()::text")
        .fetch_one(pool)
        .await?
        .try_get(0)?;

    let mut schemas: Vec<SchemaInfo> = sqlx::query(
        "SELECT nspname::text FROM pg_namespace \
         WHERE nspname NOT LIKE 'pg\\_%' AND nspname <> 'information_schema' ORDER BY 1",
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
           AND n.nspname NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema' \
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
           AND n.nspname NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema'",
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
         CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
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
    let cols = table_columns(pool, schema, table).await?;
    let tie_break = tie_break(pool, schema, table).await?;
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
mod tests {
    use super::*;
    use crate::connection::config::{ConnectionConfig, Driver};
    use serde_json::json;

    #[test]
    fn quoting_doubles_inner_quotes() {
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn ssl_modes_map_and_unchecked_means_off() {
        let mut c = ConnectionConfig::sqlite("i".into(), "n".into(), "f".into());
        c.driver = Driver::Postgres;
        assert!(matches!(ssl_mode(&c), PgSslMode::Disable));
        c.ssl.enabled = true;
        c.ssl.mode = SslMode::VerifyCa;
        assert!(matches!(ssl_mode(&c), PgSslMode::VerifyCa));
        c.ssl.mode = SslMode::VerifyFull;
        assert!(matches!(ssl_mode(&c), PgSslMode::VerifyFull));
    }

    // The tests below need a real server. Set RECORDPRO_TEST_PG_HOST (and
    // optionally _PORT, _USER, _PASSWORD, _DB); without it they pass trivially.

    fn live_config() -> Option<ConnectionConfig> {
        let host = std::env::var("RECORDPRO_TEST_PG_HOST").ok()?;
        let var = |k: &str, d: &str| {
            std::env::var(format!("RECORDPRO_TEST_PG_{k}")).unwrap_or_else(|_| d.into())
        };
        let mut c = ConnectionConfig::sqlite("pg-test".into(), "pg-test".into(), String::new());
        c.driver = Driver::Postgres;
        c.file = None;
        c.host = host;
        c.port = var("PORT", "5432").parse().unwrap();
        c.user = var("USER", "postgres");
        c.database = var("DB", "postgres");
        Some(c)
    }

    fn password() -> Option<String> {
        std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok()
    }

    async fn live() -> Option<PgPool> {
        let cfg = live_config()?;
        let pool = connect(&cfg, password().as_deref(), None)
            .await
            .expect("connect to the test server");
        for sql in [
            "DROP SCHEMA IF EXISTS rp_test CASCADE",
            "CREATE SCHEMA rp_test",
            "CREATE TABLE rp_test.parent (id bigint PRIMARY KEY, label text NOT NULL, amount numeric(12,2), made timestamptz, ok boolean, tags text[], doc jsonb, uid uuid, raw bytea)",
            "CREATE TABLE rp_test.child (id serial PRIMARY KEY, parent_id bigint REFERENCES rp_test.parent(id), note varchar(20))",
            "CREATE VIEW rp_test.labels AS SELECT label FROM rp_test.parent",
            "INSERT INTO rp_test.parent VALUES \
               (1, 'b', 1234.50, '2024-03-01 10:00:00+00', true, '{x,y}', '{\"k\": [1, 2]}', '6f9619ff-8b86-d011-b42d-00c04fc964ff', '\\x0102'), \
               (2, 'a', NULL, NULL, false, NULL, NULL, NULL, NULL), \
               (9007199254740993, 'c', 0.10, NULL, NULL, NULL, NULL, NULL, NULL)",
        ] {
            sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        Some(pool)
    }

    fn find<'a>(s: &'a Schema, schema: &str, table: &str) -> &'a TableInfo {
        s.schemas
            .iter()
            .find(|x| x.name == schema)
            .unwrap()
            .tables
            .iter()
            .find(|t| t.name == table)
            .unwrap()
    }

    #[tokio::test]
    async fn live_schema_lists_schemas_tables_views_and_keys() {
        let Some(pool) = live().await else { return };
        let s = schema(&pool).await.unwrap();
        assert!(s.schemas.iter().any(|x| x.name == "public"));
        assert!(
            !s.schemas
                .iter()
                .any(|x| x.name == "pg_catalog" || x.name == "information_schema")
        );
        let parent = find(&s, "rp_test", "parent");
        assert!(parent.columns[0].primary_key && parent.columns[0].not_null);
        assert_eq!(parent.columns[0].data_type, "bigint");
        assert_eq!(parent.columns[2].data_type, "numeric(12,2)");
        assert_eq!(parent.columns[3].data_type, "timestamp with time zone");
        let child = find(&s, "rp_test", "child");
        assert!(
            child
                .columns
                .iter()
                .find(|c| c.name == "parent_id")
                .unwrap()
                .foreign_key
        );
        assert_eq!(child.columns[2].data_type, "character varying(20)");
        assert_eq!(find(&s, "rp_test", "labels").kind, TableKind::View);
        assert!(!s.version.is_empty());
        assert_eq!(s.database, live_config().unwrap().database);
    }

    #[tokio::test]
    async fn live_a_running_statement_can_be_stopped_and_the_session_reused() {
        let Some(pool) = live().await else { return };
        let db = crate::db::Db::Postgres(pool);
        let mut session = db.open_session().await.unwrap();
        let backend = session.backend_id().await.expect("a backend pid");
        let started = std::time::Instant::now();
        let stopper = {
            let db = db.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                db.cancel(backend).await.unwrap();
            })
        };
        let cancelled = session.run("SELECT pg_sleep(20)", 10).await;
        stopper.await.unwrap();
        assert!(matches!(cancelled, crate::db::QueryRun::Error { .. }));
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        // The same connection still works afterwards.
        assert!(matches!(
            session.run("SELECT 1", 10).await,
            crate::db::QueryRun::Ok { .. }
        ));
    }

    #[tokio::test]
    async fn live_unsorted_pages_follow_the_primary_key() {
        let Some(pool) = live().await else { return };
        for sql in [
            "DROP TABLE IF EXISTS rp_test.keyed",
            "DROP TABLE IF EXISTS rp_test.loose",
            "CREATE TABLE rp_test.keyed (b int, a text, v int, PRIMARY KEY (a, b))",
            "INSERT INTO rp_test.keyed VALUES (2, 'x', 1), (1, 'y', 2), (1, 'x', 3)",
            "CREATE TABLE rp_test.loose (v text)",
            "INSERT INTO rp_test.loose VALUES ('z'), ('x'), ('y')",
        ] {
            sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        // The key is (a, b), whatever order the columns are stored in.
        let p = page(&pool, "rp_test", "keyed", None, 0, 10, None, None)
            .await
            .unwrap();
        let pairs: Vec<_> = p
            .rows
            .iter()
            .map(|r| (r[1].clone(), r[0].clone()))
            .collect();
        assert_eq!(
            pairs,
            [
                (json!("x"), json!(1)),
                (json!("x"), json!(2)),
                (json!("y"), json!(1))
            ]
        );
        // A table with no key still pages by physical position.
        let p = page(&pool, "rp_test", "loose", None, 0, 2, None, None)
            .await
            .unwrap();
        assert_eq!(p.rows.len(), 2);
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
        assert!(matches!(
            page(&pool, "nope", "parent", None, 0, 10, None, None).await,
            Err(AppError::UnknownTable(_))
        ));
        let bad = Sort {
            column: "x\"; DROP SCHEMA rp_test CASCADE; --".into(),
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
    async fn live_values_of_many_types_arrive_as_text() {
        let Some(pool) = live().await else { return };
        let r = run(&pool, "SELECT * FROM rp_test.parent WHERE id = 1", 10)
            .await
            .unwrap();
        let row = &r.rows[0];
        assert_eq!(row[0], json!("1"));
        assert_eq!(row[1], json!("b"));
        assert_eq!(row[2], json!("1234.50"), "numeric keeps its exact digits");
        assert_eq!(row[3], json!("2024-03-01 10:00:00+00"));
        assert_eq!(row[4], json!(true));
        assert_eq!(row[5], json!("{x,y}"));
        assert_eq!(row[6], json!("{\"k\": [1, 2]}"));
        assert_eq!(row[7], json!("6f9619ff-8b86-d011-b42d-00c04fc964ff"));
        assert_eq!(row[8], json!("\\x0102"));
        let types: Vec<_> = r.columns.iter().map(|c| c.data_type.as_str()).collect();
        assert_eq!(
            types,
            [
                "INT8",
                "TEXT",
                "NUMERIC",
                "TIMESTAMPTZ",
                "BOOL",
                "TEXT[]",
                "JSONB",
                "UUID",
                "BYTEA"
            ]
        );

        let nulls = run(&pool, "SELECT * FROM rp_test.parent WHERE id = 2", 10)
            .await
            .unwrap();
        assert_eq!(nulls.rows[0][2], Value::Null);
        assert_eq!(nulls.rows[0][4], json!(false));
        let big = run(&pool, "SELECT id FROM rp_test.parent WHERE label = 'c'", 10)
            .await
            .unwrap();
        assert_eq!(
            big.rows[0][0],
            json!("9007199254740993"),
            "no rounding through JavaScript"
        );
    }

    #[tokio::test]
    async fn live_zero_rows_commands_and_truncation() {
        let Some(pool) = live().await else { return };
        let none = run(
            &pool,
            "SELECT id, label FROM rp_test.parent WHERE id < 0",
            10,
        )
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
            "UPDATE rp_test.parent SET label = label WHERE id < 100",
            10,
        )
        .await
        .unwrap();
        assert!(upd.columns.is_empty());
        assert_eq!(upd.affected, Some(2));

        let big = run(&pool, "SELECT g FROM generate_series(1, 1000) g", 25)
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
        let sql = "SELECT *\nFROM rp_test.parent\nWHERE id IS NUL";
        let e = run(&pool, sql, 10).await.unwrap_err();
        assert_eq!(e.code.as_deref(), Some("42601"), "{e:?}");
        assert_eq!(e.position, Some(sql.rfind("NUL").unwrap()), "{e:?}");

        // Positions are in UTF-16 units even after an astral character.
        let sql = "SELECT '😀', nope";
        let e = run(&pool, sql, 10).await.unwrap_err();
        assert_eq!(
            e.position,
            Some(sql.encode_utf16().count() - "nope".len()),
            "{e:?}"
        );

        let e = run(&pool, "SELECT * FROM rp_test.missing", 10)
            .await
            .unwrap_err();
        assert_eq!(e.code.as_deref(), Some("42P01"));
        assert_eq!(run(&pool, "SELECT 1", 5).await.unwrap().rows.len(), 1);
    }

    #[tokio::test]
    async fn live_session_options_apply() {
        let Some(mut cfg) = live_config() else { return };
        live().await;
        cfg.advanced.read_only = true;
        cfg.advanced.time_zone = Some("Asia/Tokyo".into());
        cfg.advanced.on_connect = "SET application_name = 'rp_script';".into();
        let pool = connect(&cfg, password().as_deref(), None).await.unwrap();

        let tz = run(&pool, "SHOW timezone", 1).await.unwrap();
        assert_eq!(tz.rows[0][0], json!("Asia/Tokyo"));
        let app = run(&pool, "SHOW application_name", 1).await.unwrap();
        assert_eq!(app.rows[0][0], json!("rp_script"));
        let e = run(&pool, "CREATE TABLE rp_test.nope (x int)", 1)
            .await
            .unwrap_err();
        assert_eq!(
            e.code.as_deref(),
            Some("25006"),
            "read-only transaction: {e:?}"
        );
        assert_eq!(
            run(&pool, "SELECT count(*) FROM rp_test.parent", 1)
                .await
                .unwrap()
                .rows[0][0],
            json!("3")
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
