use super::*;
use crate::connection::config::ConnectionConfig;
use crate::connection::state;

struct Fixture {
    conns: Connections,
    history: History,
    _dir: tempfile::TempDir,
}

impl Fixture {
    async fn new(change: impl FnOnce(&mut ConnectionConfig)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("t.sqlite");
        std::fs::File::create(&file).unwrap();
        let mut config =
            ConnectionConfig::sqlite("s".into(), "shop".into(), file.display().to_string());
        change(&mut config);
        let conns = Connections::default();
        let conn = state::open(&config, None, None, dir.path()).await.unwrap();
        conns.insert("s".into(), conn).await;
        let history = History::open(&dir.path().join("history.sqlite"))
            .await
            .unwrap();
        Self {
            conns,
            history,
            _dir: dir,
        }
    }

    async fn run(&self, request: Request<'_>) -> QueryRun {
        run(&self.conns, &self.history, "s", request).await.unwrap()
    }

    async fn sql(&self, sql: &str) -> QueryRun {
        self.run(Request {
            sql,
            ..Request::default()
        })
        .await
    }

    async fn logged(&self) -> Vec<(String, String)> {
        self.history
            .list(None, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|e| (e.sql, e.status))
            .collect()
    }
}

fn message(run: &QueryRun) -> (&str, Option<&str>) {
    match run {
        QueryRun::Error { error } => (error.message.as_str(), error.code.as_deref()),
        QueryRun::Ok { .. } => panic!("it ran"),
    }
}

#[tokio::test]
async fn destructive_statements_wait_for_a_yes_and_only_then_are_logged() {
    let f = Fixture::new(|_| {}).await;
    f.sql("CREATE TABLE t (x INTEGER)").await;
    let asked = f.sql("DROP TABLE t").await;
    assert_eq!(message(&asked).1, Some("needs_confirm"));
    assert_eq!(f.logged().await.len(), 1);
    let done = f
        .run(Request {
            sql: "DROP TABLE t",
            confirmed: true,
            ..Request::default()
        })
        .await;
    assert!(matches!(done, QueryRun::Ok { .. }));
    assert_eq!(f.logged().await[0], ("DROP TABLE t".into(), "ok".into()));
}

#[tokio::test]
async fn a_production_source_asks_before_any_change_but_not_before_a_read() {
    let f = Fixture::new(|c| c.advanced.production = true).await;
    assert_eq!(
        message(&f.sql("CREATE TABLE t (x INTEGER)").await).1,
        Some("needs_confirm")
    );
    assert!(matches!(f.sql("SELECT 1").await, QueryRun::Ok { .. }));
}

#[tokio::test]
async fn blank_text_errors_and_an_opted_out_source_logs_nothing() {
    let f = Fixture::new(|c| c.advanced.record_history = false).await;
    assert_eq!(message(&f.sql("   ").await).0, "There is nothing to run");
    assert!(matches!(f.sql("SELECT 1").await, QueryRun::Ok { .. }));
    assert!(f.logged().await.is_empty());
}

#[tokio::test]
async fn only_a_plain_read_is_paged_and_page_turns_are_not_logged() {
    let f = Fixture::new(|c| c.advanced.fetch_size = 2).await;
    let page = |sql, skip| Request {
        sql,
        console: Some("c"),
        skip,
        ..Request::default()
    };
    let read = "SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3";
    let QueryRun::Ok { result } = f.run(page(read, 2)).await else {
        panic!()
    };
    assert!(result.pageable && result.rows.len() == 1);
    assert!(f.logged().await.is_empty());
    let refused = f.run(page("CREATE TABLE t (x INTEGER)", 2)).await;
    assert_eq!(
        message(&refused).0,
        "Only a plain SELECT can be paged through"
    );
    assert!(
        run(
            &f.conns,
            &f.history,
            "s",
            Request {
                sql: read,
                skip: 2,
                ..Request::default()
            }
        )
        .await
        .is_err()
    );
}

// ---- what a production source asks about ----

fn production_config(production: bool) -> ConnectionConfig {
    let mut c = ConnectionConfig::sqlite("i".into(), "n".into(), "f".into());
    c.advanced.production = production;
    c
}

#[test]
fn production_asks_for_changes_and_not_for_reads() {
    let prod = production_config(true);
    assert!(production_reason(&prod, "INSERT INTO t VALUES (1)").is_some());
    assert!(production_reason(&prod, "CREATE TABLE t (x int)").is_some());
    assert!(production_reason(&prod, "UPDATE t SET x = 1 WHERE id = 2").is_some());
    assert!(production_reason(&prod, "SELECT * FROM t").is_none());
    assert!(production_reason(&prod, "EXPLAIN SELECT 1").is_none());
    // Off, nothing extra is asked.
    assert!(production_reason(&production_config(false), "INSERT INTO t VALUES (1)").is_none());
}

