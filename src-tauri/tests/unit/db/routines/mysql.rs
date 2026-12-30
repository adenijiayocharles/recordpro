use sqlx::AssertSqlSafe;
use sqlx::mysql::MySqlPool;

use super::*;
use crate::connection::config::{ConnectionConfig, Driver};
use crate::db::drivers::mysql::connect;
use crate::db::routines::ParamMode;
use crate::db::routines::text::check_routine;

// These need a real server (RECORDPRO_TEST_MYSQL_HOST and friends); without one they pass trivially.

fn config() -> Option<(ConnectionConfig, Option<String>)> {
    let host = std::env::var("RECORDPRO_TEST_MYSQL_HOST").ok()?;
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut c = ConnectionConfig::sqlite("i".into(), "n".into(), "f".into());
    c.driver = Driver::Mysql;
    c.file = None;
    c.host = host;
    c.port = var("PORT", "3306").parse().unwrap();
    c.user = var("USER", "root");
    c.database = var("DB", "rp_test");
    let password = Some(var("PASSWORD", "")).filter(|p| !p.is_empty());
    Some((c, password))
}

async fn run(pool: &MySqlPool, sql: &str) {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// A pool and the database it is on.
async fn live() -> Option<(MySqlPool, String)> {
    let (cfg, password) = config()?;
    let pool = connect(&cfg, password.as_deref(), None)
        .await
        .expect("connect to the test server");
    for sql in [
        "DROP PROCEDURE IF EXISTS rp_read",
        "DROP FUNCTION IF EXISTS rp_double",
        "CREATE PROCEDURE rp_read(IN a INT, OUT b VARCHAR(20), INOUT c DECIMAL(8,2)) BEGIN SELECT a; SET b = 'x;y'; END",
        "CREATE FUNCTION rp_double(n INT) RETURNS int DETERMINISTIC RETURN n * 2",
    ] {
        run(&pool, sql).await;
    }
    Some((pool, cfg.database))
}

#[tokio::test]
async fn live_lists_and_reads_routines() {
    let Some((pool, db)) = live().await else {
        return;
    };
    let listed = list(&pool, &db).await.unwrap();
    let of = |name: &str| listed.iter().find(|r| r.name == name).map(|r| r.kind);
    assert_eq!(of("rp_read"), Some(RoutineKind::Procedure));
    assert_eq!(of("rp_double"), Some(RoutineKind::Function));

    let read = detail(&pool, &db, "rp_read", RoutineKind::Procedure)
        .await
        .unwrap();
    let params: Vec<_> = read
        .parameters
        .iter()
        .map(|p| (p.name.as_str(), p.mode, p.data_type.as_str()))
        .collect();
    assert_eq!(
        params,
        [
            ("a", ParamMode::In, "int"),
            ("b", ParamMode::Out, "varchar"),
            ("c", ParamMode::Inout, "decimal")
        ]
    );
    assert_eq!(read.returns, None);
    assert!(!read.sql_mode.is_empty() && !read.charset.is_empty() && !read.collation.is_empty());
    check_routine(read.definition.as_deref().unwrap(), &read.sql_mode).unwrap();

    let double = detail(&pool, &db, "rp_double", RoutineKind::Function)
        .await
        .unwrap();
    assert_eq!(double.returns.as_deref(), Some("int"));
    assert_eq!(double.parameters.len(), 1);
    assert_eq!(double.parameters[0].mode, ParamMode::In);

    let missing = detail(&pool, &db, "rp_double", RoutineKind::Procedure).await;
    assert!(missing.is_err(), "a function is not a procedure");
}

#[tokio::test]
async fn live_a_hidden_definition_is_none() {
    let Some((pool, db)) = live().await else {
        return;
    };
    for sql in [
        "DROP USER IF EXISTS rp_exec".to_string(),
        "CREATE USER rp_exec IDENTIFIED BY 'rp-exec-only'".to_string(),
        format!("GRANT EXECUTE ON `{db}`.* TO rp_exec"),
    ] {
        run(&pool, &sql).await;
    }
    let (mut cfg, _) = config().unwrap();
    cfg.user = "rp_exec".into();
    let limited = connect(&cfg, Some("rp-exec-only"), None).await.unwrap();
    let read = detail(&limited, &db, "rp_read", RoutineKind::Procedure)
        .await
        .unwrap();
    assert_eq!(read.definition, None);
    assert_eq!(read.parameters.len(), 3);
    limited.close().await;
    run(&pool, "DROP USER rp_exec").await;
}
