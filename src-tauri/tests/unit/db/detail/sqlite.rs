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
