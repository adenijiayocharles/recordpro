use sqlx::mysql::{MySqlPool, MySqlRow};
use sqlx::{AssertSqlSafe, Row};

use super::plan;
use super::{
    CheckConstraint, ColumnDetail, DdlOptions, ForeignKey, IndexDetail, Plan, TableDetail,
    TableStats,
};
use crate::db::TableKind;
use crate::db::drivers::mysql::quote_ident;
use crate::error::{AppError, AppResult};

/// Text out of a column that may arrive as bytes (information_schema and SHOW
/// output use utf8 or binary depending on the server).
fn text(r: &MySqlRow, i: usize) -> AppResult<Option<String>> {
    if let Ok(v) = r.try_get_unchecked::<Option<String>, _>(i) {
        return Ok(v);
    }
    Ok(r.try_get_unchecked::<Option<Vec<u8>>, _>(i)?
        .map(|b| String::from_utf8_lossy(&b).into_owned()))
}

fn req(r: &MySqlRow, i: usize) -> AppResult<String> {
    Ok(text(r, i)?.unwrap_or_default())
}

fn numeric_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    [
        "int", "decimal", "numeric", "float", "double", "bit", "real",
    ]
    .iter()
    .any(|k| t.starts_with(k) || t.contains(k))
}

/// The default as SQL would write it: literals quoted, expressions as they are.
fn default_text(raw: Option<String>, column_type: &str, extra: &str) -> Option<String> {
    let raw = raw?;
    if extra.to_ascii_uppercase().contains("DEFAULT_GENERATED") {
        return Some(raw);
    }
    if numeric_type(column_type) && raw.parse::<f64>().is_ok() {
        return Some(raw);
    }
    Some(format!("'{}'", raw.replace('\'', "''")))
}

fn rows_to_fks(rows: &[MySqlRow]) -> AppResult<Vec<ForeignKey>> {
    // One row per column of each key; gather them in order.
    let mut out: Vec<ForeignKey> = Vec::new();
    for r in rows {
        let (name, fs, ft) = (req(r, 0)?, req(r, 1)?, req(r, 2)?);
        let (col, to_col) = (req(r, 3)?, req(r, 7)?);
        match out
            .iter_mut()
            .find(|f| f.name == name && f.from_schema == fs && f.from_table == ft)
        {
            Some(f) => {
                f.from_columns.push(col);
                f.to_columns.push(to_col);
            }
            None => out.push(ForeignKey {
                name,
                from_schema: fs,
                from_table: ft,
                from_columns: vec![col],
                to_schema: req(r, 5)?,
                to_table: req(r, 6)?,
                to_columns: vec![to_col],
                on_update: req(r, 8)?,
                on_delete: req(r, 9)?,
            }),
        }
    }
    Ok(out)
}

const FK_SELECT: &str = "SELECT CAST(k.CONSTRAINT_NAME AS CHAR), CAST(k.TABLE_SCHEMA AS CHAR), CAST(k.TABLE_NAME AS CHAR), CAST(k.COLUMN_NAME AS CHAR), \
    k.ORDINAL_POSITION, CAST(k.REFERENCED_TABLE_SCHEMA AS CHAR), CAST(k.REFERENCED_TABLE_NAME AS CHAR), CAST(k.REFERENCED_COLUMN_NAME AS CHAR), \
    CAST(r.UPDATE_RULE AS CHAR), CAST(r.DELETE_RULE AS CHAR) \
    FROM information_schema.KEY_COLUMN_USAGE k \
    JOIN information_schema.REFERENTIAL_CONSTRAINTS r ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME AND r.TABLE_NAME = k.TABLE_NAME \
    WHERE k.REFERENCED_TABLE_NAME IS NOT NULL AND ";

