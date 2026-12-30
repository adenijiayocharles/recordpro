use sqlx::AssertSqlSafe;
use sqlx::mysql::{MySqlConnection, MySqlPool};

use super::*;
use crate::connection::config::{ConnectionConfig, Driver};
use crate::db::drivers::mysql::connect;
use crate::db::routines::text::check_routine;
use crate::db::routines::{ParamMode, Parameter, RoutineRun, SaveOutcome};
use crate::error::AppResult;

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

async fn session(pool: &MySqlPool) -> MySqlConnection {
    pool.acquire().await.unwrap().detach()
}

async fn read(pool: &MySqlPool, db: &str, name: &str) -> RoutineDetail {
    detail(pool, db, name, RoutineKind::Procedure)
        .await
        .unwrap()
}

async fn save_as(
    pool: &MySqlPool,
    db: &str,
    sql: &str,
    original: Option<&RoutineDetail>,
) -> AppResult<SaveOutcome> {
    save(&mut session(pool).await, pool, db, sql, original, false).await
}

async fn leftovers(pool: &MySqlPool, db: &str) -> usize {
    let listed = list(pool, db).await.unwrap();
    listed
        .iter()
        .filter(|r| r.name.starts_with("rp_try_"))
        .count()
}

#[test]
fn restore_outcomes() {
    let old = || "CREATE …".to_string();
    let p = || ("p".to_string(), RoutineKind::Procedure);
    assert!(matches!(
        outcome(p(), Ok(()), None, old(), vec!["w".into()]),
        SaveOutcome::Saved { warnings, .. } if warnings == ["w"]
    ));
    assert!(matches!(
        outcome(p(), Err("bad".into()), Some(Ok(())), old(), vec![]),
        SaveOutcome::Restored { error } if error == "bad"
    ));
    for restore in [Some(Err("worse".to_string())), None] {
        assert!(matches!(
            outcome(p(), Err("bad".into()), restore, old(), vec![]),
            SaveOutcome::Lost { definition, .. } if definition == "CREATE …"
        ));
    }
}

#[tokio::test]
async fn live_edit_replaces_the_body_and_keeps_settings() {
    let Some((pool, db)) = live().await else {
        return;
    };
    run(&pool, "DROP PROCEDURE IF EXISTS `rp we``ird`").await;
    let mut conn = session(&pool).await;
    for sql in [
        "SET SESSION sql_mode = 'ANSI_QUOTES'",
        "SET NAMES utf8mb4 COLLATE utf8mb4_bin",
        "CREATE PROCEDURE `rp we``ird`() SELECT 'before'",
    ] {
        sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    }
    let original = read(&pool, &db, "rp we`ird").await;
    let sql = original
        .definition
        .as_deref()
        .unwrap()
        .replace("'before'", "'after; END'");
    let saved = save_as(&pool, &db, &sql, Some(&original)).await.unwrap();
    assert!(matches!(saved, SaveOutcome::Saved { .. }), "{saved:?}");

    let now = read(&pool, &db, "rp we`ird").await;
    assert_eq!(now.definition.as_deref(), Some(sql.as_str()));
    assert_eq!(now.sql_mode, original.sql_mode);
    assert_eq!(now.collation, original.collation);
    assert_eq!(leftovers(&pool, &db).await, 0);
    run(&pool, "DROP PROCEDURE `rp we``ird`").await;
}

#[tokio::test]
async fn live_a_bad_edit_leaves_the_original() {
    let Some((pool, db)) = live().await else {
        return;
    };
    let original = read(&pool, &db, "rp_read").await;
    let sql = original
        .definition
        .clone()
        .unwrap()
        .replace("SELECT a", "SELEC a");
    let error = save_as(&pool, &db, &sql, Some(&original))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("syntax"), "{error}");
    assert_eq!(
        read(&pool, &db, "rp_read").await.definition,
        original.definition
    );
    assert_eq!(leftovers(&pool, &db).await, 0);
}

#[tokio::test]
async fn live_a_changed_routine_is_not_overwritten() {
    let Some((pool, db)) = live().await else {
        return;
    };
    let original = read(&pool, &db, "rp_read").await;
    run(&pool, "DROP PROCEDURE rp_read").await;
    run(&pool, "CREATE PROCEDURE rp_read() SELECT 'theirs'").await;
    let sql = original.definition.clone().unwrap();
    let error = save_as(&pool, &db, &sql, Some(&original))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("changed"), "{error}");
    let now = read(&pool, &db, "rp_read").await.definition.unwrap();
    assert!(now.contains("theirs"));
}

