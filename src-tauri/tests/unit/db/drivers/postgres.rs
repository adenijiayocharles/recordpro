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
            (json!("x"), json!("1")),
            (json!("x"), json!("2")),
            (json!("y"), json!("1"))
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

#[tokio::test]
async fn live_check_finds_syntax_errors_without_running_anything() {
    let Some(pool) = live().await else { return };
    let bad = "SELECT id FROM rp_test.orders WHERE";
    let e = check(&pool, bad).await.expect("a syntax error");
    assert_eq!(e.code.as_deref(), Some("42601"));
    assert_eq!(e.position, Some(bad.len()));
    let dbl = "SELECT 1 FROM rp_test.orders WHERE id = = 2";
    assert_eq!(
        check(&pool, dbl).await.unwrap().position,
        Some(dbl.rfind("=").unwrap())
    );
    assert!(check(&pool, "SELECT 1;").await.is_none());
    assert!(check(&pool, "DELETE FROM rp_test.orders").await.is_none());
    // Not a syntax error: left to the real run.
    assert!(check(&pool, "SELECT * FROM no_such_table").await.is_none());
    assert!(check(&pool, "CREATE TABLE").await.is_some());
    assert!(
        check(&pool, "CREATE TABLE rp_test.x (a int)")
            .await
            .is_none()
    );
    // A second statement is refused, never run.
    let _ = check(&pool, "SELECT 1; CREATE TABLE rp_test.smuggled (a int)").await;
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.tables WHERE table_name = 'smuggled'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n, 0);
    // The name can be used again on the same connection.
    assert!(check(&pool, "SELECT 2").await.is_none());
}

#[test]
fn through_a_tunnel_the_certificate_is_still_checked_against_the_server() {
    let mut cfg = ConnectionConfig::sqlite("t".into(), "t".into(), String::new());
    cfg.host = "db.example.com".into();
    cfg.port = 5432;
    let local = Some(std::net::IpAddr::from([127, 0, 0, 1]));
    assert_eq!(
        address(&cfg, Some(54012)),
        ("db.example.com".to_string(), local, 54012)
    );
    assert_eq!(
        address(&cfg, None),
        ("db.example.com".to_string(), None, 5432)
    );
}
