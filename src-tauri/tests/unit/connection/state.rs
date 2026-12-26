use super::*;
use crate::db::drivers::sqlite;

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
