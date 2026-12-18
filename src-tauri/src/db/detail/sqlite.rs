use sqlx::sqlite::SqlitePool;
use sqlx::{AssertSqlSafe, Row};

use super::plan;
use super::{
    CheckConstraint, ColumnDetail, DdlOptions, ForeignKey, IndexDetail, Plan, TableDetail,
    TableStats,
};
use crate::db::TableKind;
use crate::db::drivers::sqlite::quote_ident;
use crate::error::{AppError, AppResult};

const SCHEMA: &str = "main";

/// (kind, CREATE statement) of a table or view, or `UnknownTable`.
async fn definition(pool: &SqlitePool, table: &str) -> AppResult<(TableKind, Option<String>)> {
    let row = sqlx::query(
        "SELECT type, sql FROM sqlite_master WHERE type IN ('table', 'view') AND name = ?1",
    )
    .bind(table)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::UnknownTable(table.to_string()))?;
    let kind = if row.try_get::<String, _>("type")? == "view" {
        TableKind::View
    } else {
        TableKind::Table
    };
    Ok((kind, row.try_get("sql")?))
}

async fn table_names(pool: &SqlitePool) -> AppResult<Vec<String>> {
    let rows = sqlx::query("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name")
        .fetch_all(pool)
        .await?;
    rows.iter().map(|r| Ok(r.try_get(0)?)).collect()
}

/// Outgoing foreign keys of one table. SQLite names none, so one is made up.
async fn foreign_keys_of(pool: &SqlitePool, table: &str) -> AppResult<Vec<ForeignKey>> {
    let rows = sqlx::query(AssertSqlSafe(format!(
        "PRAGMA foreign_key_list({})",
        quote_ident(table)
    )))
    .fetch_all(pool)
    .await?;
    let mut out: Vec<(i64, ForeignKey, Vec<Option<String>>)> = Vec::new();
    for r in &rows {
        let id: i64 = r.try_get("id")?;
        let from: String = r.try_get("from")?;
        let to: Option<String> = r.try_get("to")?;
        match out.iter_mut().find(|(i, _, _)| *i == id) {
            Some((_, fk, tos)) => {
                fk.from_columns.push(from);
                tos.push(to);
            }
            None => out.push((
                id,
                ForeignKey {
                    name: String::new(),
                    from_schema: SCHEMA.into(),
                    from_table: table.to_string(),
                    from_columns: vec![from],
                    to_schema: SCHEMA.into(),
                    to_table: r.try_get("table")?,
                    to_columns: vec![],
                    on_delete: r.try_get("on_delete")?,
                    on_update: r.try_get("on_update")?,
                },
                vec![to],
            )),
        }
    }
    let mut result = Vec::new();
    for (_, mut fk, tos) in out {
        // `REFERENCES parent` without columns means the parent's primary key.
        fk.to_columns = if tos.iter().all(Option::is_some) {
            tos.into_iter().flatten().collect()
        } else {
            primary_key_columns(pool, &fk.to_table)
                .await
                .unwrap_or_default()
        };
        fk.name = format!("{}_{}_fkey", fk.from_table, fk.from_columns.join("_"));
        result.push(fk);
    }
    Ok(result)
}

async fn primary_key_columns(pool: &SqlitePool, table: &str) -> AppResult<Vec<String>> {
    let rows = sqlx::query(AssertSqlSafe(format!(
        "PRAGMA table_info({})",
        quote_ident(table)
    )))
    .fetch_all(pool)
    .await?;
    let mut pk: Vec<(i64, String)> = Vec::new();
    for r in &rows {
        let n: i64 = r.try_get("pk")?;
        if n > 0 {
            pk.push((n, r.try_get("name")?));
        }
    }
    pk.sort();
    Ok(pk.into_iter().map(|(_, n)| n).collect())
}

