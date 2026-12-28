use std::collections::BTreeSet;
use std::path::Path;

use super::*;
use crate::connection::config::{ConnectionConfig, Driver, SslMode};
use crate::transfer::schema_export::mysql::tests::{SAME, SETUP, lines, load, pool, run, server};
use crate::transfer::schema_export::tools::find::{default_dirs, find};

fn config(mode: Option<SslMode>) -> ConnectionConfig {
    let mut c = ConnectionConfig::sqlite("x".into(), "x".into(), String::new());
    c.driver = Driver::Mysql;
    c.file = None;
    c.host = "db.example.com".into();
    c.port = 3307;
    c.user = "ann".into();
    c.ssl.enabled = mode.is_some();
    c.ssl.mode = mode.unwrap_or_default();
    c
}

fn tool(mariadb: bool) -> Tool {
    Tool {
        path: "/x/mysqldump".into(),
        major: if mariadb { 11 } else { 8 },
        mariadb,
    }
}

const ALL: [ObjectKind; 5] = [
    ObjectKind::Tables,
    ObjectKind::Views,
    ObjectKind::Functions,
    ObjectKind::Triggers,
    ObjectKind::Events,
];

fn req(contents: Contents, kinds: &[ObjectKind]) -> ExportRequest {
    ExportRequest {
        engine: Default::default(),
        schema: "shop".into(),
        contents,
        kinds: kinds.iter().copied().collect::<BTreeSet<_>>(),
    }
}

fn flags(
    config: &ConnectionConfig,
    req: &ExportRequest,
    tool: &Tool,
    tunnel: Option<u16>,
) -> Result<Vec<String>, String> {
    args(
        config,
        Path::new("/tmp/o.cnf"),
        req,
        &["v1".into()],
        &["-t1".into(), "t2".into()],
        tool,
        tunnel,
    )
}

#[test]
fn everything_is_asked_for_from_one_snapshot() {
    let a = flags(
        &config(None),
        &req(Contents::StructureAndData, &ALL),
        &tool(false),
        None,
    )
    .unwrap();
    assert_eq!(a[0], "--defaults-file=/tmp/o.cnf");
    for flag in [
        "--single-transaction",
        "--hex-blob",
        "--no-tablespaces",
        "--set-gtid-purged=OFF",
        "--skip-add-drop-table",
        "--skip-comments",
        "--triggers",
        "--routines",
        "--events",
        "--host=db.example.com",
        "--port=3307",
        "--user=ann",
        "--ssl-mode=DISABLED",
    ] {
        assert!(a.iter().any(|x| x == flag), "{flag} missing from {a:?}");
    }
    // The whole database, so routines come before the views that call them.
    assert_eq!(
        a[a.len() - 4..],
        ["--databases", "--no-create-db", "--", "shop"]
    );
    assert!(!a.iter().any(|x| x.starts_with("--ignore-table")), "{a:?}");
}

#[test]
fn contents_and_ticks_change_the_flags() {
    let has = |a: &[String], f: &str| a.iter().any(|x| x == f);
    let data = flags(
        &config(None),
        &req(Contents::Data, &ALL),
        &tool(false),
        None,
    )
    .unwrap();
    for flag in ["--no-create-info", "--skip-triggers"] {
        assert!(has(&data, flag), "{data:?}");
    }
    assert!(
        !has(&data, "--routines")
            && !has(&data, "--events")
            && has(&data, "--ignore-table=shop.v1"),
        "{data:?}"
    );
    let structure = flags(
        &config(None),
        &req(Contents::Structure, &[ObjectKind::Tables]),
        &tool(false),
        None,
    )
    .unwrap();
    assert!(
        has(&structure, "--no-data")
            && has(&structure, "--skip-triggers")
            && !has(&structure, "--routines")
            && has(&structure, "--ignore-table=shop.v1"),
        "{structure:?}"
    );
    // With no table or view ticked, each one is left out by name.
    let routines = flags(
        &config(None),
        &req(Contents::Structure, &[ObjectKind::Functions]),
        &tool(false),
        None,
    )
    .unwrap();
    assert!(
        has(&routines, "--no-data") && has(&routines, "--routines"),
        "{routines:?}"
    );
    assert!(
        has(&routines, "--ignore-table=shop.-t1") && has(&routines, "--ignore-table=shop.v1"),
        "{routines:?}"
    );
    let maria = flags(&config(None), &req(Contents::Data, &ALL), &tool(true), None).unwrap();
    assert!(
        !maria
            .iter()
            .any(|x| x.starts_with("--set-gtid") || x.starts_with("--ssl-mode"))
            && has(&maria, "--skip-ssl"),
        "{maria:?}"
    );
}

