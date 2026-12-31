use super::*;
use crate::connection::config::{ConnectionConfig, Driver};
use crate::connection::state::{self, Connections};
use serde_json::json;
use std::time::{Duration, Instant};

async fn sqlite(setup: &[&str]) -> (Connections, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("t.sqlite");
    std::fs::File::create(&file).unwrap();
    // Opened writable, so that the checks here are what keeps it unchanged.
    let config = ConnectionConfig::sqlite("s".into(), "shop".into(), file.display().to_string());
    let conn = state::open(&config, None, None, dir.path()).await.unwrap();
    for sql in setup {
        conn.db.run(sql, 1).await;
    }
    let conns = Connections::default();
    conns.insert("s".into(), conn).await;
    (conns, dir)
}

async fn count(conns: &Connections, sql: &str) -> serde_json::Value {
    run_read_only(conns, "s", "count", sql).await.unwrap().rows[0][0].clone()
}

#[tokio::test]
async fn writes_are_refused() {
    let (conns, _dir) = sqlite(&["CREATE TABLE t (x INTEGER)", "INSERT INTO t VALUES (1)"]).await;
    for sql in [
        "DELETE FROM t",
        "SELECT 1; DROP TABLE t",
        "WITH x AS (DELETE FROM t) SELECT 1",
        "SELECT * INTO n FROM t",
        "ATTACH 'x' AS y",
        "PRAGMA query_only=0",
        "SELECT 1 /* x */",
        "",
    ] {
        assert!(run_read_only(&conns, "s", "j", sql).await.is_err(), "{sql}");
    }
    assert_eq!(count(&conns, "SELECT count(*) FROM t").await, json!(1));
}

#[tokio::test]
async fn rows_are_capped() {
    let (conns, _dir) = sqlite(&[]).await;
    let sql = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 250) SELECT i FROM n";
    let answer = run_read_only(&conns, "s", "j", sql).await.unwrap();
    assert_eq!((answer.rows.len(), answer.truncated), (MAX_ROWS, true));
    assert_eq!(answer.columns, ["i"]);
}

#[tokio::test]
async fn a_huge_cell_is_cut() {
    let (conns, _dir) = sqlite(&[]).await;
    let answer = run_read_only(&conns, "s", "j", "SELECT printf('%.*c', 1000000, 'x')")
        .await
        .unwrap();
    assert!(serde_json::to_vec(&answer).unwrap().len() <= MAX_BYTES);
    assert!(answer.truncated);
}

#[tokio::test]
async fn many_middling_cells_still_fit() {
    let (conns, _dir) = sqlite(&[]).await;
    // Too small to be cut one by one, too many to send.
    let cell = "printf('%.*c', 1000, 'x')";
    let columns = [cell; 10].join(", ");
    let sql = format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100) SELECT {columns} FROM n"
    );
    let answer = run_read_only(&conns, "s", "j", &sql).await.unwrap();
    assert!(serde_json::to_vec(&answer).unwrap().len() <= MAX_BYTES);
    assert!(answer.truncated && !answer.rows.is_empty());
}

#[tokio::test]
async fn explain_plans_a_read_and_refuses_a_write() {
    let (conns, _dir) = sqlite(&["CREATE TABLE t (x INTEGER)"]).await;
    assert!(
        explain(&conns, "s", "e", "SELECT * FROM t")
            .await
            .unwrap()
            .contains("t")
    );
    assert!(explain(&conns, "s", "e", "DELETE FROM t").await.is_err());
}

/// A live server from `RECORDPRO_TEST_{prefix}_*`, or nothing.
async fn live(driver: Driver, prefix: &str) -> Option<(Connections, tempfile::TempDir)> {
    let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_{prefix}_{k}")).ok();
    let host = var("HOST")?;
    let mut config = ConnectionConfig::sqlite("s".into(), "live".into(), String::new());
    config.driver = driver;
    config.file = None;
    config.host = host;
    config.port = var("PORT")?.parse().ok()?;
    config.user = var("USER")?;
    config.database = var("DB")?;
    config.advanced.query_timeout_secs = 1;
    let dir = tempfile::tempdir().unwrap();
    let password = var("PASSWORD");
    let conn = state::open(&config, password.as_deref(), None, dir.path())
        .await
        .unwrap();
    let conns = Connections::default();
    conns.insert("s".into(), conn).await;
    Some((conns, dir))
}

async fn owner(conns: &Connections, statements: &[&str]) {
    let conn = conns.get("s").await.unwrap();
    for sql in statements {
        let run = conn.db.run(sql, 10).await;
        assert!(
            matches!(run, crate::db::QueryRun::Ok { .. }),
            "{sql}: {run:?}"
        );
    }
}