pub async fn table_detail(pool: &SqlitePool, _schema: &str, table: &str) -> AppResult<TableDetail> {
    let (kind, _) = definition(pool, table).await?;
    let info = sqlx::query(AssertSqlSafe(format!(
        "PRAGMA table_info({})",
        quote_ident(table)
    )))
    .fetch_all(pool)
    .await?;
    let pk_columns = primary_key_columns(pool, table).await?;

    // Indexes, with the columns of each.
    let list = sqlx::query(AssertSqlSafe(format!(
        "PRAGMA index_list({})",
        quote_ident(table)
    )))
    .fetch_all(pool)
    .await?;
    let mut indexes: Vec<IndexDetail> = Vec::new();
    for r in &list {
        let name: String = r.try_get("name")?;
        let cols = sqlx::query(AssertSqlSafe(format!(
            "PRAGMA index_info({})",
            quote_ident(&name)
        )))
        .fetch_all(pool)
        .await?;
        let mut columns = Vec::new();
        for c in &cols {
            // Expression indexes have no column name.
            columns.push(
                c.try_get::<Option<String>, _>("name")?
                    .unwrap_or_else(|| "(expression)".into()),
            );
        }
        indexes.push(IndexDetail {
            primary: r.try_get::<String, _>("origin")? == "pk",
            unique: r.try_get::<i64, _>("unique")? != 0,
            method: "btree".into(),
            size_bytes: None,
            name,
            columns,
        });
    }
    // An INTEGER PRIMARY KEY is the rowid and has no index of its own.
    if !pk_columns.is_empty() && !indexes.iter().any(|i| i.primary) {
        indexes.insert(
            0,
            IndexDetail {
                name: "primary key".into(),
                columns: pk_columns.clone(),
                method: "rowid".into(),
                unique: true,
                primary: true,
                size_bytes: None,
            },
        );
    }

    let foreign_keys = foreign_keys_of(pool, table).await?;
    let mut referenced_by = Vec::new();
    for other in table_names(pool).await? {
        for fk in foreign_keys_of(pool, &other).await? {
            if fk.to_table.eq_ignore_ascii_case(table) {
                referenced_by.push(fk);
            }
        }
    }

    let mut columns = Vec::new();
    for r in &info {
        let name: String = r.try_get("name")?;
        let mut keys = Vec::new();
        if pk_columns.contains(&name) {
            keys.push("PK".to_string());
        }
        if foreign_keys.iter().any(|f| f.from_columns.contains(&name)) {
            keys.push("FK".into());
        }
        if indexes
            .iter()
            .any(|i| !i.primary && i.unique && i.columns == [name.clone()])
        {
            keys.push("UQ".into());
        } else if indexes
            .iter()
            .any(|i| !i.primary && !i.unique && i.columns.contains(&name))
        {
            keys.push("IDX".into());
        }
        columns.push(ColumnDetail {
            data_type: r.try_get("type")?,
            not_null: r.try_get::<i64, _>("notnull")? != 0,
            default: r.try_get("dflt_value")?,
            // A lone INTEGER PRIMARY KEY fills itself in.
            generated: (pk_columns == [name.clone()]
                && r.try_get::<String, _>("type")?
                    .eq_ignore_ascii_case("integer"))
            .then(|| "rowid".to_string()),
            keys,
            comment: None,
            name,
        });
    }

    Ok(TableDetail {
        schema: SCHEMA.into(),
        name: table.to_string(),
        kind,
        columns,
        indexes,
        foreign_keys,
        referenced_by,
        // SQLite keeps CHECKs inside the CREATE statement only; the DDL tab shows them.
        checks: Vec::<CheckConstraint>::new(),
        stats: TableStats::default(),
    })
}

