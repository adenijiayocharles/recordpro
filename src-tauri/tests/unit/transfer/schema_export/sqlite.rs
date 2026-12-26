use std::collections::BTreeSet;

use sqlx::{AssertSqlSafe, Row, SqlitePool};

use super::*;
use crate::transfer::schema_export::Contents;

async fn memory() -> SqlitePool {
    sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap()
}

async fn run(pool: &SqlitePool, sql: &str) {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string())).execute(pool).await.unwrap_or_else(|e| panic!("{e}\n{sql}"));
}

async fn lines(pool: &SqlitePool, sql: &str) -> Vec<String> {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string())).fetch_all(pool).await.unwrap().iter().map(|r| r.get::<String, _>(0)).collect()
}

async fn script(pool: &SqlitePool, contents: Contents, kinds: &[ObjectKind]) -> String {
    let dir = tempfile::Builder::new().prefix("rp-export-").tempdir().unwrap();
    let path = dir.path().join("out.sql");
    let mut out = Output::create(path.to_str().unwrap(), false, Default::default(), Box::new(|_| {})).unwrap();
    let req = ExportRequest { schema: "main".into(), contents, kinds: kinds.iter().copied().collect::<BTreeSet<_>>() };
    export(pool, &req, &mut out).await.unwrap();
    out.finish().unwrap();
    std::fs::read_to_string(path).unwrap()
}

const ALL: [ObjectKind; 3] = [ObjectKind::Tables, ObjectKind::Views, ObjectKind::Triggers];

const SETUP: &str = r#"
CREATE TABLE z_parent (id INTEGER PRIMARY KEY AUTOINCREMENT, "order" TEXT);
CREATE TABLE a_child (id INTEGER PRIMARY KEY, parent INTEGER REFERENCES z_parent (id));
CREATE TABLE "Order.Items" ("select" TEXT, b BLOB, big INTEGER, r REAL, n TEXT, twice INTEGER GENERATED ALWAYS AS (big / 2) STORED);
CREATE TABLE log (note TEXT);
CREATE INDEX child_parent ON a_child (parent);
CREATE VIEW m_base AS SELECT id FROM a_child;
CREATE VIEW b_top AS SELECT id FROM m_base;
INSERT INTO z_parent VALUES (7, 'seven');
DELETE FROM z_parent;
INSERT INTO z_parent VALUES (3, 'it''s');
INSERT INTO a_child VALUES (1, 3);
INSERT INTO "Order.Items" ("select", b, big, r, n) VALUES ('a''b\c' || char(10) || 'd' || char(0) || 'e', X'00FF', 9223372036854775807, 0.1, NULL);
INSERT INTO "Order.Items" ("select", b, big, r, n) VALUES ('', X'', -1, 9e999, 'x');
CREATE TRIGGER child_log AFTER INSERT ON a_child BEGIN INSERT INTO log VALUES ('added; ' || new.id); END;
"#;

const DUMPS: [&str; 4] = [
    r#"SELECT typeof("select") || hex("select") || ' ' || typeof(b) || hex(b) || ' ' || big || ' ' || typeof(r) || r || ' ' || typeof(n) || ' ' || twice FROM "Order.Items" ORDER BY rowid"#,
    "SELECT id || ' ' || \"order\" FROM z_parent ORDER BY id",
    "SELECT id || ' ' || parent FROM a_child ORDER BY id",
    "SELECT name || ' ' || seq FROM sqlite_sequence ORDER BY name",
];

const OBJECTS: &str = "SELECT type || ' ' || name FROM sqlite_master ORDER BY 1";

#[tokio::test]
async fn sqlite_round_trip() {
    let from = memory().await;
    run(&from, SETUP).await;
    let script = script(&from, Contents::StructureAndData, &ALL).await;
    let to = memory().await;
    run(&to, &script).await;
    for sql in DUMPS.iter().chain([&OBJECTS, &"SELECT note FROM log"]) {
        assert_eq!(lines(&to, sql).await, lines(&from, sql).await, "{sql}\n{script}");
    }
}

#[tokio::test]
async fn sqlite_contents_and_kinds() {
    let from = memory().await;
    run(&from, SETUP).await;
    let structure = script(&from, Contents::Structure, &ALL).await;
    assert!(!structure.contains("INSERT INTO \""), "{structure}");
    let data = script(&from, Contents::Data, &ALL).await;
    assert!(data.contains("INSERT INTO \"z_parent\""), "{data}");
    assert!(!data.contains("CREATE "), "{data}");
    let no_views = script(&from, Contents::StructureAndData, &[ObjectKind::Tables, ObjectKind::Triggers]).await;
    assert!(!no_views.contains("CREATE VIEW"), "{no_views}");
}

#[tokio::test]
async fn sqlite_virtual_tables_are_named_as_left_out() {
    let from = memory().await;
    run(&from, "CREATE VIRTUAL TABLE docs USING fts5(body); CREATE TABLE t (a)").await;
    assert!(unsupported(&from).await.unwrap().iter().any(|s| s.contains("docs")));
    let script = script(&from, Contents::StructureAndData, &ALL).await;
    assert!(script.lines().any(|l| l.starts_with("--") && l.contains("docs")), "{script}");
    let to = memory().await;
    run(&to, &script).await;
}
