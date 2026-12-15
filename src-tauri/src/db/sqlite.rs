use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions, SqliteRow};
use sqlx::{AssertSqlSafe, Row, ValueRef};

use super::{ColumnInfo, Page, Schema, Sort, SortDir, TableInfo, TableKind};
use crate::error::{AppError, AppResult};

/// Largest integer a JavaScript number holds exactly. Bigger values go to the
/// front end as strings so they are not silently rounded.
const JS_SAFE_INT: i64 = 9_007_199_254_740_991;
pub const MAX_PAGE_SIZE: i64 = 1000;

/// Open an existing database file. Never creates one: a mistyped path should
/// be an error, not a new empty file.
pub async fn open_file(path: &Path) -> AppResult<SqlitePool> {
    if !path.is_file() {
        return Err(AppError::Invalid(format!(
            "{} is not a file",
            path.display()
        )));
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(5))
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

/// Open a file, read its version, and close it again. Returns the version and
/// how long opening took in milliseconds.
pub async fn test_file(path: &Path) -> AppResult<(String, u128)> {
    let started = Instant::now();
    let pool = open_file(path).await?;
    let version = version(&pool).await?;
    let elapsed = started.elapsed().as_millis();
    pool.close().await;
    Ok((version, elapsed))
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
        });
    }
    Ok(Schema {
        version: version(pool).await?,
        tables,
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

/// One page of a table or view. Table and sort column names come from the
/// caller, so both are checked against the real schema before they are quoted
/// into the statement. That check, plus `quote_ident`, is what makes the
/// `AssertSqlSafe` wrappers here sound.
pub async fn page(
    pool: &SqlitePool,
    table: &str,
    sort: Option<&Sort>,
    offset: i64,
    limit: i64,
) -> AppResult<Page> {
    let known = schema(pool).await?;
    let info = known
        .tables
        .iter()
        .find(|t| t.name == table)
        .ok_or_else(|| AppError::UnknownTable(table.to_string()))?;

    let order = match sort {
        Some(s) => {
            if !info.columns.iter().any(|c| c.name == s.column) {
                return Err(AppError::UnknownColumn(s.column.clone()));
            }
            let dir = match s.dir {
                SortDir::Asc => "ASC",
                SortDir::Desc => "DESC",
            };
            format!(" ORDER BY {} {}", quote_ident(&s.column), dir)
        }
        None => String::new(),
    };

    let quoted = quote_ident(table);
    let total: i64 = sqlx::query(AssertSqlSafe(format!("SELECT count(*) FROM {quoted}")))
        .fetch_one(pool)
        .await?
        .try_get(0)?;

    let limit = limit.clamp(1, MAX_PAGE_SIZE);
    let offset = offset.max(0);
    let rows = sqlx::query(AssertSqlSafe(format!(
        "SELECT * FROM {quoted}{order} LIMIT ?1 OFFSET ?2"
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
    use crate::db::sample;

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
        let names: Vec<_> = s.tables.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["child", "odd \"name\"", "parent", "labels"]);
        assert_eq!(s.tables[3].kind, TableKind::View);
        assert!(!s.version.is_empty());
    }

    #[tokio::test]
    async fn reports_column_details() {
        let pool = fixture().await;
        let s = schema(&pool).await.unwrap();
        let child = s.tables.iter().find(|t| t.name == "child").unwrap();
        let parent_id = child
            .columns
            .iter()
            .find(|c| c.name == "parent_id")
            .unwrap();
        assert!(parent_id.foreign_key);
        assert_eq!(parent_id.data_type, "INTEGER");
        let id = &child.columns[0];
        assert!(id.primary_key && !id.foreign_key);
        let parent = s.tables.iter().find(|t| t.name == "parent").unwrap();
        assert!(parent.columns[1].not_null);
        // A column declared without a type comes back with an empty type.
        let odd = s.tables.iter().find(|t| t.name == "odd \"name\"").unwrap();
        assert_eq!(odd.columns[0].data_type, "");
    }

    #[tokio::test]
    async fn pages_and_counts() {
        let pool = fixture().await;
        let p = page(&pool, "parent", None, 1, 1).await.unwrap();
        assert_eq!(p.total, 3);
        assert_eq!(p.rows, vec![vec![json!(2), json!("a")]]);
    }

    #[tokio::test]
    async fn sorts_both_ways() {
        let pool = fixture().await;
        let sort = |dir| Sort {
            column: "label".into(),
            dir,
        };
        let asc = page(&pool, "parent", Some(&sort(SortDir::Asc)), 0, 10)
            .await
            .unwrap();
        let desc = page(&pool, "parent", Some(&sort(SortDir::Desc)), 0, 10)
            .await
            .unwrap();
        let labels = |p: &Page| p.rows.iter().map(|r| r[1].clone()).collect::<Vec<_>>();
        assert_eq!(labels(&asc), [json!("a"), json!("b"), json!("c")]);
        assert_eq!(labels(&desc), [json!("c"), json!("b"), json!("a")]);
    }

    #[tokio::test]
    async fn decodes_each_storage_class() {
        let pool = fixture().await;
        let p = page(&pool, "child", None, 0, 10).await.unwrap();
        // id, parent_id, note, score, big, raw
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
            page(&pool, "nope", None, 0, 10).await,
            Err(AppError::UnknownTable(_))
        ));
        let bad = Sort {
            column: "id\"; DROP TABLE parent; --".into(),
            dir: SortDir::Asc,
        };
        assert!(matches!(
            page(&pool, "parent", Some(&bad), 0, 10).await,
            Err(AppError::UnknownColumn(_))
        ));
        // The table is still there.
        assert_eq!(page(&pool, "parent", None, 0, 10).await.unwrap().total, 3);
    }

    #[tokio::test]
    async fn quoted_table_names_work() {
        let pool = fixture().await;
        let p = page(&pool, "odd \"name\"", None, 0, 10).await.unwrap();
        assert_eq!(p.total, 0);
    }

    #[tokio::test]
    async fn clamps_page_size_and_negative_offset() {
        let pool = fixture().await;
        let p = page(&pool, "parent", None, -5, 0).await.unwrap();
        assert_eq!(p.rows.len(), 1); // limit raised to 1, offset to 0
    }

    #[tokio::test]
    async fn open_file_does_not_create_missing_files() {
        let path = std::env::temp_dir().join("recordpro-test-missing.sqlite");
        let _ = std::fs::remove_file(&path);
        assert!(open_file(&path).await.is_err());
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
        let result = open_file(&path).await;
        let _ = std::fs::remove_file(&path);
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn sample_database_has_the_shop_tables() {
        let pool = sample::open().await.unwrap();
        let s = schema(&pool).await.unwrap();
        let names: Vec<_> = s.tables.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            ["customers", "order_items", "orders", "payments", "products"]
        );
        assert_eq!(
            page(&pool, "customers", None, 0, 1).await.unwrap().total,
            2418
        );
    }
}
