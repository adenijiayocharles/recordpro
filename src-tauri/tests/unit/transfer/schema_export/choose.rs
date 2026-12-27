use super::*;
use crate::connection::config::Driver;

fn config(driver: Driver, prefix: &str) -> Option<(ConnectionConfig, String)> {
    let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_{prefix}_{k}")).ok();
    let mut c = ConnectionConfig::sqlite("x".into(), "x".into(), String::new());
    c.driver = driver;
    c.file = None;
    c.host = var("HOST")?;
    c.port = var("PORT")?.parse().unwrap();
    c.user = var("USER")?;
    c.database = if driver == Driver::Postgres {
        var("DB")?
    } else {
        String::new()
    };
    Some((c, var("PASSWORD")?))
}

fn request(schema: &str, engine: Engine, kinds: &[ObjectKind]) -> ExportRequest {
    ExportRequest {
        schema: schema.into(),
        contents: Contents::Structure,
        kinds: kinds.iter().copied().collect(),
        engine,
    }
}

async fn write(db: &Db, access: &Access<'_>, req: &ExportRequest) -> AppResult<(String, String)> {
    let dir = tempfile::Builder::new()
        .prefix("rp-export-")
        .tempdir()
        .unwrap();
    let path = dir.path().join("out.sql");
    let mut out = Output::create(
        path.to_str().unwrap(),
        false,
        Default::default(),
        Box::new(|_| {}),
    )
    .unwrap();
    let used = run(db, access, req, &mut out).await?;
    out.finish().unwrap();
    Ok((used, std::fs::read_to_string(path).unwrap()))
}

#[tokio::test]
async fn sqlite_has_no_tool_to_choose() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let db = Db::Sqlite(pool);
    let config = ConnectionConfig::sqlite("x".into(), "x".into(), String::new());
    let access = Access {
        config: &config,
        password: None,
        tunnel_port: None,
        tools_dir: None,
    };
    assert!(offer(&db, &access, "main").await.unwrap().is_none());
    assert!(
        write(
            &db,
            &access,
            &request("main", Engine::Tool, &[ObjectKind::Tables])
        )
        .await
        .is_err()
    );
    assert_eq!(
        write(
            &db,
            &access,
            &request("main", Engine::BuiltIn, &[ObjectKind::Tables])
        )
        .await
        .unwrap()
        .0,
        "built in"
    );
}

#[tokio::test]
async fn live_postgres_offers_and_uses_pg_dump() {
    let Some((config, password)) = config(Driver::Postgres, "PG") else {
        return;
    };
    let pool = crate::db::drivers::postgres::connect(&config, Some(&password), None)
        .await
        .unwrap();
    sqlx::raw_sql("DROP SCHEMA IF EXISTS rp_pick CASCADE; CREATE SCHEMA rp_pick; CREATE TABLE public.rp_far (id int); \
        CREATE FUNCTION rp_pick.f() RETURNS bigint LANGUAGE sql SECURITY DEFINER AS 'SELECT 1::bigint'; \
        CREATE VIEW rp_pick.v AS SELECT id FROM public.rp_far")
        .execute(&pool).await.unwrap();
    let db = Db::Postgres(pool);
    let access = Access {
        config: &config,
        password: Some(&password),
        tunnel_port: None,
        tools_dir: None,
    };
    let (status, notes) = offer(&db, &access, "rp_pick").await.unwrap().unwrap();
    assert!(
        matches!(&status, ToolStatus::Ready { label } if label.starts_with("pg_dump ")),
        "{status:?}"
    );
    assert!(notes.iter().any(|n| n.contains("rp_far")), "{notes:?}");
    let (used, script) = write(
        &db,
        &access,
        &request(
            "rp_pick",
            Engine::Tool,
            &[ObjectKind::Views, ObjectKind::Functions],
        ),
    )
    .await
    .unwrap();
    assert!(used.starts_with("pg_dump "), "{used}");
    assert!(
        script.contains("made with pg_dump")
            && script.contains("ALTER ROUTINE rp_pick.f() SECURITY INVOKER;"),
        "{script}"
    );
    let Db::Postgres(pool) = db else {
        unreachable!()
    };
    sqlx::raw_sql("DROP SCHEMA rp_pick CASCADE; DROP TABLE public.rp_far")
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn live_mysql_offers_and_uses_mysqldump() {
    let Some((config, password)) = config(Driver::Mysql, "MYSQL") else {
        return;
    };
    let pool = crate::db::drivers::mysql::connect(&config, Some(&password), None)
        .await
        .unwrap();
    for sql in [
        "DROP DATABASE IF EXISTS rp_pick",
        "CREATE DATABASE rp_pick",
        "CREATE TABLE rp_pick.t (price float)",
        "CREATE PROCEDURE rp_pick.p() SELECT 1",
    ] {
        sqlx::raw_sql(sql).execute(&pool).await.unwrap();
    }
    let db = Db::MySql(pool.clone());
    let access = Access {
        config: &config,
        password: Some(&password),
        tunnel_port: None,
        tools_dir: None,
    };
    let (status, notes) = offer(&db, &access, "rp_pick").await.unwrap().unwrap();
    assert!(
        matches!(&status, ToolStatus::Ready { label } if label.starts_with("mysqldump ")),
        "{status:?}"
    );
    assert!(notes.iter().any(|n| n.contains("t.price")), "{notes:?}");
    let kinds = [ObjectKind::Tables, ObjectKind::Functions];
    let (used, script) = write(&db, &access, &request("rp_pick", Engine::Tool, &kinds))
        .await
        .unwrap();
    assert!(used.starts_with("mysqldump "), "{used}");
    assert!(
        script.contains("made with mysqldump")
            && script.contains("-- Not included: the exact value of FLOAT"),
        "{script}"
    );
    assert!(
        script.contains("ALTER PROCEDURE `p` SQL SECURITY INVOKER;"),
        "{script}"
    );
    // It writes no GRANT, so it is not used when they are asked for.
    let err = write(
        &db,
        &access,
        &request(
            "rp_pick",
            Engine::Tool,
            &[ObjectKind::Tables, ObjectKind::Grants],
        ),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("grants"), "{err}");
    // The client would take a command from this body.
    sqlx::raw_sql("CREATE PROCEDURE rp_pick.trap() SELECT /*+ \\! id */ 1")
        .execute(&pool)
        .await
        .unwrap();
    let err = write(&db, &access, &request("rp_pick", Engine::Tool, &kinds))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("trap"), "{err}");
    sqlx::raw_sql("DROP DATABASE rp_pick")
        .execute(&pool)
        .await
        .unwrap();
}
