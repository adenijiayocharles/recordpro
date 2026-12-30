use super::*;
use crate::db::drivers::sqlite;
use std::sync::atomic::{AtomicBool, Ordering};

async fn memory_conn(name: &str) -> OpenConn {
    OpenConn {
        db: Db::Sqlite(sqlite::open_memory().await.unwrap()),
        config: ConnectionConfig::sqlite(name.into(), name.into(), String::new()),
        _tunnel: None,
        keepalive: None,
    }
}

#[tokio::test]
async fn a_manual_transaction_keeps_changes_until_commit_and_drops_them_on_rollback() {
    use crate::db::{Isolation, QueryRun, TxnAction, txn_statements};
    let conns = Connections::default();
    conns.insert("a".into(), memory_conn("a").await).await;
    let conn = conns.get("a").await.unwrap();
    let session = conns.session("a", "c").await.unwrap();
    let go = |action| txn_statements(&conn.config.driver, action, Isolation::Default);
    let count = || async {
        match session
            .lock()
            .await
            .run_from("SELECT count(*) FROM t", 0, 10)
            .await
        {
            QueryRun::Ok { result } => result.rows[0][0].to_string(),
            QueryRun::Error { error } => panic!("{}", error.message),
        }
    };
    session
        .lock()
        .await
        .run_from("CREATE TABLE t (x INTEGER)", 0, 1)
        .await;

    session
        .lock()
        .await
        .txn(&go(TxnAction::Begin))
        .await
        .unwrap();
    session
        .lock()
        .await
        .run_from("INSERT INTO t VALUES (1)", 0, 1)
        .await;
    assert_eq!(count().await, "1");
    session
        .lock()
        .await
        .txn(&go(TxnAction::Rollback))
        .await
        .unwrap();
    assert_eq!(count().await, "0");

    session
        .lock()
        .await
        .txn(&go(TxnAction::Begin))
        .await
        .unwrap();
    session
        .lock()
        .await
        .run_from("INSERT INTO t VALUES (2)", 0, 1)
        .await;
    session
        .lock()
        .await
        .txn(&go(TxnAction::Commit))
        .await
        .unwrap();
    assert_eq!(count().await, "1");
    // A commit with nothing open is the database's error, passed on.
    assert!(
        session
            .lock()
            .await
            .txn(&go(TxnAction::Commit))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn remove_closes_the_connection_and_forgets_the_id() {
    let conns = Connections::default();
    conns.insert("a".into(), memory_conn("a").await).await;
    let held = conns.get("a").await.unwrap();
    conns.remove("a").await;
    let Db::Sqlite(pool) = &held.db else {
        unreachable!()
    };
    assert!(pool.is_closed());
    assert!(matches!(
        conns.get("a").await,
        Err(AppError::UnknownConnection(_))
    ));
    conns.remove("a").await; // removing twice is harmless
}

#[tokio::test]
async fn inserting_the_same_id_again_closes_the_old_connection() {
    let conns = Connections::default();
    conns.insert("a".into(), memory_conn("one").await).await;
    let first = conns.get("a").await.unwrap();
    conns.insert("a".into(), memory_conn("two").await).await;
    let Db::Sqlite(pool) = &first.db else {
        unreachable!()
    };
    assert!(pool.is_closed());
    assert_eq!(conns.get("a").await.unwrap().config.name, "two");
}

#[tokio::test]
async fn opening_a_sqlite_file_through_open_works_and_a_bad_path_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.sqlite");
    let rw = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::query("CREATE TABLE t (x)")
        .execute(&rw)
        .await
        .unwrap();
    rw.close().await;

    let cfg =
        ConnectionConfig::sqlite("id".into(), "x".into(), path.to_string_lossy().into_owned());
    let outcome = test(&cfg, None, None, dir.path()).await.unwrap();
    assert!(!outcome.version.is_empty());

    let missing = ConnectionConfig::sqlite(
        "id".into(),
        "x".into(),
        dir.path().join("nope").to_string_lossy().into_owned(),
    );
    assert!(test(&missing, None, None, dir.path()).await.is_err());
    let invalid = ConnectionConfig::sqlite("id".into(), "".into(), "f".into());
    assert!(matches!(
        test(&invalid, None, None, dir.path()).await,
        Err(AppError::Invalid(_))
    ));
}

#[tokio::test]
async fn unprotected_remote_mysql_is_refused_until_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ConnectionConfig::sqlite("id".into(), "m".into(), String::new());
    cfg.driver = Driver::Mysql;
    cfg.file = None;
    cfg.host = "192.0.2.1".into(); // TEST-NET, never answers
    cfg.port = 3306;
    cfg.user = "u".into();
    cfg.advanced.connect_timeout_secs = 1;

    let refused = test(&cfg, Some("pw"), None, dir.path())
        .await
        .err()
        .expect("refused")
        .to_string();
    assert!(refused.contains("not encrypted"), "{refused}");

    // Accepting the risk lets it try; it then fails on the network, not on the check.
    cfg.advanced.allow_insecure = true;
    let tried = test(&cfg, Some("pw"), None, dir.path())
        .await
        .err()
        .expect("no server")
        .to_string();
    assert!(!tried.contains("not encrypted"), "{tried}");
}

#[tokio::test]
async fn a_server_connection_through_a_dead_tunnel_reports_the_tunnel_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ConnectionConfig::sqlite("id".into(), "pg".into(), String::new());
    cfg.driver = Driver::Postgres;
    cfg.file = None;
    cfg.host = "db.internal".into();
    cfg.port = 5432;
    cfg.user = "u".into();
    cfg.ssh.enabled = true;
    cfg.ssh.host = "127.0.0.1".into();
    cfg.ssh.port = 1;
    cfg.ssh.user = "deploy".into();
    cfg.ssh.auth = crate::connection::config::SshAuth::Agent;
    cfg.advanced.connect_timeout_secs = 5;
    let err = test(&cfg, None, None, dir.path())
        .await
        .err()
        .expect("must fail")
        .to_string();
    assert!(err.starts_with("SSH tunnel: "), "{err}");
}