/// On a read-only source the rest of a result past the page shown is not read:
/// here the rows after the first page take far longer than the time limit.
#[tokio::test]
async fn the_rest_of_a_long_read_only_result_is_not_waited_for() {
    use crate::connection::config::Driver;
    for (driver, prefix, sql) in [
        (
            Driver::Postgres,
            "PG",
            "SELECT CASE WHEN g > 600 THEN pg_sleep(1) END, repeat('x', 1000) \
             FROM generate_series(1, 700) g",
        ),
        (
            Driver::Mysql,
            "MYSQL",
            "SELECT IF(n > 600, SLEEP(1), 0), REPEAT('x', 1000) FROM rp_tail",
        ),
    ] {
        let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_{prefix}_{k}")).ok();
        let Some(host) = var("HOST") else { continue };
        let dir = tempfile::tempdir().unwrap();
        let mut config = ConnectionConfig::sqlite("s".into(), "s".into(), String::new());
        config.driver = driver;
        config.file = None;
        config.host = host;
        config.port = var("PORT").unwrap().parse().unwrap();
        config.user = var("USER").unwrap();
        config.database = var("DB").unwrap_or_default();
        config.advanced.query_timeout_secs = 20;
        config.advanced.fetch_size = 500;
        config.advanced.record_history = false;
        let password = var("PASSWORD");
        let mut conn = state::open(&config, password.as_deref(), None, dir.path())
            .await
            .unwrap();
        if driver == Driver::Mysql {
            for s in [
                "CREATE DATABASE IF NOT EXISTS rp_tail_db",
                "CREATE TABLE IF NOT EXISTS rp_tail_db.rp_tail (n int PRIMARY KEY)",
            ] {
                assert!(
                    matches!(conn.db.run(s, 1).await, QueryRun::Ok { .. }),
                    "{s}"
                );
            }
            let values: Vec<String> = (0..700).map(|n| format!("({n})")).collect();
            let fill = format!(
                "REPLACE INTO rp_tail_db.rp_tail VALUES {}",
                values.join(",")
            );
            assert!(matches!(conn.db.run(&fill, 1).await, QueryRun::Ok { .. }));
            conn.db.close().await;
            config.database = "rp_tail_db".into();
            config.advanced.read_only = true;
            conn = state::open(&config, password.as_deref(), None, dir.path())
                .await
                .unwrap();
        } else {
            conn.db.close().await;
            config.advanced.read_only = true;
            conn = state::open(&config, password.as_deref(), None, dir.path())
                .await
                .unwrap();
        }
        let conns = Connections::default();
        conns.insert("s".into(), conn).await;
        let history = History::open_memory().await.unwrap();
        let started = std::time::Instant::now();
        for sql in [sql, sql, "SELECT 1"] {
            let request = Request {
                sql,
                console: Some("c"),
                ..Request::default()
            };
            match run(&conns, &history, "s", request).await.unwrap() {
                QueryRun::Ok { result } => assert!(result.rows.len() == 500 || sql == "SELECT 1"),
                QueryRun::Error { error } => panic!("{prefix}: {}", error.message),
            }
        }
        assert!(
            started.elapsed().as_secs() < 15,
            "{prefix}: {:?}",
            started.elapsed()
        );
    }
}

/// A server ends a console's connection after sleep, a network change or a
/// restart. The console has to say so and then work again.
#[tokio::test]
async fn a_console_whose_connection_was_dropped_says_so_and_then_works() {
    use crate::connection::config::Driver;
    for (driver, prefix, kill) in [
        (Driver::Postgres, "PG", "SELECT pg_terminate_backend($)"),
        (Driver::Mysql, "MYSQL", "KILL $"),
    ] {
        let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_{prefix}_{k}")).ok();
        let Some(host) = var("HOST") else { continue };
        let dir = tempfile::tempdir().unwrap();
        let mut config = ConnectionConfig::sqlite("s".into(), "s".into(), String::new());
        config.driver = driver;
        config.file = None;
        config.host = host;
        config.port = var("PORT").unwrap().parse().unwrap();
        config.user = var("USER").unwrap();
        config.database = var("DB").unwrap_or_default();
        config.advanced.record_history = false;
        let password = var("PASSWORD");
        let connect = || state::open(&config, password.as_deref(), None, dir.path());
        let conns = Connections::default();
        conns.insert("s".into(), connect().await.unwrap()).await;
        let history = History::open_memory().await.unwrap();
        let run = async |sql: &str| {
            let request = Request {
                sql,
                console: Some("c"),
                ..Request::default()
            };
            run(&conns, &history, "s", request).await.unwrap()
        };

        // A mistake inside a transaction is not a lost connection.
        run("CREATE TEMPORARY TABLE rp_kept (n int)").await;
        run("BEGIN").await;
        let mistake = run("SELECT * FROM rp_no_such_table").await;
        assert_ne!(message(&mistake).1, Some("session_lost"), "{prefix}");
        run("ROLLBACK").await;
        let kept = run("SELECT * FROM rp_kept").await;
        assert!(
            matches!(kept, QueryRun::Ok { .. }),
            "{prefix}: same session"
        );

        let pinned = conns.session("s", "c").await.unwrap();
        let backend = pinned.lock().await.backend_id().await.unwrap();
        let other = connect().await.unwrap();
        other
            .db
            .run(&kill.replace('$', &backend.to_string()), 1)
            .await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;

        let lost = run("SELECT 1").await;
        assert_eq!(message(&lost).1, Some("session_lost"), "{prefix}");
        assert!(message(&lost).0.contains("transaction"), "{prefix}");
        let next = run("SELECT 1").await;
        assert!(matches!(next, QueryRun::Ok { .. }), "{prefix}");
    }
}
