use super::*;
use crate::connection::config::Driver;
use serde_json::json;

#[test]
fn quoting_doubles_backticks() {
    assert_eq!(quote_ident("a`b"), "`a``b`");
    assert_eq!(
        quote_ident("x`; DROP TABLE t; --"),
        "`x``; DROP TABLE t; --`"
    );
}

fn base() -> ConnectionConfig {
    let mut c = ConnectionConfig::sqlite("i".into(), "n".into(), "f".into());
    c.driver = Driver::Mysql;
    c
}

#[test]
fn session_script_combines_options_and_the_users_own_sql() {
    let mut c = base();
    let no_backslash_mode =
        "SET SESSION sql_mode = REPLACE(@@sql_mode, 'NO_BACKSLASH_ESCAPES', '');\n";
    assert_eq!(session_script(&c), no_backslash_mode);
    c.advanced.time_zone = Some("Europe/London".into());
    c.advanced.read_only = true;
    c.advanced.on_connect = "SET sql_mode = '';".into();
    assert_eq!(
        session_script(&c),
        format!(
            "SET time_zone = 'Europe/London';\n{no_backslash_mode}SET SESSION TRANSACTION READ ONLY;\nSET sql_mode = '';"
        )
    );
}

#[test]
fn a_quote_in_a_time_zone_cannot_break_out() {
    let mut c = base();
    c.advanced.time_zone = Some("UTC'; DROP TABLE x; --".into());
    assert!(!session_script(&c).contains("UTC'"));
}

#[test]
fn ssl_modes_map_and_unchecked_means_off() {
    let mut c = base();
    assert!(matches!(ssl_mode(&c), MySqlSslMode::Disabled));
    c.ssl.enabled = true;
    c.ssl.mode = SslMode::VerifyFull;
    assert!(matches!(ssl_mode(&c), MySqlSslMode::VerifyIdentity));
}

// The tests below need a real server. Set RECORDPRO_TEST_MYSQL_HOST (and
// optionally _PORT, _USER, _PASSWORD, _DB); without it they pass trivially.

fn live_config() -> Option<ConnectionConfig> {
    let host = std::env::var("RECORDPRO_TEST_MYSQL_HOST").ok()?;
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut c = base();
    c.file = None;
    c.host = host;
    c.port = var("PORT", "3306").parse().unwrap();
    c.user = var("USER", "root");
    c.database = var("DB", "rp_test");
    Some(c)
}

fn password() -> Option<String> {
    std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty())
}

