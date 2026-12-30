use super::*;

fn col(name: &str, ty: &str) -> NewColumn {
    NewColumn {
        name: name.into(),
        data_type: ty.into(),
        default: None,
        not_null: false,
        primary_key: false,
        unique: false,
        auto_increment: false,
        comment: None,
    }
}

fn table(columns: Vec<NewColumn>) -> NewTable {
    NewTable {
        name: "orders".into(),
        columns,
        comment: None,
    }
}

fn pk(name: &str, ty: &str) -> NewColumn {
    NewColumn {
        primary_key: true,
        ..col(name, ty)
    }
}

#[test]
fn postgres_writes_keys_defaults_and_comments() {
    let mut note = col("note", "text");
    note.comment = Some("it's free text".into());
    let mut total = col("total", "numeric(10,2)");
    total.not_null = true;
    total.default = Some("0".into());
    let mut t = table(vec![pk("id", "bigserial"), total, note]);
    t.comment = Some("Customer orders".into());
    let p = plan_create_table(Driver::Postgres, "public", &t, &[]).unwrap();
    assert_eq!(
        p[0].sql,
        "CREATE TABLE public.orders (\n  id bigserial NOT NULL,\n  total numeric(10,2) DEFAULT 0 NOT NULL,\n  note text,\n  PRIMARY KEY (id)\n)"
    );
    assert_eq!(
        p[1].sql,
        "COMMENT ON TABLE public.orders IS 'Customer orders'"
    );
    assert_eq!(
        p[2].sql,
        "COMMENT ON COLUMN public.orders.note IS 'it''s free text'"
    );
}

#[test]
fn several_primary_key_columns_make_one_composite_key() {
    let t = table(vec![pk("a", "int"), pk("b", "int")]);
    let p = plan_create_table(Driver::Sqlite, "main", &t, &[]).unwrap();
    assert!(p[0].sql.ends_with("PRIMARY KEY (\"a\", \"b\")\n)"));
    assert_eq!(p.len(), 1);
}

#[test]
fn mysql_auto_increment_and_comments_are_inline() {
    let mut id = pk("id", "int unsigned");
    id.auto_increment = true;
    let mut name = col("name", "varchar(80)");
    name.unique = true;
    name.comment = Some("who".into());
    let mut t = table(vec![id, name]);
    t.comment = Some("Orders".into());
    let p = plan_create_table(Driver::Mysql, "shop", &t, &[]).unwrap();
    assert_eq!(
        p[0].sql,
        "CREATE TABLE `shop`.`orders` (\n  `id` int unsigned NOT NULL AUTO_INCREMENT,\n  `name` varchar(80) UNIQUE COMMENT 'who',\n  PRIMARY KEY (`id`)\n) COMMENT = 'Orders'"
    );
    assert_eq!(p.len(), 1);
}

#[test]
fn refuses_what_the_dialect_cannot_do() {
    let mut auto = pk("id", "int");
    auto.auto_increment = true;
    assert!(
        plan_create_table(Driver::Postgres, "public", &table(vec![auto.clone()]), &[]).is_err()
    );
    auto.primary_key = false;
    assert!(plan_create_table(Driver::Mysql, "s", &table(vec![auto]), &[]).is_err());
    let mut c = col("a", "text");
    c.comment = Some("x".into());
    assert!(plan_create_table(Driver::Sqlite, "main", &table(vec![c]), &[]).is_err());
}

#[test]
fn refuses_bad_tables() {
    let ok = vec![col("a", "int")];
    assert!(plan_create_table(Driver::Postgres, "public", &table(vec![]), &[]).is_err());
    assert!(
        plan_create_table(
            Driver::Postgres,
            "public",
            &table(vec![col("a", "int"), col("a", "text")]),
            &[]
        )
        .is_err()
    );
    assert!(
        plan_create_table(
            Driver::Mysql,
            "s",
            &table(vec![col("A", "int"), col("a", "int")]),
            &[]
        )
        .is_err()
    );
    assert!(
        plan_create_table(
            Driver::Postgres,
            "public",
            &table(vec![col("A", "int"), col("a", "int")]),
            &[]
        )
        .is_ok()
    );
    assert!(
        plan_create_table(
            Driver::Sqlite,
            "main",
            &table(ok.clone()),
            &["ORDERS".into()]
        )
        .is_err()
    );
    assert!(
        plan_create_table(
            Driver::Postgres,
            "public",
            &table(ok.clone()),
            &["ORDERS".into()]
        )
        .is_ok()
    );
    assert!(
        plan_create_table(
            Driver::Postgres,
            "public",
            &table(vec![col("a", "int); DROP TABLE x; --")]),
            &[]
        )
        .is_err()
    );
    let mut d = col("a", "int");
    d.default = Some("1); DROP TABLE x".into());
    assert!(plan_create_table(Driver::Postgres, "public", &table(vec![d]), &[]).is_err());
    assert!(plan_create_table(Driver::Mongodb, "x", &table(ok), &[]).is_err());
}