pub async fn table_ddl(
    pool: &SqlitePool,
    _schema: &str,
    table: &str,
    options: DdlOptions,
) -> AppResult<String> {
    let (_, sql) = definition(pool, table).await?;
    let mut out = sql
        .unwrap_or_default()
        .trim_end()
        .trim_end_matches(';')
        .to_string();
    out.push_str(";\n");
    if options.indexes {
        let rows = sqlx::query("SELECT sql FROM sqlite_master WHERE type = 'index' AND tbl_name = ?1 AND sql IS NOT NULL ORDER BY name")
            .bind(table)
            .fetch_all(pool)
            .await?;
        for r in rows {
            let sql: String = r.try_get(0)?;
            out.push('\n');
            out.push_str(sql.trim_end().trim_end_matches(';'));
            out.push_str(";\n");
        }
    }
    Ok(out)
}

pub async fn relations(pool: &SqlitePool, _schema: &str) -> AppResult<Vec<ForeignKey>> {
    let mut all = Vec::new();
    for t in table_names(pool).await? {
        all.extend(foreign_keys_of(pool, &t).await?);
    }
    Ok(all)
}

/// SQLite only plans; it has no way to time a statement. The connection is put
/// in `query_only` for the duration, so nothing here can write.
pub async fn explain(pool: &SqlitePool, sql: &str) -> AppResult<Plan> {
    let mut conn = pool.acquire().await?;
    sqlx::query("PRAGMA query_only = ON")
        .execute(&mut *conn)
        .await?;
    let result = sqlx::query(AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
        .fetch_all(&mut *conn)
        .await;
    sqlx::query("PRAGMA query_only = OFF")
        .execute(&mut *conn)
        .await?;
    let rows = result?;
    let mut flat = Vec::new();
    for r in &rows {
        flat.push((
            r.try_get::<i64, _>(0)?,
            r.try_get::<i64, _>(1)?,
            r.try_get::<String, _>(3)?,
        ));
    }
    Ok(plan::parse_sqlite(&flat))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::drivers::sqlite::open_memory;

    async fn fixture() -> SqlitePool {
        let pool = open_memory().await.unwrap();
        for sql in [
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE, country TEXT DEFAULT 'GB', plan TEXT)",
            "CREATE INDEX customers_country_plan ON customers (country, plan)",
            "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL REFERENCES customers (id) ON DELETE CASCADE, \
               total REAL, CHECK (total >= 0))",
            "CREATE TABLE lines (order_id INTEGER, n INTEGER, sku TEXT, PRIMARY KEY (order_id, n), FOREIGN KEY (order_id) REFERENCES orders)",
            "CREATE VIEW big AS SELECT * FROM orders WHERE total > 100",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        pool
    }

    #[tokio::test]
    async fn detail_reports_columns_keys_and_defaults() {
        let pool = fixture().await;
        let d = table_detail(&pool, "main", "customers").await.unwrap();
        assert_eq!(d.kind, TableKind::Table);
        let by = |n: &str| d.columns.iter().find(|c| c.name == n).unwrap().clone();
        assert_eq!(by("id").keys, ["PK"]);
        assert_eq!(by("id").generated.as_deref(), Some("rowid"));
        assert_eq!(by("email").keys, ["UQ"]);
        assert!(by("email").not_null);
        assert_eq!(by("country").keys, ["IDX"]);
        assert_eq!(by("country").default.as_deref(), Some("'GB'"));
        assert!(d.indexes.iter().any(|i| i.name == "customers_country_plan"
            && i.columns == ["country", "plan"]
            && !i.unique));
        assert!(
            d.indexes.iter().any(|i| i.primary && i.columns == ["id"]),
            "the rowid key is listed"
        );
        assert!(d.indexes.iter().any(|i| i.unique && i.columns == ["email"]));
    }

    #[tokio::test]
    async fn foreign_keys_run_both_ways_and_default_to_the_parent_key() {
        let pool = fixture().await;
        let orders = table_detail(&pool, "main", "orders").await.unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
        let fk = &orders.foreign_keys[0];
        assert_eq!(
            (
                fk.to_table.as_str(),
                fk.to_columns.clone(),
                fk.on_delete.as_str()
            ),
            ("customers", vec!["id".to_string()], "CASCADE")
        );
        assert_eq!(
            orders
                .columns
                .iter()
                .find(|c| c.name == "customer_id")
                .unwrap()
                .keys,
            ["FK"]
        );
        assert_eq!(orders.referenced_by.len(), 1);
        assert_eq!(orders.referenced_by[0].from_table, "lines");
        assert_eq!(
            orders.referenced_by[0].to_columns,
            ["id"],
            "REFERENCES orders alone means its primary key"
        );

        let customers = table_detail(&pool, "main", "customers").await.unwrap();
        assert_eq!(customers.referenced_by[0].from_table, "orders");
        let lines = table_detail(&pool, "main", "lines").await.unwrap();
        assert_eq!(
            lines
                .columns
                .iter()
                .filter(|c| c.keys.contains(&"PK".to_string()))
                .count(),
            2,
            "composite key"
        );
    }

    #[tokio::test]
    async fn views_and_unknown_tables() {
        let pool = fixture().await;
        let v = table_detail(&pool, "main", "big").await.unwrap();
        assert_eq!(v.kind, TableKind::View);
        assert_eq!(v.columns.len(), 3);
        assert!(matches!(
            table_detail(&pool, "main", "nope").await,
            Err(AppError::UnknownTable(_))
        ));
        assert!(matches!(
            table_ddl(&pool, "main", "nope", DdlOptions::default()).await,
            Err(AppError::UnknownTable(_))
        ));
    }

    #[tokio::test]
    async fn ddl_includes_indexes_unless_switched_off() {
        let pool = fixture().await;
        let with = table_ddl(&pool, "main", "customers", DdlOptions::default())
            .await
            .unwrap();
        assert!(with.starts_with("CREATE TABLE customers"));
        assert!(with.contains("CREATE INDEX customers_country_plan ON customers (country, plan);"));
        let without = table_ddl(
            &pool,
            "main",
            "customers",
            DdlOptions {
                indexes: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!without.contains("CREATE INDEX"));
        assert!(without.trim_end().ends_with(';'));
        let view = table_ddl(&pool, "main", "big", DdlOptions::default())
            .await
            .unwrap();
        assert!(view.starts_with("CREATE VIEW big"));
    }

    #[tokio::test]
    async fn relations_lists_every_foreign_key() {
        let pool = fixture().await;
        let r = relations(&pool, "main").await.unwrap();
        let pairs: Vec<_> = r
            .iter()
            .map(|f| (f.from_table.as_str(), f.to_table.as_str()))
            .collect();
        assert_eq!(pairs, [("lines", "orders"), ("orders", "customers")]);
    }

    #[tokio::test]
    async fn explain_shows_the_plan_and_never_writes() {
        let pool = fixture().await;
        let p = explain(&pool, "SELECT * FROM orders WHERE customer_id = 1")
            .await
            .unwrap();
        assert!(p.root.is_some() && !p.analyzed);
        assert!(p.raw.contains("orders"));

        // Even a statement that would write is only planned, and the pool is left usable.
        sqlx::query("INSERT INTO customers (email) VALUES ('a@x.io')")
            .execute(&pool)
            .await
            .unwrap();
        explain(&pool, "DELETE FROM customers").await.unwrap();
        let n: i64 = sqlx::query("SELECT count(*) FROM customers")
            .fetch_one(&pool)
            .await
            .unwrap()
            .try_get(0)
            .unwrap();
        assert_eq!(n, 1);
        sqlx::query("INSERT INTO customers (email) VALUES ('b@x.io')")
            .execute(&pool)
            .await
            .expect("query_only was switched back off");

        assert!(explain(&pool, "SELEC nope").await.is_err());
        sqlx::query("INSERT INTO customers (email) VALUES ('c@x.io')")
            .execute(&pool)
            .await
            .expect("and after an error too");
    }
}