/// Nothing holding `marker` is still running, or left inside a transaction.
async fn nothing_left(conns: &Connections, marker: &str) {
    // Spelt in two halves, so that this query does not find itself.
    let (a, b) = marker.split_at(4);
    let sql = format!(
        "SELECT count(*) FROM pg_stat_activity WHERE state <> 'idle' AND query LIKE '%' || '{a}' || '{b}' || '%'"
    );
    let mut left = json!(null);
    for _ in 0..20 {
        left = count(conns, &sql).await;
        if left == json!("0") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(left, json!("0"), "{marker} is still running");
}

/// Stopped at the limit, and not left running on the server.
async fn stops_a_slow_query(conns: &Connections, sleep: &str, still_running: &str) {
    let started = Instant::now();
    let answer = run_read_only(conns, "s", "slow", sleep).await;
    assert!(started.elapsed() < Duration::from_secs(5), "{answer:?}");
    let mut left = json!(null);
    for _ in 0..20 {
        left = count(conns, still_running).await;
        if left == json!("0") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(left, json!("0"));
}

#[tokio::test]
async fn live_postgres_cannot_write_and_stops_a_slow_query() {
    let Some((conns, _dir)) = live(Driver::Postgres, "PG").await else {
        return;
    };
    owner(
        &conns,
        &[
            "DROP SCHEMA IF EXISTS rp_ai CASCADE",
            "CREATE SCHEMA rp_ai",
            "CREATE TABLE rp_ai.log (x int)",
            "CREATE FUNCTION rp_ai.write() RETURNS int LANGUAGE sql AS 'INSERT INTO rp_ai.log VALUES (1) RETURNING x'",
        ],
    )
    .await;
    // The words pass the check; the read-only transaction is what refuses it.
    let wrote = run_read_only(&conns, "s", "j", "SELECT rp_ai.write()").await;
    assert!(wrote.unwrap_err().0.contains("read-only"));
    assert_eq!(
        count(&conns, "SELECT count(*) FROM rp_ai.log").await,
        json!("0")
    );
    stops_a_slow_query(
        &conns,
        "SELECT pg_sleep(1000)",
        "SELECT count(*) FROM pg_stat_activity WHERE state = 'active' AND query LIKE 'SELECT pg_sleep(1000%'",
    )
    .await;
    // Rows come back before the statement ends, and it must not go on running.
    let cut = run_read_only(
        &conns,
        "s",
        "j",
        "SELECT repeat('x', 1000), CASE WHEN i > 150 THEN pg_sleep(1001) END FROM generate_series(1, 200) i",
    )
    .await
    .unwrap();
    assert!(cut.truncated);
    nothing_left(&conns, "pg_sleep(1001)").await;

    // Planning can run code too, and is held to the same limit.
    owner(
        &conns,
        &["CREATE FUNCTION rp_ai.slow() RETURNS int LANGUAGE plpgsql IMMUTABLE AS 'BEGIN PERFORM pg_sleep(1002); RETURN 1; END'"],
    )
    .await;
    let started = Instant::now();
    assert!(
        explain(&conns, "s", "e", "SELECT rp_ai.slow()")
            .await
            .is_err()
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    nothing_left(&conns, "rp_ai.slow()").await;
    let plan = explain(&conns, "s", "e", "SELECT * FROM rp_ai.log")
        .await
        .unwrap();
    assert!(plan.contains("Seq Scan"), "{plan}");
    owner(&conns, &["DROP SCHEMA rp_ai CASCADE"]).await;
}

#[tokio::test]
async fn live_mysql_cannot_write_and_stops_a_slow_query() {
    let Some((conns, dir)) = live(Driver::Mysql, "MYSQL").await else {
        return;
    };
    owner(
        &conns,
        &[
            "DROP TABLE IF EXISTS rp_ai_log",
            "CREATE TABLE rp_ai_log (x int)",
            "DROP FUNCTION IF EXISTS rp_ai_write",
            "CREATE FUNCTION rp_ai_write() RETURNS int DETERMINISTIC MODIFIES SQL DATA BEGIN INSERT INTO rp_ai_log VALUES (1); RETURN 1; END",
        ],
    )
    .await;
    assert!(
        run_read_only(&conns, "s", "j", "SELECT rp_ai_write()")
            .await
            .is_err()
    );
    let out = dir.path().join("out.txt");
    let sql = format!("SELECT 1 INTO OUTFILE '{}'", out.display());
    assert!(run_read_only(&conns, "s", "j", &sql).await.is_err());
    assert!(!out.exists());
    assert_eq!(
        count(&conns, "SELECT count(*) FROM rp_ai_log").await,
        json!("0")
    );
    stops_a_slow_query(
        &conns,
        "SELECT SLEEP(1000)",
        "SELECT count(*) FROM information_schema.processlist WHERE info LIKE 'SELECT SLEEP(1000%'",
    )
    .await;
    owner(
        &conns,
        &["DROP FUNCTION rp_ai_write", "DROP TABLE rp_ai_log"],
    )
    .await;
}