#[test]
fn names_are_quoted_so_they_cannot_break_out() {
    let mut t = table(vec![col("we\"ird", "int")]);
    t.name = "t\"; DROP TABLE x; --".into();
    let p = plan_create_table(Driver::Postgres, "public", &t, &[]).unwrap();
    assert!(p[0].sql.contains("\"t\"\"; DROP TABLE x; --\""));
    assert!(p[0].sql.contains("\"we\"\"ird\""));
}

#[tokio::test]
async fn sqlite_runs_what_it_plans() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    let mut name = col("name", "text");
    name.unique = true;
    name.default = Some("'x'".into());
    let t = table(vec![pk("a", "integer"), pk("b", "integer"), name]);
    let p = plan_create_table(Driver::Sqlite, "main", &t, &[]).unwrap();
    let report = crate::db::Db::Sqlite(pool.clone())
        .apply_planned(&p, true)
        .await
        .unwrap();
    assert!(report.committed, "{report:?}");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_table_info('orders')")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 3);
}

// ---- views ----

fn view(name: &str, query: &str) -> NewView {
    NewView {
        name: name.into(),
        query: query.into(),
    }
}

#[test]
fn writes_a_view_per_driver() {
    let v = view("paying", "  SELECT id FROM customers;  ");
    let sql = |d, s| plan_create_view(d, s, &v, &[]).unwrap()[0].sql.clone();
    assert_eq!(
        sql(Driver::Postgres, "public"),
        "CREATE VIEW public.paying AS\nSELECT id FROM customers"
    );
    assert_eq!(
        sql(Driver::Mysql, "shop"),
        "CREATE VIEW `shop`.`paying` AS\nSELECT id FROM customers"
    );
    assert_eq!(
        sql(Driver::Sqlite, "main"),
        "CREATE VIEW \"paying\" AS\nSELECT id FROM customers"
    );
}

#[test]
fn a_view_takes_one_select_and_a_free_name() {
    let plan = |name: &str, query: &str| {
        plan_create_view(
            Driver::Postgres,
            "public",
            &view(name, query),
            &["orders".into()],
        )
    };
    assert!(plan("v", "with a as (select 1) select * from a").is_ok());
    assert!(plan("v", "-- note\n(select 1) union (select 2)").is_ok());
    for query in [
        "",
        "  ",
        "DELETE FROM t",
        "DROP TABLE t",
        "SELECT 1; DROP TABLE t",
    ] {
        assert!(plan("v", query).is_err(), "{query:?} was accepted");
    }
    assert!(plan("orders", "SELECT 1").is_err());
    assert!(plan("", "SELECT 1").is_err());
    assert!(plan(&"v".repeat(64), "SELECT 1").is_err());
    assert!(plan_create_view(Driver::Redis, "x", &view("v", "SELECT 1"), &[]).is_err());
}

#[tokio::test]
async fn sqlite_creates_the_view() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    let v = view("one", "SELECT 1 AS a -- trailing note");
    let p = plan_create_view(Driver::Sqlite, "main", &v, &[]).unwrap();
    let report = crate::db::Db::Sqlite(pool.clone())
        .apply_planned(&p, true)
        .await
        .unwrap();
    assert!(report.committed, "{report:?}");
    let n: i64 = sqlx::query_scalar("SELECT a FROM one")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

// ---- schemas ----

#[test]
fn writes_a_schema_per_driver() {
    let sql = |d, name| {
        plan_create_schema(d, name, &[], false, &Encoding::default(), &[]).unwrap()[0]
            .sql
            .clone()
    };
    assert_eq!(sql(Driver::Postgres, "audit"), "CREATE SCHEMA audit");
    assert_eq!(sql(Driver::Mysql, "audit"), "CREATE DATABASE `audit`");
    assert_eq!(
        sql(Driver::Postgres, "a\"; DROP TABLE x"),
        "CREATE SCHEMA \"a\"\"; DROP TABLE x\""
    );
}

