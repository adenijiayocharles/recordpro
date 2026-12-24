use super::*;
use crate::connection::config::{ConnectionConfig, Driver};
use sqlx::AssertSqlSafe;

fn view(name: &str, from: &str) -> (String, String) {
    (name.into(), format!("CREATE VIEW {name} AS SELECT * FROM {from};"))
}

fn names(v: Vec<(String, String)>) -> Vec<String> {
    v.into_iter().map(|x| x.0).collect()
}

#[test]
fn a_view_comes_after_the_views_it_reads() {
    let views = vec![view("a_top", "b_mid"), view("b_mid", "c_base"), view("c_base", "t")];
    assert_eq!(names(in_dependency_order(views)), ["c_base", "b_mid", "a_top"]);
    // Part of a longer name is not a mention.
    let views = vec![view("a", "sales_archive"), view("sales", "t")];
    assert_eq!(names(in_dependency_order(views)), ["a", "sales"]);
    // Two that seem to read each other are still both written.
    let views = vec![view("x", "y"), view("y", "x")];
    assert_eq!(in_dependency_order(views).len(), 2);
}

/// The child sorts before its parent and the top view before the one it reads,
/// so writing them in listing order would fail.
const SETUP: [&str; 4] = [
    "CREATE TABLE {s}z_parent (id int NOT NULL, PRIMARY KEY (id))",
    "CREATE TABLE {s}a_child (id int NOT NULL, parent int, PRIMARY KEY (id), FOREIGN KEY (parent) REFERENCES {s}z_parent (id))",
    "CREATE VIEW {s}m_base AS SELECT id FROM {s}a_child",
    "CREATE VIEW {s}b_top AS SELECT id FROM {s}m_base",
];

async fn run(db: &Db, sql: &str) {
    let done = match db {
        Db::Sqlite(p) => sqlx::raw_sql(AssertSqlSafe(sql.to_string())).execute(p).await.map(|_| ()),
        Db::Postgres(p) => sqlx::raw_sql(AssertSqlSafe(sql.to_string())).execute(p).await.map(|_| ()),
        Db::MySql(p) => sqlx::raw_sql(AssertSqlSafe(sql.to_string())).execute(p).await.map(|_| ()),
        _ => unreachable!(),
    };
    done.unwrap_or_else(|e| panic!("{e}\n{sql}"));
}

async fn listing(db: &Db, schema: &str) -> Vec<String> {
    let all = db.schema().await.unwrap();
    let found = all.schemas.iter().find(|s| s.name == schema).unwrap();
    let mut names: Vec<String> = found.tables.iter().map(|t| t.name.clone()).collect();
    names.sort();
    names
}

async fn memory() -> Db {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    Db::Sqlite(pool)
}

#[tokio::test]
async fn a_sqlite_script_builds_the_same_objects() {
    let from = memory().await;
    for s in SETUP {
        run(&from, &s.replace("{s}", "")).await;
    }
    run(&from, "CREATE INDEX child_parent ON a_child (parent)").await;
    run(&from, "INSERT INTO z_parent VALUES (41)").await;
    let script = schema_ddl(&from, "main").await.unwrap();
    assert!(script.contains("CREATE INDEX child_parent"), "{script}");
    assert!(!script.contains("INSERT"), "rows were exported");
    let to = memory().await;
    run(&to, &script).await;
    assert_eq!(listing(&to, "main").await, listing(&from, "main").await);
}

fn server(prefix: &str, driver: Driver) -> Option<(ConnectionConfig, String)> {
    let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_{prefix}_{k}")).ok();
    let host = var("HOST")?;
    let mut c = ConnectionConfig::sqlite("ddl".into(), "ddl".into(), String::new());
    c.driver = driver;
    c.file = None;
    c.host = host;
    c.port = var("PORT")?.parse().unwrap();
    c.user = var("USER")?;
    c.database = var("DB")?;
    Some((c, var("PASSWORD")?))
}

/// Builds the objects, scripts them, drops the schema, and runs the script.
async fn replays(db: Db, drop: &str, create: &str) {
    run(&db, drop).await;
    run(&db, create).await;
    for s in SETUP {
        run(&db, &s.replace("{s}", "rp_exp.")).await;
    }
    let before = listing(&db, "rp_exp").await;
    let script = schema_ddl(&db, "rp_exp").await.unwrap();
    run(&db, drop).await;
    run(&db, &script).await;
    assert_eq!(listing(&db, "rp_exp").await, before, "{script}");
    run(&db, drop).await;
}

#[tokio::test]
async fn live_postgres_script_replays() {
    let Some((c, password)) = server("PG", Driver::Postgres) else {
        return;
    };
    let pool = crate::db::drivers::postgres::connect(&c, Some(&password), None)
        .await
        .unwrap();
    replays(Db::Postgres(pool), "DROP SCHEMA IF EXISTS rp_exp CASCADE", "CREATE SCHEMA rp_exp").await;
}

#[tokio::test]
async fn live_mysql_script_replays() {
    let Some((mut c, password)) = server("MYSQL", Driver::Mysql) else {
        return;
    };
    c.database = String::new();
    let pool = crate::db::drivers::mysql::connect(&c, Some(&password), None)
        .await
        .unwrap();
    replays(Db::MySql(pool), "DROP DATABASE IF EXISTS rp_exp", "CREATE DATABASE IF NOT EXISTS rp_exp").await;
}
