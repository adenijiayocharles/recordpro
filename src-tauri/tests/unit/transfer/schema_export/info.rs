use super::*;
use crate::db::Db;

async fn memory(setup: &'static str) -> Db {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::raw_sql(setup).execute(&pool).await.unwrap();
    Db::Sqlite(pool)
}

#[tokio::test]
async fn only_kinds_the_database_has_are_offered() {
    let db =
        memory("CREATE TABLE a (x); CREATE TABLE b (x); CREATE VIEW v AS SELECT x FROM a").await;
    let info = info(&db, "main").await.unwrap();
    let kinds: Vec<(ObjectKind, u64)> = info.kinds.iter().map(|k| (k.kind, k.count)).collect();
    assert_eq!(kinds, [(ObjectKind::Tables, 2), (ObjectKind::Views, 1)]);
    assert_eq!(info.needs, [(ObjectKind::Views, ObjectKind::Tables)]);
    assert!(info.not_included.is_empty());
}

#[tokio::test]
async fn export_writes_the_chosen_schema() {
    let db = memory("CREATE TABLE a (x); INSERT INTO a VALUES (1)").await;
    let dir = tempfile::Builder::new()
        .prefix("rp-export-")
        .tempdir()
        .unwrap();
    let path = dir.path().join("out.sql");
    let mut out = output::Output::create(
        path.to_str().unwrap(),
        false,
        Default::default(),
        Box::new(|_| {}),
    )
    .unwrap();
    let req = ExportRequest {
        engine: Default::default(),
        schema: "main".into(),
        contents: Contents::StructureAndData,
        kinds: [ObjectKind::Tables].into(),
    };
    let used = export(&db, &req, &mut out).await.unwrap();
    out.finish().unwrap();
    assert_eq!(used, "built in");
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .contains("INSERT INTO \"a\"")
    );
}

#[tokio::test]
async fn live_postgres_info_reports_what_depends_on_what() {
    let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_PG_{k}")).ok();
    let Some(host) = var("HOST") else { return };
    let mut c =
        crate::connection::config::ConnectionConfig::sqlite("x".into(), "x".into(), String::new());
    c.driver = crate::connection::config::Driver::Postgres;
    c.file = None;
    c.host = host;
    c.port = var("PORT").unwrap().parse().unwrap();
    c.user = var("USER").unwrap();
    c.database = var("DB").unwrap();
    let pool = crate::db::drivers::postgres::connect(&c, var("PASSWORD").as_deref(), None)
        .await
        .unwrap();
    sqlx::raw_sql("DROP SCHEMA IF EXISTS rp_info CASCADE; CREATE SCHEMA rp_info; CREATE TYPE rp_info.m AS ENUM ('a'); \
        CREATE SEQUENCE rp_info.s; CREATE TABLE rp_info.t (m rp_info.m, n int DEFAULT nextval('rp_info.s')); CREATE VIEW rp_info.v AS SELECT m FROM rp_info.t")
        .execute(&pool).await.unwrap();
    let db = Db::Postgres(pool);
    let info = info(&db, "rp_info").await.unwrap();
    for pair in [
        (ObjectKind::Tables, ObjectKind::Types),
        (ObjectKind::Tables, ObjectKind::Sequences),
        (ObjectKind::Views, ObjectKind::Tables),
    ] {
        assert!(
            info.needs.contains(&pair),
            "{pair:?} not in {:?}",
            info.needs
        );
    }
    let Db::Postgres(pool) = db else {
        unreachable!()
    };
    sqlx::raw_sql("DROP SCHEMA rp_info CASCADE")
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_preview_is_the_structure_as_text_up_to_a_limit() {
    let db = memory("CREATE TABLE a (x); INSERT INTO a VALUES (1)").await;
    let req = ExportRequest {
        engine: Default::default(),
        schema: "main".into(),
        contents: Contents::StructureAndData,
        kinds: [ObjectKind::Tables].into(),
    };
    let text = preview(&db, req.clone(), 10_000).await.unwrap();
    assert!(
        text.contains("CREATE TABLE a") && !text.contains("INSERT"),
        "{text}"
    );
    let err = preview(&db, req, 20).await.unwrap_err().to_string();
    assert!(err.contains("too large to preview"), "{err}");
}