async fn live() -> Option<MySqlPool> {
    let cfg = live_config()?;
    let pool = connect(&cfg, password().as_deref(), None)
        .await
        .expect("connect to the test server");
    for sql in [
        "DROP TABLE IF EXISTS child",
        "DROP VIEW IF EXISTS labels",
        "DROP TABLE IF EXISTS parent",
        "CREATE TABLE parent (id BIGINT PRIMARY KEY, label VARCHAR(20) NOT NULL, amount DECIMAL(12,2), made DATETIME, flag TINYINT(1), doc JSON, raw BLOB)",
        "CREATE TABLE child (id INT AUTO_INCREMENT PRIMARY KEY, parent_id BIGINT, note TEXT, FOREIGN KEY (parent_id) REFERENCES parent(id))",
        "CREATE VIEW labels AS SELECT label FROM parent",
        "INSERT INTO parent VALUES (1, 'b', 1234.50, '2024-03-01 10:00:00', 1, '{\"k\": [1, 2]}', 0x0102), \
               (2, 'a', NULL, NULL, 0, NULL, NULL), (9007199254740993, 'c', 0.10, NULL, NULL, NULL, NULL)",
    ] {
        sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    Some(pool)
}

#[tokio::test]
async fn live_schema_lists_tables_views_and_keys() {
    let Some(pool) = live().await else { return };
    let s = schema(&pool).await.unwrap();
    assert_eq!(s.database, "rp_test");
    // The source's database first, then the server's own.
    assert_ne!(s.schemas[0].name, "mysql");
    let names: Vec<&str> = s.schemas[1..].iter().map(|x| x.name.as_str()).collect();
    for own in ["information_schema", "mysql", "performance_schema", "sys"] {
        assert!(names.contains(&own), "{own} is missing from {names:?}");
    }
    // Only their names: reading their tables is left until one is opened.
    assert!(s.schemas[1..].iter().all(|x| x.tables.is_empty()));
    let tables = &s.schemas[0].tables;
    let parent = tables.iter().find(|t| t.name == "parent").unwrap();
    assert!(parent.columns[0].primary_key && parent.columns[0].not_null);
    assert_eq!(parent.columns[0].data_type, "bigint");
    assert_eq!(parent.columns[2].data_type, "decimal(12,2)");
    let child = tables.iter().find(|t| t.name == "child").unwrap();
    assert!(
        child
            .columns
            .iter()
            .find(|c| c.name == "parent_id")
            .unwrap()
            .foreign_key
    );
    assert_eq!(
        tables.iter().find(|t| t.name == "labels").unwrap().kind,
        TableKind::View
    );
    assert!(!s.version.is_empty());
}

#[tokio::test]
async fn live_a_read_only_transaction_cannot_be_switched_back_inside() {
    let Some(pool) = live().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let mut run = async |sql: &str| run_from(&mut conn, sql, 0, 10).await;
    assert!(run("START TRANSACTION READ ONLY").await.is_ok());
    // Neither a write nor a switch to READ WRITE gets through.
    assert!(
        run("INSERT INTO parent (id, label) VALUES (77, 'x')")
            .await
            .is_err()
    );
    assert!(run("SET TRANSACTION READ WRITE").await.is_err());
    assert!(
        run("START TRANSACTION READ WRITE").await.is_ok(),
        "this ends the old transaction, which the app's checks refuse"
    );
    assert!(run("ROLLBACK").await.is_ok());
    let seen = run("SELECT count(*) FROM parent WHERE id = 77")
        .await
        .unwrap();
    assert_eq!(seen.rows[0][0], json!("0"));
}

#[tokio::test]
async fn live_a_running_statement_can_be_stopped_and_the_session_reused() {
    let Some(pool) = live().await else { return };
    let db = crate::db::Db::MySql(pool);
    let mut session = db.open_session().await.unwrap();
    let backend = session.backend_id().await.expect("a connection id");
    let started = std::time::Instant::now();
    let stopper = {
        let db = db.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            db.cancel(backend).await.unwrap();
        })
    };
    let _ = session.run("SELECT SLEEP(20)", 10).await;
    stopper.await.unwrap();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "the statement kept running for {:?}",
        started.elapsed()
    );
    // The same connection still works afterwards.
    match session.run("SELECT 1", 10).await {
        crate::db::QueryRun::Ok { result } => assert_eq!(result.rows[0][0], json!("1")),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn live_streams_a_table_in_key_order() {
    let Some(pool) = live().await else { return };
    let mut ids = Vec::new();
    let n = stream_table(&pool, "rp_test", "parent", 2, &mut |rows| {
        ids.extend(rows.iter().map(|r| r[0].clone()));
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(n, 3);
    assert_eq!(ids, [json!("1"), json!("2"), json!("9007199254740993")]);
}

#[tokio::test]
async fn live_unsorted_pages_follow_the_primary_key() {
    let Some(pool) = live().await else { return };
    for sql in [
        "DROP TABLE IF EXISTS keyed",
        "DROP TABLE IF EXISTS loose",
        "CREATE TABLE keyed (k VARCHAR(5) PRIMARY KEY, v INT)",
        "INSERT INTO keyed VALUES ('c', 1), ('a', 2), ('b', 3)",
        "CREATE TABLE loose (v VARCHAR(5), w INT)",
        "INSERT INTO loose VALUES ('z', 1), ('x', 2), ('y', 3)",
    ] {
        sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    let first = |p: &crate::db::Page| p.rows.iter().map(|r| r[0].clone()).collect::<Vec<_>>();
    let p = page(&pool, "rp_test", "keyed", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(first(&p), [json!("a"), json!("b"), json!("c")]);
    let mut seen = Vec::new();
    for off in 0..3 {
        let p = page(&pool, "rp_test", "keyed", None, off, 1, None, None)
            .await
            .unwrap();
        seen.extend(first(&p));
    }
    assert_eq!(seen, [json!("a"), json!("b"), json!("c")]);
    // No key: every column decides, so the order is still fixed.
    let p = page(&pool, "rp_test", "loose", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(first(&p), [json!("x"), json!("y"), json!("z")]);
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
    let bad = Sort {
        column: "x`; DROP TABLE parent; --".into(),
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
async fn live_values_arrive_as_text() {
    let Some(pool) = live().await else { return };
    let r = run(&pool, "SELECT * FROM parent WHERE id = 1", 10)
        .await
        .unwrap();
    let row = &r.rows[0];
    assert_eq!(row[0], json!("1"));
    assert_eq!(row[2], json!("1234.50"));
    assert_eq!(row[3], json!("2024-03-01 10:00:00"));
    assert_eq!(row[5], json!("{\"k\": [1, 2]}"));
    assert_eq!(row[6], json!(json!({"$binary": 2, "$hex": "0102"})));
    let types: Vec<_> = r.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(&types[..4], ["BIGINT", "VARCHAR", "DECIMAL", "DATETIME"]);
    let nulls = run(&pool, "SELECT * FROM parent WHERE id = 2", 10)
        .await
        .unwrap();
    assert_eq!(nulls.rows[0][2], Value::Null);
    let big = run(&pool, "SELECT id FROM parent WHERE label = 'c'", 10)
        .await
        .unwrap();
    assert_eq!(big.rows[0][0], json!("9007199254740993"));
}

#[tokio::test]
async fn live_zero_rows_commands_and_truncation() {
    let Some(pool) = live().await else { return };
    let none = run(&pool, "SELECT id, label FROM parent WHERE id < 0", 10)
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
        "UPDATE parent SET label = CONCAT(label, 'x') WHERE id < 100",
        10,
    )
    .await
    .unwrap();
    assert!(upd.columns.is_empty());
    assert_eq!(upd.affected, Some(2));

    let big = run(&pool, "WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < 1000) SELECT n FROM s", 25)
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
    let sql = "SELECT *\nFROM parent\nWHERE id IS NUL";
    let e = run(&pool, sql, 10).await.unwrap_err();
    assert_eq!(e.code.as_deref(), Some("1064"), "{e:?}");
    assert_eq!(e.position, Some(sql.rfind("NUL").unwrap()), "{e:?}");

    let e = run(&pool, "SELECT nope FROM parent", 10).await.unwrap_err();
    assert_eq!(e.code.as_deref(), Some("1054"));
    assert_eq!(e.position, Some(7), "{e:?}");
    assert_eq!(run(&pool, "SELECT 1", 5).await.unwrap().rows.len(), 1);
}

#[tokio::test]
async fn live_failing_startup_script_reports_its_own_error() {
    let Some(mut cfg) = live_config() else { return };
    live().await;
    cfg.advanced.connect_timeout_secs = 3;
    cfg.advanced.on_connect = "SELECT * FROM table_that_is_not_there".into();
    let e = connect(&cfg, password().as_deref(), None)
        .await
        .unwrap_err();
    let msg = e.to_string();
    assert!(msg.contains("Session setup SQL"), "{msg}");
    assert!(!msg.contains("pool timed out"), "{msg}");
}

#[tokio::test]
async fn live_test_connection_skips_the_startup_script() {
    let Some(mut cfg) = live_config() else { return };
    live().await;
    cfg.advanced.on_connect = "SELECT * FROM table_that_is_not_there".into();
    let dir = std::env::temp_dir();
    let out = crate::connection::state::test(&cfg, password().as_deref(), None, &dir).await;
    assert!(out.is_ok(), "{:?}", out.err());
}

#[tokio::test]
async fn live_session_options_apply() {
    let Some(mut cfg) = live_config() else { return };
    live().await;
    cfg.advanced.read_only = true;
    cfg.advanced.time_zone = Some("+09:00".into());
    cfg.advanced.on_connect = "SET @rp = 'script';".into();
    let pool = connect(&cfg, password().as_deref(), None).await.unwrap();

    let tz = run(&pool, "SELECT @@session.time_zone", 1).await.unwrap();
    assert_eq!(tz.rows[0][0], json!("+09:00"));
    let var = run(&pool, "SELECT @rp", 1).await.unwrap();
    assert_eq!(var.rows[0][0], json!("script"));
    let e = run(&pool, "INSERT INTO parent (id, label) VALUES (50, 'z')", 1)
        .await
        .unwrap_err();
    assert_eq!(
        e.code.as_deref(),
        Some("1792"),
        "read-only transaction: {e:?}"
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
    let bad = "SELECT id FROM parent WHERE";
    let e = check(&pool, bad).await.expect("a syntax error");
    assert_eq!(e.code.as_deref(), Some("1064"));
    assert!(check(&pool, "SELECT 1;").await.is_none());
    // Only parsed: the table is still full afterwards.
    assert!(check(&pool, "DELETE FROM parent").await.is_none());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM parent")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(n > 0);
    // A hostile statement cannot end the hex literal early; the name is reusable.
    assert!(check(&pool, "SELECT 'a'' b'").await.is_none());
    assert!(check(&pool, "SELECT * FROM no_such_table").await.is_none());
}

#[tokio::test]
async fn live_a_system_database_is_read_when_asked_for() {
    let Some(pool) = live().await else { return };
    let own = system_schema(&pool, "mysql").await.unwrap();
    assert_eq!(own.name, "mysql");
    let user = own
        .tables
        .iter()
        .find(|t| t.name == "user")
        .expect("mysql.user");
    assert!(
        user.columns
            .iter()
            .any(|c| c.name == "Host" && c.primary_key)
    );
    // Only the server's own can be asked for this way.
    assert!(system_schema(&pool, "rp_test").await.is_err());
}
