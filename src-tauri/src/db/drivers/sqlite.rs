use std::path::Path;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions, SqliteRow};
use sqlx::{
    AssertSqlSafe, Column, Either, Executor, Row, SqlSafeStr, Statement, TypeInfo, ValueRef,
};

use crate::db::{
    ColumnInfo, Page, QueryError, QueryResult, Schema, SchemaInfo, Sort, TableInfo, TableKind,
    all_columns_tie_break, clamp_paging, order_clause, query_error, where_clause,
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

/// An in-memory database. It lives on one connection that is never recycled,
/// because every new connection would see its own empty database.
pub async fn open_memory() -> AppResult<SqlitePool> {
    let options = SqliteConnectOptions::new().in_memory(true);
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
        "PRAGMA table_info({})",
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

/// One page of a table or view. The table is looked up in the database and the
/// sort column is checked against its real columns before either is quoted into
/// the statement; that check plus `quote_ident` is what makes `AssertSqlSafe`
/// sound here.
#[allow(clippy::too_many_arguments)]
pub async fn page(
    pool: &SqlitePool,
    _schema: &str,
    table: &str,
    sort: Option<&Sort>,
    offset: i64,
    limit: i64,
    known_total: Option<i64>,
    filter: Option<&str>,
) -> AppResult<Page> {
    let cols = table_columns(pool, table).await?;
    let tie_break = tie_break(pool, table, &cols).await?;
    let order = order_clause(&cols, sort, quote_ident, &tie_break)?;
    let (offset, limit) = clamp_paging(offset, limit);
    let wher = where_clause(filter)?;

    let quoted = quote_ident(table);
    // A count of every row is the slow part of a big table, so a page turn reuses the
    // count the caller already has. Reload and every write ask for a fresh one.
    let total: i64 = match known_total {
        Some(t) if t >= 0 => t,
        _ => sqlx::query(AssertSqlSafe(format!(
            "SELECT count(*) FROM {quoted}{wher}"
        )))
        .fetch_one(pool)
        .await?
        .try_get(0)?,
    };
    let rows = sqlx::query(AssertSqlSafe(format!(
        "SELECT * FROM {quoted}{wher}{order} LIMIT ?1 OFFSET ?2"
    )))
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?;
    Ok(Page {
        rows: rows.iter().map(row_values).collect(),
        total,
    })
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

fn row_values(row: &SqliteRow) -> Vec<Value> {
    (0..row.len()).map(|i| cell(row, i)).collect()
}

/// SQLite is dynamically typed: a column's declared type says little about
/// what a cell holds, so decode by what is actually stored.
fn cell(row: &SqliteRow, i: usize) -> Value {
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
        return json!(v);
    }
    if let Ok(v) = row.try_get::<String, _>(i) {
        return Value::String(v);
    }
    if let Ok(v) = row.try_get::<Vec<u8>, _>(i) {
        return Value::String(format!("<blob {} bytes>", v.len()));
    }
    Value::Null
}

/// Quote an identifier for SQLite: wrap in double quotes, double any inside.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{SortDir, sample};

    async fn fixture() -> SqlitePool {
        let pool = open_memory().await.unwrap();
        for sql in [
            "CREATE TABLE parent (id INTEGER PRIMARY KEY, label TEXT NOT NULL)",
            "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent(id), \
             note TEXT, score REAL, big INTEGER, raw BLOB)",
            "CREATE VIEW labels AS SELECT label FROM parent",
            r#"CREATE TABLE "odd ""name""" (x)"#,
            "INSERT INTO parent (id, label) VALUES (1, 'b'), (2, 'a'), (3, 'c')",
            "INSERT INTO child VALUES (1, 1, 'hello', 1.5, 9007199254740993, x'0102'), \
             (2, 2, NULL, NULL, 7, NULL)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        pool
    }

    fn tables(s: &Schema) -> &Vec<TableInfo> {
        &s.schemas[0].tables
    }

    #[test]
    fn quoting_doubles_inner_quotes() {
        assert_eq!(quote_ident("a"), "\"a\"");
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
        assert_eq!(
            quote_ident("x\"; DROP TABLE t; --"),
            "\"x\"\"; DROP TABLE t; --\""
        );
    }

    #[tokio::test]
    async fn lists_tables_views_and_hides_internal_tables() {
        let pool = fixture().await;
        let s = schema(&pool).await.unwrap();
        let names: Vec<_> = tables(&s).iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["child", "odd \"name\"", "parent", "labels"]);
        assert_eq!(tables(&s)[3].kind, TableKind::View);
        assert_eq!(
            (s.database.as_str(), s.schemas[0].name.as_str()),
            ("main", "main")
        );
        assert!(!s.version.is_empty());
    }

    #[tokio::test]
    async fn reports_column_details() {
        let pool = fixture().await;
        let s = schema(&pool).await.unwrap();
        let child = tables(&s).iter().find(|t| t.name == "child").unwrap();
        let parent_id = child
            .columns
            .iter()
            .find(|c| c.name == "parent_id")
            .unwrap();
        assert!(parent_id.foreign_key);
        assert_eq!(parent_id.data_type, "INTEGER");
        let id = &child.columns[0];
        assert!(id.primary_key && !id.foreign_key);
        let parent = tables(&s).iter().find(|t| t.name == "parent").unwrap();
        assert!(parent.columns[1].not_null);
        let odd = tables(&s)
            .iter()
            .find(|t| t.name == "odd \"name\"")
            .unwrap();
        assert_eq!(odd.columns[0].data_type, "");
    }

    #[tokio::test]
    async fn pages_and_counts() {
        let pool = fixture().await;
        let p = page(&pool, "main", "parent", None, 1, 1, None, None)
            .await
            .unwrap();
        assert_eq!(p.total, 3);
        assert_eq!(p.rows, vec![vec![json!(2), json!("a")]]);
        // A known count is trusted, so page turns skip the count; a missing or negative one counts again.
        let known = page(&pool, "main", "parent", None, 1, 1, Some(42), None)
            .await
            .unwrap();
        assert_eq!(known.total, 42);
        assert_eq!(known.rows, p.rows);
        assert_eq!(
            page(&pool, "main", "parent", None, 1, 1, Some(-1), None)
                .await
                .unwrap()
                .total,
            3
        );
    }

    #[tokio::test]
    async fn a_filter_narrows_the_rows_and_the_count_and_cannot_break_out() {
        let pool = fixture().await;
        let all = page(&pool, "main", "parent", None, 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(all.total, 3);
        let one = page(&pool, "main", "parent", None, 0, 10, None, Some("id = 2"))
            .await
            .unwrap();
        assert_eq!(one.total, 1);
        assert_eq!(one.rows.len(), 1);
        // Blank means no filter; a bad one is refused before it reaches the database.
        let blank = page(&pool, "main", "parent", None, 0, 10, None, Some("  "))
            .await
            .unwrap();
        assert_eq!(blank.total, 3);
        for bad in [
            "id = 1; DROP TABLE parent",
            "id = 1 -- x",
            "id = 1) OR (1=1",
            "name = 'x",
        ] {
            assert!(
                page(&pool, "main", "parent", None, 0, 10, None, Some(bad))
                    .await
                    .is_err(),
                "{bad}"
            );
        }
        let still = page(&pool, "main", "parent", None, 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(still.total, 3);
        // A mistake in the condition comes back as an error, not a panic.
        assert!(
            page(&pool, "main", "parent", None, 0, 10, None, Some("nope = 1"))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn unsorted_pages_follow_the_primary_key_not_storage_order() {
        let pool = fixture().await;
        for sql in [
            "CREATE TABLE keyed (k TEXT PRIMARY KEY, v INTEGER)",
            "INSERT INTO keyed VALUES ('c', 1), ('a', 2), ('b', 3)",
            "CREATE TABLE pair (a INTEGER, b INTEGER, PRIMARY KEY (b, a))",
            "INSERT INTO pair VALUES (1, 2), (2, 1), (1, 1)",
            "CREATE TABLE loose (v TEXT)",
            "INSERT INTO loose VALUES ('x'), ('y'), ('z')",
            "CREATE VIEW loose_view AS SELECT v FROM loose",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        let keys = |p: &Page| p.rows.iter().map(|r| r[0].clone()).collect::<Vec<_>>();
        let p = page(&pool, "main", "keyed", None, 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(keys(&p), [json!("a"), json!("b"), json!("c")]);
        // Page by page, every row shows up exactly once.
        let mut seen = Vec::new();
        for off in 0..3 {
            seen.extend(keys(
                &page(&pool, "main", "keyed", None, off, 1, None, None)
                    .await
                    .unwrap(),
            ));
        }
        assert_eq!(seen, [json!("a"), json!("b"), json!("c")]);
        // A composite key orders by its parts in key order (b, then a).
        let p = page(&pool, "main", "pair", None, 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(
            p.rows,
            vec![
                vec![json!(1), json!(1)],
                vec![json!(2), json!(1)],
                vec![json!(1), json!(2)]
            ]
        );
        // No key: row id order. A view: every column.
        let p = page(&pool, "main", "loose", None, 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(keys(&p), [json!("x"), json!("y"), json!("z")]);
        let p = page(&pool, "main", "loose_view", None, 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(keys(&p), [json!("x"), json!("y"), json!("z")]);
        // A sort on another column ties back to the key.
        let by_v = Sort {
            column: "v".into(),
            dir: SortDir::Asc,
        };
        let p = page(&pool, "main", "keyed", Some(&by_v), 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(keys(&p), [json!("c"), json!("a"), json!("b")]);
    }

    #[tokio::test]
    async fn streams_every_row_once_in_key_order_in_chunks() {
        let pool = fixture().await;
        sqlx::query("CREATE TABLE many (k INTEGER PRIMARY KEY, s TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2500) \
             INSERT INTO many SELECT 2501 - i, 'v' || i FROM n",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut sizes = Vec::new();
        let mut keys = Vec::new();
        let total = stream_table(&pool, "main", "many", 1000, &mut |rows| {
            sizes.push(rows.len());
            keys.extend(rows.iter().map(|r| r[0].as_i64().unwrap()));
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(total, 2500);
        assert_eq!(sizes, [1000, 1000, 500]);
        assert_eq!(keys, (1..=2500).collect::<Vec<_>>());
        // A sink that fails stops the read and reports why.
        let err = stream_table(&pool, "main", "many", 10, &mut |_| {
            Err(AppError::Invalid("stop".into()))
        })
        .await;
        assert!(matches!(err, Err(AppError::Invalid(m)) if m == "stop"));
        assert!(matches!(
            stream_table(&pool, "main", "nope", 10, &mut |_| Ok(())).await,
            Err(AppError::UnknownTable(_))
        ));
    }

    #[tokio::test]
    async fn a_result_stops_at_the_byte_cap_even_under_the_row_cap() {
        let pool = fixture().await;
        sqlx::query("CREATE TABLE fat (s TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        // 40 rows of 1 MB: well under 500 rows, well over 16 MB.
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40) \
             INSERT INTO fat SELECT hex(zeroblob(524288)) FROM n",
        )
        .execute(&pool)
        .await
        .unwrap();
        let r = run(&pool, "SELECT s FROM fat", 500).await.unwrap();
        assert!(r.truncated);
        assert!((15..=17).contains(&r.rows.len()), "{}", r.rows.len());
        // One row bigger than the cap is still returned, never an empty result.
        let one = run(&pool, "SELECT s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s FROM fat LIMIT 3", 500).await.unwrap();
        assert!(!one.rows.is_empty());
    }

    #[tokio::test]
    async fn sorts_both_ways() {
        let pool = fixture().await;
        let sort = |dir| Sort {
            column: "label".into(),
            dir,
        };
        let asc = page(
            &pool,
            "main",
            "parent",
            Some(&sort(SortDir::Asc)),
            0,
            10,
            None,
            None,
        )
        .await
        .unwrap();
        let desc = page(
            &pool,
            "main",
            "parent",
            Some(&sort(SortDir::Desc)),
            0,
            10,
            None,
            None,
        )
        .await
        .unwrap();
        let labels = |p: &Page| p.rows.iter().map(|r| r[1].clone()).collect::<Vec<_>>();
        assert_eq!(labels(&asc), [json!("a"), json!("b"), json!("c")]);
        assert_eq!(labels(&desc), [json!("c"), json!("b"), json!("a")]);
    }

    #[tokio::test]
    async fn decodes_each_storage_class() {
        let pool = fixture().await;
        let p = page(&pool, "main", "child", None, 0, 10, None, None)
            .await
            .unwrap();
        assert_eq!(p.rows[0][2], json!("hello"));
        assert_eq!(p.rows[0][3], json!(1.5));
        assert_eq!(p.rows[0][4], json!("9007199254740993")); // too big for a JS number
        assert_eq!(p.rows[0][5], json!("<blob 2 bytes>"));
        assert_eq!(p.rows[1][2], Value::Null);
        assert_eq!(p.rows[1][4], json!(7));
    }

    #[tokio::test]
    async fn rejects_unknown_table_and_column() {
        let pool = fixture().await;
        assert!(matches!(
            page(&pool, "main", "nope", None, 0, 10, None, None).await,
            Err(AppError::UnknownTable(_))
        ));
        let bad = Sort {
            column: "id\"; DROP TABLE parent; --".into(),
            dir: SortDir::Asc,
        };
        assert!(matches!(
            page(&pool, "main", "parent", Some(&bad), 0, 10, None, None).await,
            Err(AppError::UnknownColumn(_))
        ));
        assert_eq!(
            page(&pool, "main", "parent", None, 0, 10, None, None)
                .await
                .unwrap()
                .total,
            3
        );
    }

    #[tokio::test]
    async fn quoted_table_names_work() {
        let pool = fixture().await;
        assert_eq!(
            page(&pool, "main", "odd \"name\"", None, 0, 10, None, None)
                .await
                .unwrap()
                .total,
            0
        );
    }

    #[tokio::test]
    async fn clamps_page_size_and_negative_offset() {
        let pool = fixture().await;
        let p = page(&pool, "main", "parent", None, -5, 0, None, None)
            .await
            .unwrap();
        assert_eq!(p.rows.len(), 1);
    }

    #[tokio::test]
    async fn open_file_does_not_create_missing_files() {
        let path = std::env::temp_dir().join("recordpro-test-missing.sqlite");
        let _ = std::fs::remove_file(&path);
        assert!(
            open_file(&path, false, Duration::from_secs(2), true)
                .await
                .is_err()
        );
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn open_file_rejects_non_database_files() {
        let path = std::env::temp_dir().join("recordpro-test-not-a-db.txt");
        std::fs::write(
            &path,
            "this is not a database, just some text padding it out",
        )
        .unwrap();
        let result = open_file(&path, false, Duration::from_secs(2), true).await;
        let _ = std::fs::remove_file(&path);
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn read_only_files_refuse_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ro.sqlite");
        let rw = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        sqlx::query("CREATE TABLE t (x)")
            .execute(&rw)
            .await
            .unwrap();
        rw.close().await;

        let ro = open_file(&path, true, Duration::from_secs(2), true)
            .await
            .unwrap();
        let err = run(&ro, "INSERT INTO t VALUES (1)", 10).await.unwrap_err();
        assert!(
            err.message.to_lowercase().contains("readonly"),
            "{}",
            err.message
        );
    }

    #[tokio::test]
    async fn sample_database_has_the_shop_tables() {
        let pool = sample::open().await.unwrap();
        let s = schema(&pool).await.unwrap();
        let names: Vec<_> = tables(&s).iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            ["customers", "order_items", "orders", "payments", "products"]
        );
        assert_eq!(
            page(&pool, "main", "customers", None, 0, 1, None, None)
                .await
                .unwrap()
                .total,
            2418
        );
    }

    // --- running typed SQL ---

    #[tokio::test]
    async fn select_returns_columns_and_rows() {
        let pool = fixture().await;
        let r = run(&pool, "SELECT id, label FROM parent ORDER BY id", 100)
            .await
            .unwrap();
        assert_eq!(
            r.columns
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["id", "label"]
        );
        assert_eq!(r.rows.len(), 3);
        assert_eq!(r.rows[0], vec![json!(1), json!("b")]);
        assert_eq!(r.affected, None);
        assert!(!r.truncated);
    }

    #[tokio::test]
    async fn a_select_with_no_rows_still_has_columns() {
        let pool = fixture().await;
        let r = run(&pool, "SELECT id, label FROM parent WHERE id > 100", 100)
            .await
            .unwrap();
        assert!(r.rows.is_empty());
        assert_eq!(
            r.columns.len(),
            2,
            "columns come from describing the statement"
        );
        assert_eq!(r.affected, None);
    }

    #[tokio::test]
    async fn fetch_size_truncates_and_says_so() {
        let pool = sample::open().await.unwrap();
        let r = run(&pool, "SELECT * FROM customers", 50).await.unwrap();
        assert_eq!(r.rows.len(), 50);
        assert!(r.truncated);
        // The connection is usable straight afterwards.
        let again = run(&pool, "SELECT count(*) FROM customers", 5)
            .await
            .unwrap();
        assert_eq!(again.rows[0][0], json!(2418));
    }

    #[tokio::test]
    async fn commands_report_rows_affected() {
        let pool = fixture().await;
        let r = run(&pool, "UPDATE parent SET label = 'z' WHERE id < 3", 10)
            .await
            .unwrap();
        assert!(r.columns.is_empty());
        assert_eq!(r.affected, Some(2));
        let r = run(&pool, "CREATE TABLE made (x)", 10).await.unwrap();
        assert_eq!(r.affected, Some(0));
    }

    #[tokio::test]
    async fn errors_carry_a_position_in_the_statement() {
        let pool = fixture().await;
        let sql = "SELECT *\nFROM parent\nWHERE id IS NUL";
        let e = run(&pool, sql, 10).await.unwrap_err();
        assert_eq!(e.position, Some(sql.rfind("NUL").unwrap()), "{e:?}");
        assert!(!e.message.is_empty());

        let e = run(&pool, "SELECT nope FROM parent", 10).await.unwrap_err();
        assert_eq!(e.position, Some(7), "{e:?}");
    }

    #[tokio::test]
    async fn the_pool_survives_an_error() {
        let pool = fixture().await;
        assert!(run(&pool, "SELEC 1", 10).await.is_err());
        assert_eq!(run(&pool, "SELECT 1", 10).await.unwrap().rows.len(), 1);
    }

    #[tokio::test]
    async fn later_pages_skip_the_rows_already_shown() {
        let pool = open_memory().await.unwrap();
        let mut conn = pool.acquire().await.unwrap();
        let sql = "SELECT * FROM (VALUES (1), (2), (3), (4), (5)) ORDER BY 1 DESC";
        let mut seen = Vec::new();
        for (skip, more) in [(0, true), (2, true), (4, false)] {
            let page = run_from(&mut conn, sql, skip, 2).await.unwrap();
            assert_eq!(page.truncated, more, "skip {skip}");
            seen.extend(page.rows.into_iter().map(|mut r| r.remove(0).to_string()));
        }
        assert_eq!(seen.join(","), "5,4,3,2,1");
    }
}