#[test]
fn ssl_is_never_weakened() {
    let r = req(Contents::Structure, &ALL);
    let mut c = config(Some(SslMode::VerifyCa));
    assert!(flags(&c, &r, &tool(false), None).is_err(), "no CA");
    c.ssl.ca_cert = Some("/etc/ca.pem".into());
    let a = flags(&c, &r, &tool(false), Some(61000)).unwrap();
    for flag in [
        "--ssl-mode=VERIFY_CA",
        "--ssl-ca=/etc/ca.pem",
        "--host=127.0.0.1",
        "--port=61000",
    ] {
        assert!(a.iter().any(|x| x == flag), "{flag} missing from {a:?}");
    }
    // The name on the certificate cannot be checked through a tunnel.
    c.ssl.mode = SslMode::VerifyFull;
    assert!(flags(&c, &r, &tool(false), Some(61000)).is_err());
    assert!(
        flags(&c, &r, &tool(false), None)
            .unwrap()
            .iter()
            .any(|x| x == "--ssl-mode=VERIFY_IDENTITY")
    );
    assert!(
        flags(&c, &r, &tool(true), None)
            .unwrap()
            .iter()
            .any(|x| x == "--ssl-verify-server-cert")
    );
}

#[test]
fn mariadb_is_not_trusted_to_insist_on_encryption() {
    let r = req(Contents::Structure, &ALL);
    // Its client carries on in the clear when the server offers no TLS.
    assert!(flags(&config(Some(SslMode::Require)), &r, &tool(true), None).is_err());
    let a = flags(&config(Some(SslMode::Prefer)), &r, &tool(true), None).unwrap();
    for flag in ["--ssl", "--skip-ssl-verify-server-cert"] {
        assert!(a.iter().any(|x| x == flag), "{flag} missing from {a:?}");
    }
}

#[test]
fn the_password_is_only_in_the_option_file() {
    assert_eq!(
        option_file("a\"b\\c#d"),
        "[client]\npassword=\"a\\\"b\\\\c#d\"\n"
    );
    assert_eq!(option_file(""), "[client]\n");
    let a = flags(
        &config(None),
        &req(Contents::Data, &ALL),
        &tool(false),
        None,
    )
    .unwrap();
    assert!(!a.iter().any(|x| x.contains("password")), "{a:?}");
}

#[tokio::test]
async fn live_mysqldump_round_trip() {
    let Some(s) = server() else { return };
    let pool = pool(&s, &s.user, &s.password).await;
    let dirs = default_dirs();
    let dump = find("mysqldump", None, &dirs).expect("mysqldump is needed for this test");
    let mut c = config(None);
    c.host = s.host.clone();
    c.port = s.port;
    c.user = s.user.clone();
    load(
        &s,
        &format!(
            "DELIMITER |\n{}",
            SETUP.trim().replace(";\n", "|\n").trim_end_matches(';')
        ),
    );
    // mysqldump keeps six digits of a FLOAT; the export says so.
    run(
        &pool,
        "UPDATE `Rp Exp`.`a.Values` SET f = 1.5 WHERE f IS NOT NULL",
    )
    .await;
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
    let mut request = req(Contents::StructureAndData, &ALL);
    request.schema = "Rp Exp".into();
    let views = ["b_top".to_string(), "m_base".into()];
    let tables = ["a.Values".to_string(), "log".into(), "z_parent".into()];
    export(
        &dump,
        &Connection {
            config: &c,
            password: Some(&s.password),
            tunnel_port: None,
        },
        &request,
        (&views, &tables),
        "CREATE DATABASE IF NOT EXISTS `Rp Exp`",
        &["a note".into()],
        &[
            ("PROCEDURE".into(), "tidy".into()),
            ("FUNCTION".into(), "zfn".into()),
        ],
        &mut out,
    )
    .await
    .unwrap();
    out.finish().unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(
        script.contains("-- Not included: a note")
            && script.ends_with("ALTER FUNCTION `zfn` SQL SECURITY INVOKER;\n"),
        "{script}"
    );
    assert!(
        !script.contains("DEFINER=`") && !script.contains("SQL SECURITY DEFINER"),
        "{script}"
    );
    let mut before = Vec::new();
    for sql in SAME {
        before.push(lines(&pool, sql).await);
    }
    run(&pool, "DROP DATABASE `Rp Exp`").await;
    load(&s, &script);
    for (sql, expected) in SAME.iter().zip(before) {
        assert_eq!(lines(&pool, sql).await, expected, "{sql}\n{script}");
    }
    run(&pool, "DROP DATABASE `Rp Exp`").await;
}

#[test]
fn the_login_file_is_not_read() {
    let command = process(Path::new("/x/mysqldump"), &[]);
    let file = command
        .as_std()
        .get_envs()
        .find(|(k, _)| *k == "MYSQL_TEST_LOGIN_FILE");
    assert_eq!(
        file.and_then(|(_, v)| v),
        Some(std::ffi::OsStr::new("/dev/null"))
    );
}