#[tokio::test]
async fn a_console_session_keeps_its_connection_between_runs() {
    use crate::db::QueryRun;
    let dir = std::env::temp_dir().join(format!("rp-session-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("s.sqlite");
    std::fs::File::create(&file).unwrap();
    let db = Db::Sqlite(
        sqlite::open_file(&file, false, Duration::from_secs(5), false)
            .await
            .unwrap(),
    );
    let conns = Connections::default();
    let mut config =
        ConnectionConfig::sqlite("s".into(), "s".into(), file.to_string_lossy().into());
    config.advanced.read_only = false;
    conns
        .insert("s".into(), OpenConn::new(db.clone(), config))
        .await;

    let one = conns.session("s", "console-1").await.unwrap();
    let again = conns.session("s", "console-1").await.unwrap();
    assert!(
        Arc::ptr_eq(&one, &again),
        "the same console gets the same session"
    );
    let other = conns.session("s", "console-2").await.unwrap();
    assert!(!Arc::ptr_eq(&one, &other));

    // A temporary table exists only on the connection that made it.
    let ok = |r: QueryRun| matches!(r, QueryRun::Ok { .. });
    assert!(ok(one
        .lock()
        .await
        .run("CREATE TEMP TABLE scratch (x INTEGER)", 10)
        .await));
    assert!(
        ok(one
            .lock()
            .await
            .run("INSERT INTO scratch VALUES (1)", 10)
            .await),
        "next run, same connection"
    );
    assert!(
        !ok(other.lock().await.run("SELECT * FROM scratch", 10).await),
        "other console does not see it"
    );
    assert!(
        !ok(db.run("SELECT * FROM scratch", 10).await),
        "the pool does not see it"
    );

    // A transaction left open dies with the session and does not leak into the pool.
    assert!(ok(other
        .lock()
        .await
        .run("CREATE TABLE kept (x INTEGER)", 10)
        .await));
    assert!(ok(other.lock().await.run("BEGIN", 10).await));
    assert!(ok(other
        .lock()
        .await
        .run("INSERT INTO kept VALUES (1)", 10)
        .await));
    drop(other);
    conns.end_session("s", "console-2").await;
    let QueryRun::Ok { result } = db.run("SELECT count(*) FROM kept", 10).await else {
        panic!("count failed")
    };
    assert_eq!(result.rows[0][0].to_string().trim_matches('"'), "0");

    // Removing the connection drops its sessions (the pool waits for them to be returned).
    drop((one, again));
    conns.remove("s").await;
    assert!(conns.sessions.lock().await.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cancel_that_arrives_before_the_run_is_registered_still_counts() {
    let exports = Exports::default();
    exports.cancel("early");
    let flag = Arc::new(AtomicBool::new(false));
    let _running = exports.start("early".into(), flag.clone());
    assert!(flag.load(Ordering::SeqCst));
    let other = Arc::new(AtomicBool::new(false));
    let _other = exports.start("other".into(), other.clone());
    assert!(!other.load(Ordering::SeqCst));
}

// ---- binary values, and stopping SQLite ----

async fn sqlite_file(dir: &std::path::Path) -> Connections {
    let file = dir.join("a.db");
    std::fs::write(&file, b"").unwrap();
    let cfg = ConnectionConfig::sqlite("s".into(), "s".into(), file.display().to_string());
    let conns = Connections::default();
    conns
        .insert("s".into(), open(&cfg, None, None, dir).await.unwrap())
        .await;
    conns
}

async fn ran(db: &Db, sql: &str) -> Vec<Vec<serde_json::Value>> {
    match db.run(sql, 100).await {
        crate::db::QueryRun::Ok { result } => result.rows,
        crate::db::QueryRun::Error { error } => panic!("{sql}: {}", error.message),
    }
}

async fn insert_script(db: &Db, driver: Driver, schema: &str, table: &str) -> String {
    use crate::transfer::export::{ExportOptions, Exporter};
    let detail = db.table_detail(schema, table).await.unwrap();
    let options: ExportOptions =
        serde_json::from_value(serde_json::json!({"format": "sql_insert"})).unwrap();
    let columns = detail.columns.iter().map(|c| c.name.clone()).collect();
    let mut exporter = Exporter::new(
        options,
        columns,
        driver,
        crate::db::quote::qualified(driver, schema, table),
    )
    .unwrap();
    exporter.match_table(&detail);
    let mut out = String::new();
    db.stream_table(schema, table, 100, &mut |rows| {
        out.push_str(&exporter.rows(rows));
        Ok(())
    })
    .await
    .unwrap();
    out.push_str(&exporter.end());
    out
}

async fn compared(db: &Db, schema: &str, left: &str, right: &str) -> (usize, usize) {
    use crate::transfer::compare::{Table, compare};
    let columns: Vec<String> = vec!["id".into(), "b".into()];
    let mut sides = Vec::new();
    for t in [left, right] {
        let mut rows = Vec::new();
        db.stream_table(schema, t, 100, &mut |chunk| {
            rows.extend_from_slice(chunk);
            Ok(())
        })
        .await
        .unwrap();
        sides.push(rows);
    }
    let diff = compare(
        Table {
            columns: &columns,
            rows: &sides[0],
        },
        Table {
            columns: &columns,
            rows: &sides[1],
        },
        &["id".into()],
    )
    .unwrap();
    (diff.identical, diff.rows.len())
}

/// Change `n` in the row whose key is what a page of the table shows.
async fn edit_first_row(
    db: &Db,
    driver: Driver,
    schema: &str,
    table: &str,
) -> crate::db::change::ApplyReport {
    let page = db
        .page(schema, table, None, 0, 1, None, None)
        .await
        .unwrap();
    let edit: crate::db::edit::RowEdit = serde_json::from_value(serde_json::json!({
        "kind": "update",
        "key": [{"column": "id", "value": page.rows[0][0]}],
        "set": [{"column": "n", "value": "after"}],
    }))
    .unwrap();
    let detail = db.table_detail(schema, table).await.unwrap();
    let planned = crate::db::edit::plan_edits(driver, schema, table, &detail, &[edit]).unwrap();
    db.apply_planned(&planned, true).await.unwrap()
}

#[tokio::test]
async fn binary_values_survive_export_compare_and_editing_on_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = &conns.get("s").await.unwrap().db;
    for t in ["a", "z", "copy"] {
        ran(
            db,
            &format!("CREATE TABLE {t} (id INTEGER PRIMARY KEY, b BLOB)"),
        )
        .await;
    }
    ran(db, "INSERT INTO a VALUES (1, x'DEADBEEF'), (2, x'')").await;
    ran(db, "INSERT INTO z VALUES (1, x'00000000'), (2, x'')").await;

    let script = insert_script(db, Driver::Sqlite, "main", "a").await;
    for line in script.lines() {
        ran(db, &line.replacen("\"a\"", "copy", 1)).await;
    }
    let hex = ran(db, "SELECT hex(b), typeof(b) FROM copy ORDER BY id").await;
    assert_eq!(
        serde_json::json!(hex),
        serde_json::json!([["DEADBEEF", "blob"], ["", "blob"]])
    );

    assert_eq!(compared(db, "main", "a", "z").await, (1, 1));

    ran(db, "CREATE TABLE k (id BLOB PRIMARY KEY, n TEXT)").await;
    ran(db, "INSERT INTO k VALUES (x'01020304', 'before')").await;
    let report = edit_first_row(db, Driver::Sqlite, "main", "k").await;
    assert!(report.committed, "{:?}", report.statements[0].error);
    assert_eq!(
        serde_json::json!(ran(db, "SELECT n FROM k").await),
        serde_json::json!([["after"]])
    );
}

#[tokio::test]
async fn stopping_a_sqlite_statement_leaves_nothing_written() {
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = conns.get("s").await.unwrap().db.clone();
    ran(&db, "CREATE TABLE t (x INTEGER)").await;
    let session = conns.session("s", "c").await.unwrap();
    let long = "INSERT INTO t WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<6000000) SELECT x FROM c";
    let timed = tokio::time::timeout(Duration::from_millis(200), async {
        session.lock().await.run_from(long, 0, 1).await
    })
    .await;
    assert!(
        timed.is_err(),
        "the statement was meant to outlast the limit"
    );
    assert!(conns.cancel("s", "c").await.unwrap());
    // The session runs the next statement only once the stopped one is over.
    let after = session
        .lock()
        .await
        .run_from("SELECT count(*) FROM t", 0, 1)
        .await;
    let crate::db::QueryRun::Ok { result } = after else {
        panic!("the session should still work")
    };
    assert_eq!(serde_json::json!(result.rows), serde_json::json!([[0]]));
}

#[tokio::test]
async fn binary_values_and_missing_rows_on_mysql() {
    let Ok(host) = std::env::var("RECORDPRO_TEST_MYSQL_HOST") else {
        return;
    };
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut cfg = ConnectionConfig::sqlite("m".into(), "m".into(), String::new());
    cfg.driver = Driver::Mysql;
    cfg.file = None;
    cfg.host = host;
    cfg.port = var("PORT", "3306").parse().unwrap();
    cfg.user = var("USER", "root");
    let password = std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD").ok();
    let dir = tempfile::tempdir().unwrap();
    let admin = open(&cfg, password.as_deref(), None, dir.path())
        .await
        .unwrap();
    ran(&admin.db, "DROP DATABASE IF EXISTS rp_bytes").await;
    ran(&admin.db, "CREATE DATABASE rp_bytes").await;
    cfg.database = "rp_bytes".into();
    let conn = open(&cfg, password.as_deref(), None, dir.path())
        .await
        .unwrap();
    let db = &conn.db;
    for sql in [
        "CREATE TABLE a (id INT PRIMARY KEY, b VARBINARY(8), name VARCHAR(20) COLLATE utf8mb4_bin, flag BIT(8))",
        "INSERT INTO a VALUES (1, x'DEADBEEF', 'alice', b'101')",
        "CREATE TABLE z LIKE a",
        "INSERT INTO z VALUES (1, x'00000000', 'alice', b'101')",
        "CREATE TABLE copy LIKE a",
        "CREATE TABLE k (id BINARY(4) PRIMARY KEY, n VARCHAR(20))",
        "INSERT INTO k VALUES (x'01020304', 'before')",
        "CREATE TABLE g (id INT PRIMARY KEY, n VARCHAR(20))",
    ] {
        ran(db, sql).await;
    }

    let page = db
        .page("rp_bytes", "a", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(
        page.rows[0][2],
        serde_json::json!("alice"),
        "text with a _bin collation is text"
    );

    let script = insert_script(db, Driver::Mysql, "rp_bytes", "a").await;
    ran(
        db,
        script
            .trim()
            .trim_end_matches(';')
            .replace("`rp_bytes`.`a`", "`copy`")
            .as_str(),
    )
    .await;
    let got = ran(db, "SELECT HEX(b), name, HEX(flag) FROM copy").await;
    assert_eq!(
        serde_json::json!(got),
        serde_json::json!([["DEADBEEF", "alice", "5"]])
    );

    assert_eq!(compared(db, "rp_bytes", "a", "z").await, (0, 1));

    let report = edit_first_row(db, Driver::Mysql, "rp_bytes", "k").await;
    assert!(report.committed, "{:?}", report.statements[0].error);
    assert_eq!(
        serde_json::json!(ran(db, "SELECT n FROM k").await),
        serde_json::json!([["after"]])
    );

    // A row that someone else removed is not a successful edit.
    let detail = db.table_detail("rp_bytes", "g").await.unwrap();
    let edit: crate::db::edit::RowEdit = serde_json::from_value(serde_json::json!({
        "kind": "update", "key": [{"column": "id", "value": "42"}], "set": [{"column": "n", "value": "x"}],
    }))
    .unwrap();
    let planned =
        crate::db::edit::plan_edits(Driver::Mysql, "rp_bytes", "g", &detail, &[edit]).unwrap();
    let report = db.apply_planned(&planned, true).await.unwrap();
    assert!(
        !report.committed && report.rolled_back,
        "a missing row was reported as saved"
    );

    // Saving the value a row already has still counts as matching it.
    ran(db, "INSERT INTO g VALUES (42, 'x')").await;
    assert!(db.apply_planned(&planned, true).await.unwrap().committed);
    ran(&admin.db, "DROP DATABASE rp_bytes").await;
}

#[tokio::test]
async fn a_long_binary_value_is_cut_for_the_window_and_whole_in_an_export() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = &conns.get("s").await.unwrap().db;
    ran(db, "CREATE TABLE a (b BLOB)").await;
    ran(db, "INSERT INTO a VALUES (zeroblob(20000))").await;
    let page = db.page("main", "a", None, 0, 1, None, None).await.unwrap();
    assert_eq!(
        crate::db::binary::parts(&page.rows[0][0]),
        Some((20000, None))
    );
    assert_eq!(ran(db, "SELECT b FROM a").await[0][0], page.rows[0][0]);
    let script = insert_script(db, Driver::Sqlite, "main", "a").await;
    assert!(script.contains(&format!("X'{}'", "0".repeat(40000))));
}

// ---- consoles and the connection pool ----

use std::time::Duration;

async fn soon<T>(what: &str, work: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish"))
}

/// Take every connection the SQLite pool has, as long queries would.
async fn hold_pool(conns: &Connections, id: &str) -> Vec<sqlx::pool::PoolConnection<sqlx::Sqlite>> {
    let conn = conns.get(id).await.unwrap();
    let Db::Sqlite(pool) = &conn.db else {
        panic!("sqlite")
    };
    let mut held = Vec::new();
    for _ in 0..4 {
        held.push(pool.acquire().await.unwrap());
    }
    held
}

#[tokio::test]
async fn open_consoles_do_not_use_up_the_pool() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = conns.get("s").await.unwrap().db.clone();
    ran(&db, "CREATE TABLE t (x)").await;
    for n in 0..6 {
        let console = format!("c{n}");
        let session = soon("opening a console", conns.session("s", &console))
            .await
            .unwrap();
        soon("its query", async {
            session.lock().await.run_from("SELECT 1", 0, 1).await
        })
        .await;
    }
    soon(
        "reading a table",
        db.page("main", "t", None, 0, 10, None, None),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn the_sample_stays_usable_with_consoles_open_and_after_they_close() {
    let cfg = ConnectionConfig::sqlite("x".into(), "Sample".into(), "sample".into());
    let conns = Connections::default();
    let sample = crate::db::sample::open().await.unwrap();
    conns
        .insert("x".into(), OpenConn::new(Db::Sqlite(sample), cfg))
        .await;
    let db = conns.get("x").await.unwrap().db.clone();
    let tables = "SELECT count(*) FROM sqlite_master WHERE type = 'table'";
    let before = ran(&db, tables).await;
    assert_ne!(before[0][0], serde_json::json!(0));

    let session = soon("opening a console", conns.session("x", "c"))
        .await
        .unwrap();
    let crate::db::QueryRun::Ok { result } = session.lock().await.run_from(tables, 0, 1).await
    else {
        panic!("console")
    };
    assert_eq!(result.rows, before, "a console sees the same sample");
    assert_eq!(
        soon("a table beside the console", ran(&db, tables)).await,
        before
    );

    // Over a console's uncommitted write a read fails at once; it does not hang.
    for sql in ["BEGIN", "CREATE TABLE made_in_console (x)"] {
        session.lock().await.run_from(sql, 0, 1).await;
    }
    soon("a read over an open transaction", db.run(tables, 1)).await;
    session.lock().await.run_from("ROLLBACK", 0, 1).await;
    drop(session);
    conns.end_session("x", "c").await;
    assert_eq!(
        soon("a table after it closed", ran(&db, tables)).await,
        before
    );
}

#[tokio::test]
async fn a_source_that_is_slow_to_open_a_console_does_not_hold_up_another() {
    let (slow, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let conns = std::sync::Arc::new(sqlite_file(slow.path()).await);
    let file = other.path().join("b.db");
    std::fs::write(&file, b"").unwrap();
    let cfg = ConnectionConfig::sqlite("o".into(), "o".into(), file.display().to_string());
    conns
        .insert(
            "o".into(),
            open(&cfg, None, None, other.path()).await.unwrap(),
        )
        .await;

    let held = hold_pool(&conns, "s").await;
    let waiting = tokio::spawn({
        let conns = conns.clone();
        async move { conns.session("s", "c").await.map(|_| ()) }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    soon("the other source", conns.session("o", "c"))
        .await
        .unwrap();

    // Closing a console that is still connecting leaves nothing behind.
    conns.end_session("s", "c").await;
    drop(held);
    assert!(soon("the first console", waiting).await.unwrap().is_err());
    assert_eq!(conns.sessions.lock().await.len(), 1);
}

/// Stop must get through while every pool connection is busy.
async fn stops_with_a_full_pool(driver: Driver, prefix: &str, port: &str, sleep: &str) {
    let Ok(host) = std::env::var(format!("RECORDPRO_TEST_{prefix}_HOST")) else {
        return;
    };
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_{prefix}_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut cfg = ConnectionConfig::sqlite("p".into(), "p".into(), String::new());
    cfg.driver = driver;
    cfg.file = None;
    cfg.host = host;
    cfg.port = var("PORT", port).parse().unwrap();
    cfg.user = var("USER", "root");
    cfg.database = var("DB", "");
    let password = std::env::var(format!("RECORDPRO_TEST_{prefix}_PASSWORD")).ok();
    let dir = tempfile::tempdir().unwrap();
    let conns = std::sync::Arc::new(Connections::default());
    conns
        .insert(
            "p".into(),
            open(&cfg, password.as_deref(), None, dir.path())
                .await
                .unwrap(),
        )
        .await;

    let session = conns.session("p", "c").await.unwrap();
    let conn = conns.get("p").await.unwrap();
    let busy: Vec<_> = (0..4)
        .map(|_| {
            let (db, sql) = (conn.db.clone(), sleep.to_string());
            tokio::spawn(async move { db.run(&sql.replace("20", "8"), 1).await })
        })
        .collect();
    let running = tokio::spawn({
        let sql = sleep.to_string();
        async move { session.lock().await.run_from(&sql, 0, 1).await }
    });
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(
        soon("asking to stop", conns.cancel("p", "c"))
            .await
            .unwrap()
    );
    soon("the stopped statement", running).await.unwrap();
    for b in busy {
        b.await.unwrap();
    }
}

#[tokio::test]
async fn stop_works_with_a_full_pool_on_postgres() {
    stops_with_a_full_pool(Driver::Postgres, "PG", "5432", "SELECT pg_sleep(20)").await;
}

#[tokio::test]
async fn stop_works_with_a_full_pool_on_mysql() {
    stops_with_a_full_pool(Driver::Mysql, "MYSQL", "3306", "SELECT SLEEP(20)").await;
}

/// The live tests pass by doing nothing when their server is not named, which
/// is right on a laptop and wrong in CI.
#[test]
fn live_tests_are_not_skipped_where_they_are_required() {
    if std::env::var_os("RECORDPRO_TEST_REQUIRE_LIVE").is_none() {
        return;
    }
    for server in ["PG", "MYSQL", "MONGO", "REDIS"] {
        let name = format!("RECORDPRO_TEST_{server}_HOST");
        assert!(std::env::var_os(&name).is_some(), "{name} is not set");
    }
}

// ---- columns the database fills in, infinity, and tables without transactions ----

/// Export `a` as INSERTs and run them against an empty `copy` of it.
async fn replay(db: &Db, driver: Driver, schema: &str) {
    let script = insert_script(db, driver, schema, "a").await;
    let from = crate::db::quote::qualified(driver, schema, "a");
    let to = crate::db::quote::qualified(driver, schema, "copy");
    for line in script.lines() {
        ran(db, line.replacen(&from, &to, 1).trim_end_matches(';')).await;
    }
}

#[tokio::test]
async fn generated_columns_do_not_break_a_sqlite_table_or_its_export() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = &conns.get("s").await.unwrap().db;
    let columns = "(id INTEGER PRIMARY KEY, twice INT GENERATED ALWAYS AS (id * 2), n TEXT, v INT AS (id + 1) STORED)";
    for t in ["a", "copy"] {
        ran(db, &format!("CREATE TABLE {t} {columns}")).await;
    }
    ran(db, "INSERT INTO a (id, n) VALUES (1, 'x')").await;

    let detail = db.table_detail("main", "a").await.unwrap();
    let page = db.page("main", "a", None, 0, 10, None, None).await.unwrap();
    let Db::Sqlite(pool) = db else {
        panic!("sqlite")
    };
    let schema = crate::db::drivers::sqlite::schema(pool).await.unwrap();
    let listed = schema.schemas[0]
        .tables
        .iter()
        .find(|t| t.name == "a")
        .unwrap()
        .columns
        .len();
    assert_eq!(
        (detail.columns.len(), listed),
        (page.rows[0].len(), page.rows[0].len())
    );

    replay(db, Driver::Sqlite, "main").await;
    assert_eq!(
        serde_json::json!(ran(db, "SELECT id, twice, n, v FROM copy").await),
        serde_json::json!([[1, 2, "x", 2]])
    );
}

#[tokio::test]
async fn infinity_is_not_turned_into_null_on_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = &conns.get("s").await.unwrap().db;
    for t in ["a", "copy", "z"] {
        ran(
            db,
            &format!("CREATE TABLE {t} (id INTEGER PRIMARY KEY, b REAL)"),
        )
        .await;
    }
    ran(db, "INSERT INTO a VALUES (1, 9e999), (2, -9e999)").await;
    ran(db, "INSERT INTO z VALUES (1, NULL), (2, -9e999)").await;

    let page = db.page("main", "a", None, 0, 10, None, None).await.unwrap();
    assert_eq!(page.rows[0][1], serde_json::json!({"$real": "Infinity"}));
    assert_eq!(page.rows[1][1], serde_json::json!({"$real": "-Infinity"}));
    replay(db, Driver::Sqlite, "main").await;
    let got = ran(
        db,
        "SELECT typeof(b), b > 1e308, b < -1e308 FROM copy ORDER BY id",
    )
    .await;
    assert_eq!(
        serde_json::json!(got),
        serde_json::json!([["real", 1, 0], ["real", 0, 1]])
    );
    assert_eq!(compared(db, "main", "a", "z").await, (1, 1));

    // As the window sends it back in an edit.
    let edit: crate::db::edit::RowEdit = serde_json::from_value(serde_json::json!({
        "kind": "update",
        "key": [{"column": "id", "value": "1"}],
        "set": [{"column": "b", "value": {"$real": "-Infinity"}}],
    }))
    .unwrap();
    let detail = db.table_detail("main", "a").await.unwrap();
    let planned =
        crate::db::edit::plan_edits(Driver::Sqlite, "main", "a", &detail, &[edit]).unwrap();
    assert!(db.apply_planned(&planned, true).await.unwrap().committed);
    assert_eq!(
        serde_json::json!(ran(db, "SELECT b < -1e308 FROM a WHERE id = 1").await),
        serde_json::json!([[1]])
    );
}

/// A scratch database on a live server, or `None` when none is named.
async fn live(driver: Driver, prefix: &str, port: &str, dir: &std::path::Path) -> Option<OpenConn> {
    let host = std::env::var(format!("RECORDPRO_TEST_{prefix}_HOST")).ok()?;
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_{prefix}_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut cfg = ConnectionConfig::sqlite("l".into(), "l".into(), String::new());
    cfg.driver = driver;
    cfg.file = None;
    cfg.host = host;
    cfg.port = var("PORT", port).parse().unwrap();
    cfg.user = var("USER", "root");
    cfg.database = var("DB", "");
    let password = std::env::var(format!("RECORDPRO_TEST_{prefix}_PASSWORD")).ok();
    Some(open(&cfg, password.as_deref(), None, dir).await.unwrap())
}

#[tokio::test]
async fn an_exported_postgres_table_with_identity_and_generated_columns_loads_again() {
    let dir = tempfile::tempdir().unwrap();
    let Some(conn) = live(Driver::Postgres, "PG", "5432", dir.path()).await else {
        return;
    };
    let db = &conn.db;
    for sql in [
        "DROP SCHEMA IF EXISTS rp_replay CASCADE",
        "CREATE SCHEMA rp_replay",
        "CREATE TABLE rp_replay.a (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, n text, twice int GENERATED ALWAYS AS (id * 2) STORED)",
        "CREATE TABLE rp_replay.copy (LIKE rp_replay.a INCLUDING ALL)",
        "INSERT INTO rp_replay.a (n) VALUES ('x')",
    ] {
        ran(db, sql).await;
    }
    replay(db, Driver::Postgres, "rp_replay").await;
    let got = ran(db, "SELECT id, n, twice FROM rp_replay.copy").await;
    assert_eq!(serde_json::json!(got), serde_json::json!([["1", "x", "2"]]));
    // The sequences were moved past the loaded rows, so new rows still get in.
    ran(db, "INSERT INTO rp_replay.copy (n) VALUES ('y')").await;
    for sql in [
        "DROP TABLE rp_replay.a, rp_replay.copy",
        "CREATE TABLE rp_replay.a (id serial PRIMARY KEY, n text)",
        "CREATE TABLE rp_replay.copy (LIKE rp_replay.a INCLUDING INDEXES)",
        "CREATE SEQUENCE rp_replay.copy_id_seq OWNED BY rp_replay.copy.id",
        "ALTER TABLE rp_replay.copy ALTER id SET DEFAULT nextval('rp_replay.copy_id_seq')",
        "INSERT INTO rp_replay.a (n) VALUES ('x')",
    ] {
        ran(db, sql).await;
    }
    replay(db, Driver::Postgres, "rp_replay").await;
    ran(db, "INSERT INTO rp_replay.copy (n) VALUES ('y')").await;
    ran(db, "DROP SCHEMA rp_replay CASCADE").await;
}

#[tokio::test]
async fn generated_columns_and_myisam_on_mysql() {
    let dir = tempfile::tempdir().unwrap();
    let Some(admin) = live(Driver::Mysql, "MYSQL", "3306", dir.path()).await else {
        return;
    };
    ran(&admin.db, "DROP DATABASE IF EXISTS rp_replay").await;
    ran(&admin.db, "CREATE DATABASE rp_replay").await;
    let db = &admin.db;
    for sql in [
        "CREATE TABLE rp_replay.a (id int PRIMARY KEY, n varchar(8), twice int AS (id * 2))",
        "CREATE TABLE rp_replay.copy LIKE rp_replay.a",
        "INSERT INTO rp_replay.a (id, n) VALUES (1, 'x')",
        "CREATE TABLE rp_replay.m (id int PRIMARY KEY) ENGINE = MyISAM",
    ] {
        ran(db, sql).await;
    }
    replay(db, Driver::Mysql, "rp_replay").await;
    assert_eq!(
        serde_json::json!(ran(db, "SELECT * FROM rp_replay.copy").await),
        serde_json::json!([["1", "x", "2"]])
    );

    // The second insert fails, and MyISAM cannot take the first one back.
    let edit: crate::db::edit::RowEdit = serde_json::from_value(
        serde_json::json!({"kind": "insert", "values": [{"column": "id", "value": "1"}]}),
    )
    .unwrap();
    let detail = db.table_detail("rp_replay", "m").await.unwrap();
    let planned = crate::db::edit::plan_edits(
        Driver::Mysql,
        "rp_replay",
        "m",
        &detail,
        &[edit.clone(), edit],
    )
    .unwrap();
    let report = db.apply_planned(&planned, true).await.unwrap();
    assert!(
        !report.committed && !report.rolled_back,
        "it cannot claim to have rolled back"
    );
    assert!(
        report
            .note
            .as_deref()
            .unwrap_or("")
            .contains("cannot be undone"),
        "{:?}",
        report.note
    );
    assert!(report.statements[0].ran);
    ran(db, "DROP DATABASE rp_replay").await;
}

#[tokio::test]
async fn a_source_whose_tunnel_died_says_so() {
    let child = tokio::process::Command::from(crate::platform::quick())
        .spawn()
        .unwrap();
    let conns = Connections::default();
    let mut conn = memory_conn("t").await;
    conn._tunnel = Some(crate::connection::tunnel::Tunnel::over(child, 1));
    conns.insert("t".into(), conn).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let Err(e) = conns.get("t").await else {
        panic!("the source still looks connected")
    };
    assert!(e.to_string().contains("SSH tunnel"), "{e}");
}

#[tokio::test]
async fn disconnecting_stops_a_console_and_does_not_wait_for_queries() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = conns.get("s").await.unwrap().db.clone();
    ran(&db, "CREATE TABLE t (x INTEGER)").await;
    let session = conns.session("s", "c").await.unwrap();
    let long = "INSERT INTO t WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<6000000) SELECT x FROM c";
    let console = tokio::spawn(async move { session.lock().await.run_from(long, 0, 1).await });
    let beside = tokio::spawn({
        let db = db.clone();
        let read = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<3000000) SELECT count(*) FROM c";
        async move { db.run(read, 1).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let asked = std::time::Instant::now();
    conns.remove("s").await;
    assert!(
        asked.elapsed() < Duration::from_millis(500),
        "waited {:?}",
        asked.elapsed()
    );
    let outcome = soon("the console statement", console).await.unwrap();
    assert!(
        matches!(outcome, crate::db::QueryRun::Error { .. }),
        "it was not stopped"
    );
    beside.await.unwrap();
}

#[tokio::test]
async fn too_many_rows_without_a_transaction_does_not_claim_nothing_changed() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = &conns.get("s").await.unwrap().db;
    ran(db, "CREATE TABLE t (x INTEGER)").await;
    ran(db, "INSERT INTO t VALUES (1), (1)").await;
    let planned = [crate::db::change::Planned {
        sql: "UPDATE t SET x = 2".into(),
        label: "UPDATE".into(),
        change: 0,
        no_transaction: false,
        guard: None,
        destructive: false,
    }];
    let report = db.apply_planned(&planned, false).await.unwrap();
    let error = report.statements[0].error.clone().unwrap();
    assert!(
        error.contains("cannot be undone") && !error.contains("Nothing should"),
        "{error}"
    );
    let report = db.apply_planned(&planned, true).await.unwrap();
    assert!(
        !report.statements[0]
            .error
            .clone()
            .unwrap()
            .contains("cannot be undone")
    );
}

// ---- a row someone else changed ----

/// Load the first row of `t`, change it underneath, then save an edit made
/// from what was loaded. Returns the columns that are wrongly seen as changed.
async fn edits_are_refused_only_over_changes(
    db: &Db,
    driver: Driver,
    schema: &str,
    elsewhere: &str,
) {
    let detail = db.table_detail(schema, "t").await.unwrap();
    let load = || async {
        let page = db.page(schema, "t", None, 0, 1, None, None).await.unwrap();
        // Through text, as the window does.
        let row: Vec<serde_json::Value> =
            serde_json::from_str(&serde_json::to_string(&page.rows[0]).unwrap()).unwrap();
        row
    };
    let apply = |row: Vec<serde_json::Value>| {
        let detail = detail.clone();
        async move {
            let columns: Vec<_> = detail.columns.iter().map(|c| c.name.clone()).collect();
            let expect: Vec<_> = columns
                .iter()
                .zip(&row)
                .map(|(c, v)| serde_json::json!({"column": c, "cell": v}))
                .collect();
            // Every column but the key is set to NULL, so each one is compared.
            let set: Vec<_> = columns
                .iter()
                .skip(1)
                .map(|c| serde_json::json!({"column": c, "value": null}))
                .collect();
            let edit: crate::db::edit::RowEdit = serde_json::from_value(serde_json::json!({
                "kind": "update", "key": [{"column": "id", "value": "1"}], "set": set, "expect": expect,
            }))
            .unwrap();
            let planned =
                crate::db::edit::plan_edits(driver, schema, "t", &detail, &[edit]).unwrap();
            db.apply_planned(&planned, true).await.unwrap()
        }
    };

    let loaded = load().await;
    ran(db, elsewhere).await;
    let report = apply(loaded).await;
    let error = report.statements[0].error.clone().unwrap_or_default();
    assert!(
        !report.committed && error.contains("changed") && error.contains('n'),
        "{error}"
    );
    assert!(
        load().await.iter().all(|v| !v.is_null()),
        "the other change was overwritten"
    );

    // Values of every type are recognised as the same when nothing changed.
    let report = apply(load().await).await;
    assert!(report.committed, "{:?}", report.statements[0].error);
}

#[tokio::test]
async fn a_row_changed_elsewhere_is_not_overwritten_on_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = &conns.get("s").await.unwrap().db;
    ran(db, "CREATE TABLE t (id INTEGER PRIMARY KEY, n TEXT, r REAL, whole REAL, big INTEGER, b BLOB, inf REAL)").await;
    ran(
        db,
        "INSERT INTO t VALUES (1, 'a', 1.1, 2.0, 9007199254740993, x'00FF', 9e999)",
    )
    .await;
    edits_are_refused_only_over_changes(db, Driver::Sqlite, "main", "UPDATE t SET n = 'theirs'")
        .await;
}

#[tokio::test]
async fn a_row_changed_elsewhere_is_not_overwritten_on_postgres() {
    let dir = tempfile::tempdir().unwrap();
    let Some(conn) = live(Driver::Postgres, "PG", "5432", dir.path()).await else {
        return;
    };
    let db = &conn.db;
    for sql in [
        "DROP SCHEMA IF EXISTS rp_stale CASCADE",
        "CREATE SCHEMA rp_stale",
        "CREATE TABLE rp_stale.t (id int PRIMARY KEY, n text, r real, at timestamptz, j json, y bytea, ok boolean, d numeric(8,3), a int[])",
        "INSERT INTO rp_stale.t VALUES (1, 'a', 1.1, '2026-01-02 03:04:05.6+01', '{\"b\": 1}', '\\x00ff', true, 1.5, '{1,2}')",
    ] {
        ran(db, sql).await;
    }
    edits_are_refused_only_over_changes(
        db,
        Driver::Postgres,
        "rp_stale",
        "UPDATE rp_stale.t SET n = 'theirs'",
    )
    .await;
    ran(db, "DROP SCHEMA rp_stale CASCADE").await;
}

#[tokio::test]
async fn a_row_changed_elsewhere_is_not_overwritten_on_mysql() {
    let dir = tempfile::tempdir().unwrap();
    let Some(conn) = live(Driver::Mysql, "MYSQL", "3306", dir.path()).await else {
        return;
    };
    let db = &conn.db;
    for sql in [
        "DROP DATABASE IF EXISTS rp_stale",
        "CREATE DATABASE rp_stale",
        "CREATE TABLE rp_stale.t (id int PRIMARY KEY, n text, r float, at datetime(3), j json, y varbinary(4), d decimal(8,3), bit1 bit(1))",
        "INSERT INTO rp_stale.t VALUES (1, 'a', 1.1, '2026-01-02 03:04:05.6', '{\"b\": 1}', x'00ff', 1.5, b'1')",
    ] {
        ran(db, sql).await;
    }
    edits_are_refused_only_over_changes(
        db,
        Driver::Mysql,
        "rp_stale",
        "UPDATE rp_stale.t SET n = 'theirs'",
    )
    .await;
    ran(db, "DROP DATABASE rp_stale").await;
}

#[tokio::test]
async fn a_dead_tunnel_closes_the_pool_so_nothing_reconnects() {
    let child = tokio::process::Command::from(crate::platform::sleeper())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    let tunnel = crate::connection::tunnel::Tunnel::over(child, 1);
    let db = memory_conn("t").await.db.clone();
    close_when_tunnel_dies(&tunnel, db.clone());
    let Db::Sqlite(pool) = &db else {
        panic!("sqlite")
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!pool.is_closed());
    crate::platform::kill(pid).status().unwrap();
    for _ in 0..40 {
        if pool.is_closed() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the pool can still open connections");
}

#[tokio::test]
async fn without_one_transaction_the_check_and_the_update_still_share_one() {
    let dir = tempfile::tempdir().unwrap();
    let Some(conn) = live(Driver::Postgres, "PG", "5432", dir.path()).await else {
        return;
    };
    let db = &conn.db;
    for sql in [
        "DROP SCHEMA IF EXISTS rp_guard CASCADE",
        "CREATE SCHEMA rp_guard",
        "CREATE TABLE rp_guard.t (id int PRIMARY KEY, n text)",
        "INSERT INTO rp_guard.t VALUES (1, 'a')",
        // Before the update touches anything, the row must still be locked by
        // this transaction, which is what a check in it leaves behind.
        "CREATE FUNCTION rp_guard.locked() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
         IF (SELECT xmax::text::bigint FROM rp_guard.t WHERE id = 1) <> pg_catalog.txid_current() % 4294967296 THEN RAISE EXCEPTION 'the lock was let go'; END IF; \
         RETURN NULL; END $$",
        "CREATE TRIGGER locked BEFORE UPDATE ON rp_guard.t FOR EACH STATEMENT EXECUTE FUNCTION rp_guard.locked()",
    ] {
        ran(db, sql).await;
    }
    let edit: crate::db::edit::RowEdit = serde_json::from_value(serde_json::json!({
        "kind": "update", "key": [{"column": "id", "value": "1"}], "set": [{"column": "n", "value": "b"}],
        "expect": [{"column": "n", "cell": "a"}],
    }))
    .unwrap();
    let detail = db.table_detail("rp_guard", "t").await.unwrap();
    let planned =
        crate::db::edit::plan_edits(Driver::Postgres, "rp_guard", "t", &detail, &[edit]).unwrap();
    let report = db.apply_planned(&planned, false).await.unwrap();
    assert!(report.committed, "{:?}", report.statements[0].error);
    assert_eq!(
        serde_json::json!(ran(db, "SELECT n FROM rp_guard.t").await),
        serde_json::json!([["b"]])
    );
    ran(db, "DROP SCHEMA rp_guard CASCADE").await;
}

#[tokio::test]
async fn a_long_binary_value_changed_elsewhere_is_noticed() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = &conns.get("s").await.unwrap().db;
    ran(db, "CREATE TABLE t (id INTEGER PRIMARY KEY, b BLOB)").await;
    ran(db, "INSERT INTO t VALUES (1, zeroblob(20000))").await;
    let load = db
        .page("main", "t", None, 0, 1, None, None)
        .await
        .unwrap()
        .rows
        .remove(0);
    let detail = db.table_detail("main", "t").await.unwrap();
    let edit: crate::db::edit::RowEdit = serde_json::from_value(serde_json::json!({
        "kind": "update", "key": [{"column": "id", "value": "1"}], "set": [{"column": "b", "value": null}],
        "expect": [{"column": "b", "cell": load[1]}],
    }))
    .unwrap();
    let planned =
        crate::db::edit::plan_edits(Driver::Sqlite, "main", "t", &detail, &[edit]).unwrap();
    // Another value of the same length.
    ran(
        db,
        "UPDATE t SET b = CAST(replace(hex(zeroblob(10000)), '0', 'x') AS BLOB)",
    )
    .await;
    assert_eq!(
        serde_json::json!(ran(db, "SELECT length(b) FROM t").await),
        serde_json::json!([[20000]])
    );
    assert!(
        !db.apply_planned(&planned, true).await.unwrap().committed,
        "it overwrote the other value"
    );
    ran(db, "UPDATE t SET b = zeroblob(20000)").await;
    assert!(db.apply_planned(&planned, true).await.unwrap().committed);
}

#[tokio::test]
async fn a_commit_that_fails_is_reported_and_leaves_no_transaction_open() {
    let dir = tempfile::tempdir().unwrap();
    let conns = sqlite_file(dir.path()).await;
    let db = &conns.get("s").await.unwrap().db;
    ran(db, "CREATE TABLE p (id INTEGER PRIMARY KEY)").await;
    ran(db, "CREATE TABLE c (id INTEGER PRIMARY KEY, p INTEGER REFERENCES p(id) DEFERRABLE INITIALLY DEFERRED)").await;
    ran(db, "INSERT INTO p VALUES (1)").await;
    ran(db, "INSERT INTO c VALUES (1, 1)").await;
    let detail = db.table_detail("main", "c").await.unwrap();
    let edit: crate::db::edit::RowEdit = serde_json::from_value(serde_json::json!({
        "kind": "update", "key": [{"column": "id", "value": "1"}], "set": [{"column": "p", "value": "9"}],
        "expect": [{"column": "p", "cell": 1}],
    }))
    .unwrap();
    let planned =
        crate::db::edit::plan_edits(Driver::Sqlite, "main", "c", &detail, &[edit]).unwrap();
    for one_tx in [true, false] {
        let report = db
            .apply_planned(&planned, one_tx)
            .await
            .expect("a report, not a bare error");
        assert!(!report.committed, "one_tx {one_tx}");
        let error = report.statements[0].error.clone().unwrap_or_default();
        assert!(error.contains("FOREIGN KEY"), "{error}");
        assert_eq!(
            serde_json::json!(ran(db, "SELECT p FROM c").await),
            serde_json::json!([[1]])
        );
    }
    // Nothing is left open on the pool's connections.
    let report = db.apply_planned(&planned, true).await.unwrap();
    assert!(
        report.statements[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("FOREIGN KEY"))
    );
}

#[tokio::test]
async fn a_table_filter_cannot_switch_off_read_only_on_postgres() {
    let dir = tempfile::tempdir().unwrap();
    let Some(conn) = live(Driver::Postgres, "PG", "5432", dir.path()).await else {
        return;
    };
    let db = &conn.db;
    for sql in [
        "DROP SCHEMA IF EXISTS rp_filter CASCADE",
        "CREATE SCHEMA rp_filter",
        "CREATE TABLE rp_filter.t (id int PRIMARY KEY)",
        "INSERT INTO rp_filter.t VALUES (1)",
        "CREATE TABLE rp_filter.log (x int)",
        "CREATE FUNCTION rp_filter.write() RETURNS int LANGUAGE sql AS 'INSERT INTO rp_filter.log VALUES (1) RETURNING x'",
    ] {
        ran(db, sql).await;
    }
    let mut cfg = conn.config.clone();
    cfg.advanced.read_only = true;
    let password = std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok();
    let safe = open(&cfg, password.as_deref(), None, dir.path())
        .await
        .unwrap();

    let unlock = "set_config('default_transaction_read_only', 'off', false) IS NOT NULL";
    for _ in 0..6 {
        let _ = safe
            .page("rp_filter", "t", None, 0, 10, None, Some(unlock))
            .await;
        let wrote = safe
            .page(
                "rp_filter",
                "t",
                None,
                0,
                10,
                None,
                Some("rp_filter.write() = 1"),
            )
            .await;
        assert!(wrote.is_err(), "a read-only source ran a writing filter");
    }
    // Which pooled connection a page gets is not ours to choose, so look at all of them.
    let Db::Postgres(pool) = &safe.db else {
        unreachable!()
    };
    let mut held = Vec::new();
    for _ in 0..4 {
        let mut conn = pool.acquire().await.unwrap();
        let (setting,): (String,) = sqlx::query_as("SHOW default_transaction_read_only")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        assert_eq!(setting, "on", "a filter left a connection writable");
        held.push(conn);
    }
    drop(held);
    assert_eq!(
        serde_json::json!(ran(db, "SELECT count(*) FROM rp_filter.log").await),
        serde_json::json!([["0"]])
    );
    // An ordinary filter still works, and a source that may write is unchanged.
    let page = safe
        .page("rp_filter", "t", None, 0, 10, None, Some("id = 1"))
        .await
        .unwrap();
    assert_eq!((page.total, page.rows.len()), (1, 1));
    conn.page(
        "rp_filter",
        "t",
        None,
        0,
        10,
        None,
        Some("rp_filter.write() = 1"),
    )
    .await
    .unwrap();
    ran(db, "DROP SCHEMA rp_filter CASCADE").await;
}

#[tokio::test]
async fn a_production_source_is_changed_only_after_a_yes() {
    let config = ConnectionConfig::sqlite("p".into(), "p".into(), String::new());
    let mut conn = OpenConn::new(
        Db::Sqlite(db::drivers::sqlite::open_memory().await.unwrap()),
        config,
    );
    assert!(conn.may_change(false).is_ok());
    conn.config.advanced.production = true;
    assert!(conn.may_change(false).is_err());
    assert!(conn.may_change(true).is_ok());
}

/// A new command that writes must ask too, so the list is checked in the source.
#[test]
fn every_command_that_writes_asks_about_production() {
    let sources = [
        include_str!("../../../src/commands/schema.rs"),
        include_str!("../../../src/commands/data_import.rs"),
        include_str!("../../../src/commands/mongo.rs"),
        include_str!("../../../src/commands/redis.rs"),
    ]
    .join("\n");
    for name in [
        "apply_changes",
        "create_table",
        "create_view",
        "create_schema",
        "drop_schema",
        "apply_edits",
        "import_apply",
        "mongo_insert",
        "mongo_replace",
        "mongo_delete",
        "mongo_create_index",
        "mongo_drop_index",
        "redis_edit",
        "redis_rename",
        "redis_delete",
        "redis_ttl",
    ] {
        let from = sources.find(&format!("pub async fn {name}(")).expect(name);
        let body = &sources[from..from + sources[from..].find("\n}\n").expect(name)];
        assert!(
            body.contains("confirmed: bool"),
            "{name} takes no confirmation"
        );
        assert!(
            body.contains("may_change(confirmed)")
                || body.contains("_to_write(&state, &id, confirmed)"),
            "{name} does not check it"
        );
    }
}

#[tokio::test]
async fn a_table_page_with_very_large_values_can_still_be_edited_safely() {
    let pool = sqlite::open_memory().await.unwrap();
    for sql in [
        "CREATE TABLE big (id INTEGER PRIMARY KEY, body TEXT)",
        "INSERT INTO big SELECT value, printf('%.*c', 2000000, 'x') FROM \
         (WITH RECURSIVE n(value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM n WHERE value < 10) SELECT value FROM n)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let conn = OpenConn::new(
        Db::Sqlite(pool),
        ConnectionConfig::sqlite("b".into(), "b".into(), String::new()),
    );
    let page = conn
        .page("main", "big", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 10);
    assert_eq!(page.rows[0][1]["$binary"], serde_json::json!(2_000_000));
    // The check made before saving over such a cell knows it has not changed.
    let now = vec![serde_json::json!("x".repeat(2_000_000))];
    let expected = vec![("body".to_string(), page.rows[0][1].clone())];
    assert_eq!(crate::db::edit::stale(&expected, &now), None);
}

/// A table page whose filter would run for a very long time, ended by the time
/// limit and by Stop, after which the connections still work.
async fn page_can_be_ended(conn: &OpenConn, schema: &str, slow: &str) {
    let limited = OpenConn::new(conn.db.clone(), {
        let mut c = conn.config.clone();
        c.advanced.query_timeout_secs = 1;
        c
    });
    let started = std::time::Instant::now();
    for _ in 0..5 {
        let error = limited
            .page(schema, "t", None, 0, 10, None, Some(slow))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("time limit"), "{error}");
    }
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );

    let stop = AtomicBool::new(false);
    let press = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        stop.store(true, Ordering::SeqCst);
    };
    let started = std::time::Instant::now();
    let (page, ()) = tokio::join!(
        conn.page_watched(schema, "t", None, 0, 10, None, Some(slow), Some(&stop)),
        press
    );
    assert!(page.unwrap_err().to_string().contains("Stopped"));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );

    // More ended pages than the pool holds, and it still serves one.
    let page = limited
        .page(schema, "t", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(page.total, 1);
}

#[tokio::test]
async fn a_slow_table_page_can_be_ended_on_sqlite() {
    let pool = sqlite::open_memory().await.unwrap();
    for sql in ["CREATE TABLE t (id int)", "INSERT INTO t VALUES (1)"] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let conn = OpenConn::new(
        Db::Sqlite(pool),
        ConnectionConfig::sqlite("s".into(), "s".into(), String::new()),
    );
    let slow = "(WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) \
                SELECT count(*) FROM n) > 0";
    page_can_be_ended(&conn, "main", slow).await;
}

#[tokio::test]
async fn a_slow_table_page_can_be_ended_on_the_servers() {
    for (driver, prefix, port, slow) in [
        (Driver::Postgres, "PG", "5432", "pg_sleep(30) IS NOT NULL"),
        (Driver::Mysql, "MYSQL", "3306", "sleep(30) = 0"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let Some(conn) = live(driver, prefix, port, dir.path()).await else {
            continue;
        };
        let schema = "rp_slow";
        for sql in [
            "DROP SCHEMA IF EXISTS rp_slow",
            "CREATE SCHEMA rp_slow",
            "CREATE TABLE rp_slow.t (id int PRIMARY KEY)",
            "INSERT INTO rp_slow.t VALUES (1)",
        ] {
            if sql.starts_with("DROP") && driver == Driver::Postgres {
                ran(&conn.db, "DROP SCHEMA IF EXISTS rp_slow CASCADE").await;
            } else {
                ran(&conn.db, sql).await;
            }
        }
        page_can_be_ended(&conn, schema, slow).await;
        let mut read_only = conn.config.clone();
        read_only.advanced.read_only = true;
        page_can_be_ended(&OpenConn::new(conn.db.clone(), read_only), schema, slow).await;
    }
}

#[test]
fn a_silent_database_behind_a_tunnel_is_named_as_such() {
    let mut config = ConnectionConfig::sqlite("a".into(), "a".into(), String::new());
    config.advanced.connect_timeout_secs = 10;
    let said = behind_tunnel(sqlx::Error::PoolTimedOut.into(), &config).to_string();
    for part in [
        "tunnel opened",
        "did not answer within 10 s",
        "driver, host and port",
        "127.0.0.1",
    ] {
        assert!(said.contains(part), "{said}");
    }
    // Anything else already says what went wrong.
    let other = behind_tunnel(AppError::Invalid("bad password".into()), &config);
    assert_eq!(other.to_string(), "bad password");
}