#[test]
fn a_schema_needs_a_free_name_somewhere_it_will_show() {
    let taken = vec!["public".to_string()];
    assert!(
        plan_create_schema(
            Driver::Postgres,
            "public",
            &taken,
            false,
            &Encoding::default(),
            &[]
        )
        .is_err()
    );
    assert!(
        plan_create_schema(
            Driver::Postgres,
            "  ",
            &taken,
            false,
            &Encoding::default(),
            &[]
        )
        .is_err()
    );
    assert!(
        plan_create_schema(
            Driver::Postgres,
            &"s".repeat(64),
            &taken,
            false,
            &Encoding::default(),
            &[]
        )
        .is_err()
    );
    // PostgreSQL shows every schema of its database; MySQL only the database the source names.
    assert!(
        plan_create_schema(
            Driver::Postgres,
            "audit",
            &taken,
            true,
            &Encoding::default(),
            &[]
        )
        .is_ok()
    );
    assert!(
        plan_create_schema(
            Driver::Mysql,
            "audit",
            &taken,
            true,
            &Encoding::default(),
            &[]
        )
        .is_err()
    );
    assert!(
        plan_create_schema(
            Driver::Sqlite,
            "audit",
            &taken,
            false,
            &Encoding::default(),
            &[]
        )
        .is_err()
    );
    assert!(
        plan_create_schema(
            Driver::Redis,
            "audit",
            &taken,
            false,
            &Encoding::default(),
            &[]
        )
        .is_err()
    );
}

fn server(
    prefix: &str,
    driver: Driver,
) -> Option<(crate::connection::config::ConnectionConfig, String)> {
    let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_{prefix}_{k}")).ok();
    let host = var("HOST")?;
    let mut c = crate::connection::config::ConnectionConfig::sqlite(
        "new".into(),
        "new".into(),
        String::new(),
    );
    c.driver = driver;
    c.file = None;
    c.host = host;
    c.port = var("PORT")?.parse().unwrap();
    c.user = var("USER")?;
    c.database = var("DB")?;
    Some((c, var("PASSWORD")?))
}

/// Creates a schema and a view in it, and expects the explorer's listing to show both.
async fn creates_and_lists(db: crate::db::Db, driver: Driver, drop: &str) {
    let run = async |sql: &str| {
        let plan = vec![Planned {
            sql: sql.into(),
            label: "DDL".into(),
            change: 0,
            no_transaction: false,
            guard: None,
            destructive: false,
        }];
        assert!(
            db.apply_planned(&plan, false).await.unwrap().committed,
            "{sql}"
        );
    };
    run(drop).await;
    let planned =
        plan_create_schema(driver, "rp_new", &[], false, &Encoding::default(), &[]).unwrap();
    assert!(db.apply_planned(&planned, true).await.unwrap().committed);
    let listed = async || db.schema().await.unwrap().schemas;
    assert!(
        listed().await.iter().any(|s| s.name == "rp_new"),
        "an empty schema is not listed"
    );
    let planned = plan_create_view(driver, "rp_new", &view("one", "SELECT 1 AS a"), &[]).unwrap();
    assert!(db.apply_planned(&planned, true).await.unwrap().committed);
    let schemas = listed().await;
    let new = schemas.iter().find(|s| s.name == "rp_new").unwrap();
    assert_eq!(new.tables[0].kind, crate::db::TableKind::View);

    let have = ["rp_new".to_string()];
    let apply = async |cascade| {
        let planned = plan_drop_schema(driver, "rp_new", &have, false, cascade).unwrap();
        db.apply_planned(&planned, true).await.unwrap().committed
    };
    if driver == Driver::Postgres {
        assert!(
            !apply(false).await,
            "a schema with a view was dropped without CASCADE"
        );
    }
    assert!(apply(true).await);
    assert!(!listed().await.iter().any(|s| s.name == "rp_new"));
}

#[tokio::test]
async fn live_postgres_creates_a_schema_and_view() {
    let Some((c, password)) = server("PG", Driver::Postgres) else {
        return;
    };
    let pool = crate::db::drivers::postgres::connect(&c, Some(&password), None)
        .await
        .unwrap();
    let db = crate::db::Db::Postgres(pool);
    creates_and_lists(db, Driver::Postgres, "DROP SCHEMA IF EXISTS rp_new CASCADE").await;
}

#[tokio::test]
async fn live_mysql_creates_a_database_and_view() {
    let Some((mut c, password)) = server("MYSQL", Driver::Mysql) else {
        return;
    };
    // Only a source that names no database lists more than one.
    c.database = String::new();
    let pool = crate::db::drivers::mysql::connect(&c, Some(&password), None)
        .await
        .unwrap();
    let db = crate::db::Db::MySql(pool);
    creates_and_lists(db, Driver::Mysql, "DROP DATABASE IF EXISTS rp_new").await;
}

#[test]
fn drops_a_schema_and_cascades_only_when_asked() {
    let have = vec!["sales".to_string(), "we\"ird".to_string()];
    let p = plan_drop_schema(Driver::Postgres, "sales", &have, false, false).unwrap();
    assert_eq!(p[0].sql, "DROP SCHEMA sales");
    assert!(p[0].destructive);
    // A PostgreSQL source always names its database.
    let p = plan_drop_schema(Driver::Postgres, "we\"ird", &have, true, true).unwrap();
    assert_eq!(p[0].sql, "DROP SCHEMA \"we\"\"ird\" CASCADE");
    // MySQL has no CASCADE: dropping a database takes everything with it.
    let p = plan_drop_schema(Driver::Mysql, "sales", &have, false, true).unwrap();
    assert_eq!(p[0].sql, "DROP DATABASE `sales`");
}

