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

#[tokio::test]
async fn live_ddl_grants() {
    let Some(pool) = live().await else { return };
    let db = cfg().unwrap().database;
    for sql in [
        "DROP USER IF EXISTS 'rp_reader'@'%'",
        "DROP USER IF EXISTS 'rp_writer'@'localhost'",
        "CREATE USER 'rp_reader'@'%'",
        "CREATE USER 'rp_writer'@'localhost'",
        "GRANT SELECT ON customers TO 'rp_reader'@'%'",
        "GRANT INSERT, UPDATE ON customers TO 'rp_writer'@'localhost' WITH GRANT OPTION",
        "GRANT SELECT ON big TO 'rp_reader'@'%'",
    ] {
        sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }

    let plain = table_ddl(&pool, &db, "customers", DdlOptions::default())
        .await
        .unwrap();
    assert!(!plain.contains("GRANT "), "{plain}");

    let with = DdlOptions {
        grants: true,
        ..Default::default()
    };
    let ddl = table_ddl(&pool, &db, "customers", with).await.unwrap();
    assert!(
        ddl.contains(&format!(
            "GRANT SELECT ON `{db}`.`customers` TO 'rp_reader'@'%';"
        )),
        "{ddl}"
    );
    assert!(
        ddl.contains(&format!(
            "GRANT INSERT, UPDATE ON `{db}`.`customers` TO 'rp_writer'@'localhost' WITH GRANT OPTION;"
        )),
        "{ddl}"
    );
    assert!(!ddl.contains("OWNER"), "MySQL tables have no owner: {ddl}");
    assert!(
        ddl.find("GRANT ").unwrap() > ddl.rfind(')').unwrap(),
        "grants follow the CREATE statement"
    );

    // Not qualifying leaves the name bare, for the same grants.
    let bare = table_ddl(
        &pool,
        &db,
        "customers",
        DdlOptions {
            qualify: false,
            ..with
        },
    )
    .await
    .unwrap();
    assert!(
        bare.contains("GRANT SELECT ON `customers` TO 'rp_reader'@'%';"),
        "{bare}"
    );

    // A table nobody was granted anything on adds nothing; a view reads its own grants.
    let none = table_ddl(&pool, &db, "orders", with).await.unwrap();
    assert!(!none.contains("GRANT "), "{none}");
    let view = table_ddl(&pool, &db, "big", with).await.unwrap();
    assert!(
        view.contains(&format!("GRANT SELECT ON `{db}`.`big` TO 'rp_reader'@'%';")),
        "{view}"
    );

    for sql in [
        "DROP USER 'rp_reader'@'%'",
        "DROP USER 'rp_writer'@'localhost'",
    ] {
        sqlx::raw_sql(sql).execute(&pool).await.unwrap();
    }
}

#[tokio::test]
async fn live_server_objects_are_listed_by_group() {
    let Some(pool) = live().await else { return };
    let groups = server_objects(&pool).await;
    assert_eq!(
        groups.iter().map(|g| g.label.as_str()).collect::<Vec<_>>(),
        [
            "character sets",
            "collations",
            "engines",
            "plugins",
            "users"
        ]
    );
    for g in &groups {
        assert_eq!(g.error, None, "{}", g.label);
        assert!(!g.objects.is_empty(), "{}", g.label);
    }
    let has = |label: &str, name: &str| {
        groups
            .iter()
            .find(|g| g.label == label)
            .unwrap()
            .objects
            .iter()
            .any(|o| o.name == name)
    };
    assert!(has("engines", "InnoDB"));
    assert!(has("character sets", "utf8mb4"));
    assert!(groups[4].objects.iter().any(|o| o.name.contains("root")));
}