pub async fn table_detail(pool: &MySqlPool, schema: &str, table: &str) -> AppResult<TableDetail> {
    let head = sqlx::query(
        "SELECT CAST(TABLE_TYPE AS CHAR), CAST(TABLE_ROWS AS SIGNED), CAST(DATA_LENGTH + INDEX_LENGTH AS SIGNED), CAST(TABLE_COMMENT AS CHAR) \
         FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::UnknownTable(format!("{schema}.{table}")))?;
    let is_view = req(&head, 0)?.contains("VIEW");

    let col_rows = sqlx::query(
        "SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), IS_NULLABLE = 'NO', CAST(COLUMN_DEFAULT AS CHAR), CAST(EXTRA AS CHAR), \
                CAST(COLUMN_COMMENT AS CHAR) \
         FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await?;

    let stat_rows = sqlx::query(
        "SELECT CAST(INDEX_NAME AS CHAR), NON_UNIQUE, CAST(COLUMN_NAME AS CHAR), CAST(INDEX_TYPE AS CHAR) \
         FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY INDEX_NAME, SEQ_IN_INDEX",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await?;
    let mut indexes: Vec<IndexDetail> = Vec::new();
    for r in &stat_rows {
        let name = req(r, 0)?;
        let col = text(r, 2)?.unwrap_or_else(|| "(expression)".into());
        match indexes.iter_mut().find(|i| i.name == name) {
            Some(i) => i.columns.push(col),
            None => indexes.push(IndexDetail {
                primary: name == "PRIMARY",
                unique: r.try_get::<i64, _>(1)? == 0,
                method: req(r, 3)?.to_lowercase(),
                size_bytes: None,
                columns: vec![col],
                name,
            }),
        }
    }
    // Index sizes sit in a system table that not every account may read.
    if let Ok(rows) = sqlx::query(
        "SELECT CAST(index_name AS CHAR), CAST(stat_value * @@innodb_page_size AS SIGNED) FROM mysql.innodb_index_stats \
         WHERE database_name = ? AND table_name = ? AND stat_name = 'size'",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await
    {
        for r in &rows {
            if let (Some(name), Ok(size)) = (text(r, 0)?, r.try_get::<i64, _>(1))
                && let Some(i) = indexes.iter_mut().find(|i| i.name == name)
            {
                i.size_bytes = Some(size);
            }
        }
    }
    indexes.sort_by(|a, b| b.primary.cmp(&a.primary).then(a.name.cmp(&b.name)));

    let foreign_keys = rows_to_fks(
        &sqlx::query(AssertSqlSafe(format!("{FK_SELECT}k.TABLE_SCHEMA = ? AND k.TABLE_NAME = ? ORDER BY k.CONSTRAINT_NAME, k.ORDINAL_POSITION")))
            .bind(schema)
            .bind(table)
            .fetch_all(pool)
            .await?,
    )?;
    let referenced_by = rows_to_fks(
        &sqlx::query(AssertSqlSafe(format!(
            "{FK_SELECT}k.REFERENCED_TABLE_SCHEMA = ? AND k.REFERENCED_TABLE_NAME = ? ORDER BY k.TABLE_NAME, k.CONSTRAINT_NAME, k.ORDINAL_POSITION"
        )))
        .bind(schema)
        .bind(table)
        .fetch_all(pool)
        .await?,
    )?;

    // CHECK constraints exist from MySQL 8.0.16; older servers just have none.
    let mut checks = Vec::new();
    if let Ok(rows) = sqlx::query(
        "SELECT CAST(cc.CONSTRAINT_NAME AS CHAR), CAST(cc.CHECK_CLAUSE AS CHAR) FROM information_schema.TABLE_CONSTRAINTS tc \
         JOIN information_schema.CHECK_CONSTRAINTS cc ON cc.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA AND cc.CONSTRAINT_NAME = tc.CONSTRAINT_NAME \
         WHERE tc.TABLE_SCHEMA = ? AND tc.TABLE_NAME = ? AND tc.CONSTRAINT_TYPE = 'CHECK' ORDER BY cc.CONSTRAINT_NAME",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await
    {
        for r in &rows {
            checks.push(CheckConstraint { name: req(r, 0)?, definition: format!("CHECK {}", req(r, 1)?) });
        }
    }

    let mut columns = Vec::new();
    for r in &col_rows {
        let name = req(r, 0)?;
        let data_type = req(r, 1)?;
        let extra = req(r, 4)?;
        let mut keys = Vec::new();
        if indexes
            .iter()
            .any(|i| i.primary && i.columns.contains(&name))
        {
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
        if checks
            .iter()
            .any(|c| c.definition.contains(&format!("`{name}`")))
        {
            keys.push("CHECK".into());
        }
        let lower = extra.to_ascii_lowercase();
        let comment = req(r, 5)?;
        columns.push(ColumnDetail {
            default: if lower.contains("generated") && !lower.contains("default_generated") {
                None
            } else {
                default_text(text(r, 3)?, &data_type, &extra)
            },
            generated: if lower.contains("auto_increment") {
                Some("auto_increment".into())
            } else if lower.contains("virtual generated") || lower.contains("stored generated") {
                Some("generated".into())
            } else {
                None
            },
            not_null: r.try_get::<i64, _>(2)? != 0,
            comment: (!comment.is_empty()).then_some(comment),
            keys,
            data_type,
            name,
        });
    }

    let table_comment = req(&head, 3)?;
    Ok(TableDetail {
        schema: schema.into(),
        name: table.into(),
        kind: if is_view {
            TableKind::View
        } else {
            TableKind::Table
        },
        columns,
        indexes,
        foreign_keys,
        referenced_by,
        checks,
        stats: TableStats {
            rows_estimate: if is_view {
                None
            } else {
                head.try_get::<Option<i64>, _>(1)?
            },
            total_bytes: if is_view {
                None
            } else {
                head.try_get::<Option<i64>, _>(2)?
            },
            owner: None,
            last_analyzed: None,
            comment: (!is_view && !table_comment.is_empty()).then_some(table_comment),
        },
    })
}

/// MySQL writes its own DDL. Its indexes and comments live inside the CREATE
/// statement, so those two options cannot be left out; only qualifying applies.
pub async fn table_ddl(
    pool: &MySqlPool,
    schema: &str,
    table: &str,
    options: DdlOptions,
) -> AppResult<String> {
    let exists = sqlx::query(
        "SELECT 1 FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(pool)
    .await?
    .is_some();
    if !exists {
        return Err(AppError::UnknownTable(format!("{schema}.{table}")));
    }
    let qualified = format!("{}.{}", quote_ident(schema), quote_ident(table));
    let row = sqlx::raw_sql(AssertSqlSafe(format!("SHOW CREATE TABLE {qualified}")))
        .fetch_one(pool)
        .await?;
    let mut ddl = req(&row, 1)?;
    if options.qualify {
        for kw in ["CREATE TABLE ", "VIEW "] {
            let bare = format!("{kw}{}", quote_ident(table));
            if let Some(at) = ddl.find(&bare) {
                ddl.replace_range(at..at + bare.len(), &format!("{kw}{qualified}"));
                break;
            }
        }
    }
    Ok(format!("{};\n", ddl.trim_end().trim_end_matches(';')))
}

pub async fn relations(pool: &MySqlPool, schema: &str) -> AppResult<Vec<ForeignKey>> {
    rows_to_fks(
        &sqlx::query(AssertSqlSafe(format!("{FK_SELECT}k.TABLE_SCHEMA = ? AND k.REFERENCED_TABLE_SCHEMA = k.TABLE_SCHEMA ORDER BY k.TABLE_NAME, k.CONSTRAINT_NAME, k.ORDINAL_POSITION")))
            .bind(schema)
            .fetch_all(pool)
            .await?,
    )
}

/// In a READ ONLY transaction that is always rolled back. `EXPLAIN ANALYZE`
/// needs MySQL 8.0.18; the plain form uses the same tree format from 8.0.16.
pub async fn explain(pool: &MySqlPool, sql: &str, analyze: bool) -> AppResult<Plan> {
    let mut conn = pool.acquire().await?;
    sqlx::raw_sql("START TRANSACTION READ ONLY")
        .execute(&mut *conn)
        .await?;
    let prefix = if analyze {
        "EXPLAIN ANALYZE"
    } else {
        "EXPLAIN FORMAT=TREE"
    };
    let result = sqlx::raw_sql(AssertSqlSafe(format!("{prefix} {sql}")))
        .fetch_all(&mut *conn)
        .await;
    let _ = sqlx::raw_sql("ROLLBACK").execute(&mut *conn).await;
    let rows = result?;
    let mut raw = String::new();
    for r in &rows {
        raw.push_str(&req(r, 0)?);
        raw.push('\n');
    }
    let mut plan = plan::parse_mysql_tree(&raw);
    plan.analyzed = analyze;
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::config::{ConnectionConfig, Driver};
    use crate::db::drivers::mysql::connect;

    #[test]
    fn defaults_are_quoted_unless_numeric_or_expressions() {
        assert_eq!(
            default_text(Some("free".into()), "varchar(20)", ""),
            Some("'free'".into())
        );
        assert_eq!(default_text(Some("0".into()), "int", ""), Some("0".into()));
        assert_eq!(
            default_text(Some("0.00".into()), "decimal(10,2)", ""),
            Some("0.00".into())
        );
        assert_eq!(
            default_text(Some("it's".into()), "text", ""),
            Some("'it''s'".into())
        );
        assert_eq!(
            default_text(
                Some("CURRENT_TIMESTAMP".into()),
                "datetime",
                "DEFAULT_GENERATED"
            ),
            Some("CURRENT_TIMESTAMP".into())
        );
        assert_eq!(default_text(None, "int", ""), None);
    }

    fn cfg() -> Option<ConnectionConfig> {
        let host = std::env::var("RECORDPRO_TEST_MYSQL_HOST").ok()?;
        let var = |k: &str, d: &str| {
            std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
        };
        let mut c = ConnectionConfig::sqlite("my-detail".into(), "my-detail".into(), String::new());
        c.driver = Driver::Mysql;
        c.file = None;
        c.host = host;
        c.port = var("PORT", "3306").parse().unwrap();
        c.user = var("USER", "root");
        c.database = var("DB", "rp_test");
        Some(c)
    }

    async fn live() -> Option<MySqlPool> {
        let c = cfg()?;
        let pool = connect(
            &c,
            std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD")
                .ok()
                .filter(|p| !p.is_empty())
                .as_deref(),
            None,
        )
        .await
        .expect("connect");
        for sql in [
            "DROP VIEW IF EXISTS big",
            "DROP TABLE IF EXISTS payments",
            "DROP TABLE IF EXISTS orders",
            "DROP TABLE IF EXISTS customers",
            "CREATE TABLE customers (id BIGINT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(80) NOT NULL, email VARCHAR(255) NOT NULL, country CHAR(2) NOT NULL, \
               plan VARCHAR(20) NOT NULL DEFAULT 'free' COMMENT 'free, starter, growth', mrr DECIMAL(10,2) DEFAULT 0, \
               created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP, UNIQUE KEY customers_email_key (email), KEY customers_country_plan_idx (country, plan), \
               CONSTRAINT customers_plan_check CHECK (plan IN ('free', 'starter', 'growth'))) COMMENT = 'One row per account'",
            "CREATE TABLE orders (id BIGINT AUTO_INCREMENT PRIMARY KEY, customer_id BIGINT NOT NULL, total DECIMAL(12,2), \
               CONSTRAINT orders_customer_fk FOREIGN KEY (customer_id) REFERENCES customers (id) ON DELETE RESTRICT ON UPDATE CASCADE)",
            "CREATE TABLE payments (id BIGINT AUTO_INCREMENT PRIMARY KEY, order_id BIGINT, CONSTRAINT payments_order_fk FOREIGN KEY (order_id) REFERENCES orders (id))",
            "CREATE VIEW big AS SELECT id FROM orders WHERE total > 100",
            "INSERT INTO customers (name, email, country) VALUES ('a', 'a@x.io', 'GB'), ('b', 'b@x.io', 'GB')",
            "ANALYZE TABLE customers",
        ] {
            sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        Some(pool)
    }

    #[tokio::test]
    async fn live_detail() {
        let Some(pool) = live().await else { return };
        let db = cfg().unwrap().database;
        let d = table_detail(&pool, &db, "customers").await.unwrap();
        let by = |n: &str| d.columns.iter().find(|c| c.name == n).unwrap().clone();
        assert_eq!(by("id").keys, ["PK"]);
        assert_eq!(by("id").generated.as_deref(), Some("auto_increment"));
        assert_eq!(by("email").keys, ["UQ"]);
        assert_eq!(by("country").keys, ["IDX"]);
        assert_eq!(by("plan").keys, ["IDX", "CHECK"]);
        assert_eq!(by("plan").default.as_deref(), Some("'free'"));
        assert_eq!(by("plan").comment.as_deref(), Some("free, starter, growth"));
        assert_eq!(by("mrr").default.as_deref(), Some("0.00"));
        assert_eq!(
            by("created_at").default.as_deref(),
            Some("CURRENT_TIMESTAMP")
        );
        assert!(by("name").not_null && !by("mrr").not_null);
        assert!(d.indexes[0].primary, "primary key listed first");
        assert!(
            d.indexes
                .iter()
                .any(|i| i.name == "customers_country_plan_idx"
                    && i.columns == ["country", "plan"]
                    && i.method == "btree")
        );
        assert_eq!(d.checks.len(), 1);
        assert!(d.checks[0].definition.starts_with("CHECK"));
        assert_eq!(d.referenced_by.len(), 1);
        let fk = &d.referenced_by[0];
        assert_eq!(
            (
                fk.from_table.as_str(),
                fk.on_delete.as_str(),
                fk.on_update.as_str()
            ),
            ("orders", "RESTRICT", "CASCADE")
        );
        assert_eq!(d.stats.comment.as_deref(), Some("One row per account"));
        assert!(d.stats.total_bytes.unwrap() > 0);

        let o = table_detail(&pool, &db, "orders").await.unwrap();
        assert_eq!((o.foreign_keys.len(), o.referenced_by.len()), (1, 1));
        assert_eq!(
            o.columns
                .iter()
                .find(|c| c.name == "customer_id")
                .unwrap()
                .keys,
            ["FK", "IDX"]
        );
        let v = table_detail(&pool, &db, "big").await.unwrap();
        assert_eq!(v.kind, TableKind::View);
        assert!(v.stats.rows_estimate.is_none());
        assert!(matches!(
            table_detail(&pool, &db, "nope").await,
            Err(AppError::UnknownTable(_))
        ));
    }

    #[tokio::test]
    async fn live_ddl_relations_and_explain() {
        let Some(pool) = live().await else { return };
        let db = cfg().unwrap().database;
        let ddl = table_ddl(&pool, &db, "customers", DdlOptions::default())
            .await
            .unwrap();
        assert!(
            ddl.starts_with(&format!("CREATE TABLE `{db}`.`customers` (")),
            "{ddl}"
        );
        assert!(ddl.contains("UNIQUE KEY `customers_email_key` (`email`)"));
        assert!(ddl.trim_end().ends_with(';'));
        let bare = table_ddl(
            &pool,
            &db,
            "customers",
            DdlOptions {
                qualify: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(bare.starts_with("CREATE TABLE `customers` ("));
        let view = table_ddl(&pool, &db, "big", DdlOptions::default())
            .await
            .unwrap();
        assert!(view.contains("VIEW"), "{view}");
        assert!(matches!(
            table_ddl(&pool, &db, "nope", DdlOptions::default()).await,
            Err(AppError::UnknownTable(_))
        ));

        let rel = relations(&pool, &db).await.unwrap();
        let pairs: Vec<_> = rel
            .iter()
            .map(|f| (f.from_table.as_str(), f.to_table.as_str()))
            .filter(|(from, _)| matches!(*from, "orders" | "payments"))
            .collect();
        assert_eq!(pairs, [("orders", "customers"), ("payments", "orders")]);

        let p = explain(&pool, "SELECT * FROM customers WHERE id = 1", false)
            .await
            .unwrap();
        assert!(p.root.is_some() && !p.analyzed, "{}", p.raw);
        let a = explain(&pool, "SELECT * FROM customers WHERE country = 'GB'", true)
            .await
            .unwrap();
        assert!(a.analyzed && a.execution_ms.is_some(), "{}", a.raw);
        assert_eq!(a.root.as_ref().unwrap().actual_rows, Some(2.0), "{}", a.raw);

        // MySQL refuses to plan a write inside the read-only transaction, which is the safe outcome.
        assert!(
            explain(&pool, "DELETE FROM customers", false)
                .await
                .is_err()
        );
        let n: i64 = sqlx::query("SELECT COUNT(*) FROM customers")
            .fetch_one(&pool)
            .await
            .unwrap()
            .try_get(0)
            .unwrap();
        assert_eq!(n, 2);
        assert!(
            explain(&pool, "SELECT * FROM missing_table", false)
                .await
                .is_err()
        );
        sqlx::raw_sql("SELECT 1")
            .execute(&pool)
            .await
            .expect("pool usable after an error");
    }
}