#[test]
fn refuses_to_drop_what_is_not_listed_or_would_break_the_source() {
    let have = vec!["sales".to_string()];
    assert!(plan_drop_schema(Driver::Postgres, "SALES", &have, false, false).is_err());
    assert!(plan_drop_schema(Driver::Mysql, "mysql", &have, false, false).is_err());
    assert!(plan_drop_schema(Driver::Mysql, "sales", &have, true, false).is_err());
    assert!(plan_drop_schema(Driver::Sqlite, "sales", &have, false, false).is_err());
    assert!(plan_drop_schema(Driver::Redis, "sales", &have, false, false).is_err());
}

fn encoding(charset: Option<&str>, collation: Option<&str>) -> Encoding {
    Encoding {
        charset: charset.map(Into::into),
        collation: collation.map(Into::into),
    }
}

#[test]
fn a_mysql_database_takes_an_encoding_the_server_has() {
    let known = [Charset {
        name: "latin1".into(),
        default_collation: "latin1_swedish_ci".into(),
        collations: vec!["latin1_bin".into(), "latin1_swedish_ci".into()],
    }];
    let sql = |e| {
        plan_create_schema(Driver::Mysql, "audit", &[], false, &e, &known).map(|p| p[0].sql.clone())
    };
    assert_eq!(
        sql(encoding(None, None)).unwrap(),
        "CREATE DATABASE `audit`"
    );
    assert_eq!(
        sql(encoding(Some("latin1"), None)).unwrap(),
        "CREATE DATABASE `audit` CHARACTER SET latin1"
    );
    assert_eq!(
        sql(encoding(Some("latin1"), Some("latin1_bin"))).unwrap(),
        "CREATE DATABASE `audit` CHARACTER SET latin1 COLLATE latin1_bin"
    );
    assert!(sql(encoding(Some("latin1; DROP DATABASE x"), None)).is_err());
    assert!(sql(encoding(Some("latin1"), Some("utf8mb4_bin"))).is_err());
    assert!(sql(encoding(None, Some("latin1_bin"))).is_err());
    assert!(
        plan_create_schema(
            Driver::Postgres,
            "audit",
            &[],
            false,
            &encoding(Some("latin1"), None),
            &known
        )
        .is_err()
    );
}

#[tokio::test]
async fn live_mysql_creates_a_database_with_the_chosen_encoding() {
    let Some((mut c, password)) = server("MYSQL", Driver::Mysql) else {
        return;
    };
    c.database = String::new();
    let pool = crate::db::drivers::mysql::connect(&c, Some(&password), None)
        .await
        .unwrap();
    let db = crate::db::Db::MySql(pool.clone());
    let known = db.charsets().await.unwrap();
    let latin1 = known.iter().find(|c| c.name == "latin1").unwrap();
    assert_eq!(latin1.default_collation, "latin1_swedish_ci");
    assert!(latin1.collations.iter().any(|c| c == "latin1_bin"));

    let drop = "DROP DATABASE IF EXISTS rp_enc";
    sqlx::raw_sql(drop).execute(&pool).await.unwrap();
    let chosen = encoding(Some("latin1"), Some("latin1_bin"));
    let planned = plan_create_schema(Driver::Mysql, "rp_enc", &[], false, &chosen, &known).unwrap();
    assert!(db.apply_planned(&planned, true).await.unwrap().committed);
    let made: (String, String) = sqlx::query_as(
        "SELECT CAST(DEFAULT_CHARACTER_SET_NAME AS CHAR), CAST(DEFAULT_COLLATION_NAME AS CHAR) \
         FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = 'rp_enc'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(made, ("latin1".into(), "latin1_bin".into()));
    sqlx::raw_sql(drop).execute(&pool).await.unwrap();
}

#[test]
fn a_mysql_system_database_is_never_changed() {
    let listed = ["mysql".to_string(), "shop".to_string()];
    for name in [
        "mysql",
        "sys",
        "information_schema",
        "performance_schema",
        "MySQL",
    ] {
        let e = plan_drop_schema(Driver::Mysql, name, &listed, false, false).unwrap_err();
        assert!(e.to_string().contains("server's own"), "{name}: {e}");
    }
    let view = NewView {
        name: "v".into(),
        query: "SELECT 1".into(),
    };
    let e = plan_create_view(Driver::Mysql, "mysql", &view, &[]).unwrap_err();
    assert!(e.to_string().contains("server's own"), "{e}");
    // PostgreSQL may well have a schema by one of these names.
    assert!(plan_drop_schema(Driver::Postgres, "sys", &["sys".to_string()], false, false).is_ok());
}