#[tokio::test]
async fn live_a_new_routine_is_created_once_and_dropped() {
    let Some((pool, db)) = live().await else {
        return;
    };
    run(&pool, "DROP PROCEDURE IF EXISTS rp_new").await;
    let sql = "CREATE PROCEDURE rp_new()\nBEGIN\n  SELECT 1;\nEND";
    save_as(&pool, &db, sql, None).await.unwrap();
    let again = save_as(&pool, &db, sql, None).await.unwrap_err();
    assert!(again.to_string().contains("already"), "{again}");
    let elsewhere = save_as(&pool, &db, "CREATE PROCEDURE mysql.rp_new() SELECT 1", None).await;
    assert!(elsewhere.is_err());
    drop_routine(&pool, &db, "rp_new", RoutineKind::Procedure)
        .await
        .unwrap();
    assert!(
        detail(&pool, &db, "rp_new", RoutineKind::Procedure)
            .await
            .is_err()
    );
    assert!(
        drop_routine(&pool, &db, "rp_new", RoutineKind::Procedure)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn live_save_keeps_grants() {
    let Some((pool, db)) = live().await else {
        return;
    };
    for sql in [
        "DROP USER IF EXISTS rp_grantee".to_string(),
        "CREATE USER rp_grantee IDENTIFIED BY 'rp-grantee-1'".to_string(),
        format!("GRANT EXECUTE ON PROCEDURE `{db}`.rp_read TO rp_grantee WITH GRANT OPTION"),
    ] {
        run(&pool, &sql).await;
    }
    let original = read(&pool, &db, "rp_read").await;
    let sql = original.definition.clone().unwrap().replace("x;y", "z");
    let plan = save_plan(&pool, &db, &sql, Some(&original)).await.unwrap();
    assert!(!plan.grants_unknown);
    assert!(
        plan.grants.iter().any(|g| g.contains("rp_grantee")),
        "{plan:?}"
    );
    assert_eq!(plan.statements.len(), 2);
    let saved = save_as(&pool, &db, &sql, Some(&original)).await.unwrap();
    assert!(
        matches!(&saved, SaveOutcome::Saved { warnings, .. } if warnings.is_empty()),
        "{saved:?}"
    );
    let after = grants(&pool, &db, "rp_read", RoutineKind::Procedure)
        .await
        .unwrap();
    let kept = after.iter().find(|g| g.contains("rp_grantee")).unwrap();
    assert!(
        kept.contains("EXECUTE") && kept.ends_with("WITH GRANT OPTION"),
        "{kept}"
    );
    run(&pool, "DROP USER rp_grantee").await;
}

#[tokio::test]
async fn live_a_function_the_user_may_not_create_leaves_the_original() {
    let Some((pool, db)) = live().await else {
        return;
    };
    for sql in [
        "DROP USER IF EXISTS rp_writer".to_string(),
        "CREATE USER rp_writer IDENTIFIED BY 'rp-writer-1'".to_string(),
        format!("GRANT ALL ON `{db}`.* TO rp_writer"),
        "GRANT SHOW_ROUTINE ON *.* TO rp_writer".to_string(),
    ] {
        run(&pool, &sql).await;
    }
    let (mut cfg, _) = config().unwrap();
    cfg.user = "rp_writer".into();
    let limited = connect(&cfg, Some("rp-writer-1"), None).await.unwrap();
    let original = detail(&limited, &db, "rp_double", RoutineKind::Function)
        .await
        .unwrap();
    let sql = original
        .definition
        .clone()
        .unwrap()
        .replace("n * 2", "n * 3");
    let plan = save_plan(&limited, &db, &sql, Some(&original))
        .await
        .unwrap();
    assert!(plan.grants_unknown, "this user cannot read the grant table");
    let refused = save_as(&limited, &db, &sql, Some(&original))
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("permissions"), "{refused}");
    let tried = save(
        &mut session(&limited).await,
        &limited,
        &db,
        &sql,
        Some(&original),
        true,
    )
    .await;
    assert!(tried.is_err(), "{tried:?}");
    let now = detail(&pool, &db, "rp_double", RoutineKind::Function)
        .await
        .unwrap();
    assert_eq!(now.definition, original.definition);
    assert_eq!(leftovers(&pool, &db).await, 0);
    limited.close().await;
    run(&pool, "DROP USER rp_writer").await;
}

fn param(name: &str, mode: ParamMode, data_type: &str) -> Parameter {
    Parameter {
        name: name.into(),
        mode,
        data_type: data_type.into(),
        type_label: data_type.into(),
    }
}

#[test]
fn builds_the_call() {
    let params = [
        param("who", ParamMode::In, "varchar"),
        param("found", ParamMode::Out, "int"),
        param("total", ParamMode::Inout, "decimal"),
        param("raw", ParamMode::In, "varbinary"),
        param("note", ParamMode::In, "text"),
    ];
    let given = |values: [Option<&str>; 4]| values.map(|v| v.map(String::from)).to_vec();
    let call = |values| {
        run_statements(
            "db",
            "do`it",
            RoutineKind::Procedure,
            &params,
            &given(values),
        )
    };
    let built = call([Some(r"o'\"), Some("-1.5"), Some("0x0aFF"), None]).unwrap();
    assert_eq!(built.setup, ["SET @rp_p2 = -1.5"]);
    // What History keeps holds no value that was typed.
    assert_eq!(built.recorded, "CALL `db`.`do``it`(?, ?, ?, ?, ?)");
    assert_eq!(
        built.call,
        r"CALL `db`.`do``it`('o''\\', @rp_p1, @rp_p2, X'0aFF', NULL)"
    );
    assert_eq!(
        built.outputs.as_deref(),
        Some("SELECT @rp_p1 AS `found`, @rp_p2 AS `total`")
    );
    assert!(call([None, Some("1); DROP TABLE t; --"), None, None]).is_err());
    assert!(call([None, None, Some("abc"), None]).is_err());
    assert!(call([None, None, Some("0xF"), None]).is_err());
    assert!(run_statements("db", "p", RoutineKind::Procedure, &params, &[]).is_err());

    let built = run_statements(
        "db",
        "f",
        RoutineKind::Function,
        &[param("n", ParamMode::In, "int")],
        &[Some("2".into())],
    )
    .unwrap();
    assert_eq!(built.call, "SELECT `db`.`f`(2) AS `f`");
    assert_eq!(built.outputs, None);
}

async fn call(
    pool: &MySqlPool,
    db: &str,
    name: &str,
    args: &[Option<String>],
    rows: usize,
) -> RoutineRun {
    let params = read(pool, db, name).await.parameters;
    let built = run_statements(db, name, RoutineKind::Procedure, &params, args).unwrap();
    execute(&mut session(pool).await, &built, rows).await
}

#[tokio::test]
async fn live_run_returns_each_result_and_outputs() {
    let Some((pool, db)) = live().await else {
        return;
    };
    for sql in [
        "DROP PROCEDURE IF EXISTS rp_many",
        "CREATE PROCEDURE rp_many(IN a INT, OUT b VARCHAR(20), INOUT c INT) BEGIN \
         SELECT a AS first; SELECT 1 WHERE FALSE; SELECT 'x' AS second, 'y' AS third; \
         SET b = 'done'; SET c = c + a; END",
    ] {
        run(&pool, sql).await;
    }
    let ran = call(
        &pool,
        &db,
        "rp_many",
        &[Some("5".into()), Some("10".into())],
        100,
    )
    .await;
    assert!(ran.error.is_none(), "{:?}", ran.error);
    let names: Vec<Vec<&str>> = ran
        .results
        .iter()
        .map(|r| r.columns.iter().map(|c| c.name.as_str()).collect())
        .collect();
    // A result with no rows cannot be told from the end of a call, so it is left out.
    assert_eq!(names, [vec!["first"], vec!["second", "third"]]);
    let output = ran.output.unwrap();
    assert_eq!(output.columns[0].name, "b");
    assert_eq!(output.rows[0][0], "done");
    assert_eq!(output.rows[0][1], "15");
    run(&pool, "DROP PROCEDURE rp_many").await;
}

#[tokio::test]
async fn live_run_reads_to_the_end() {
    let Some((pool, db)) = live().await else {
        return;
    };
    for sql in [
        "DROP PROCEDURE IF EXISTS rp_long",
        "DROP TABLE IF EXISTS rp_done",
        "CREATE TABLE rp_done (n INT)",
        "CREATE PROCEDURE rp_long() BEGIN \
         WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < 1000) SELECT a.n FROM s a JOIN (SELECT 1 UNION SELECT 2) b; \
         INSERT INTO rp_done VALUES (1); SELECT 'bad' FROM nowhere_at_all; END",
    ] {
        run(&pool, sql).await;
    }
    let ran = call(&pool, &db, "rp_long", &[], 10).await;
    assert_eq!(ran.results[0].rows.len(), 10);
    assert!(ran.results[0].truncated);
    // The error that follows the rows is reported, with the rows kept.
    assert!(ran.error.unwrap().message.contains("nowhere_at_all"));
    let done: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM rp_done")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(done.0, 1, "the rows past the limit were still read");
    run(&pool, "DROP PROCEDURE rp_long").await;
    run(&pool, "DROP TABLE rp_done").await;
}
