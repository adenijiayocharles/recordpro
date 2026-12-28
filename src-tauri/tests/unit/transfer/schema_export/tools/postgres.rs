use std::collections::BTreeSet;

use super::*;
use crate::connection::config::{ConnectionConfig, Driver, SslMode};
use crate::transfer::schema_export::postgres::tests::{DROP, SETUP, pool, run, snapshot};
use crate::transfer::schema_export::tools::find::{default_dirs, find};

fn server(mode: Option<SslMode>) -> ConnectionConfig {
    let mut c = ConnectionConfig::sqlite("x".into(), "x".into(), String::new());
    c.driver = Driver::Postgres;
    c.file = None;
    c.host = "db.example.com".into();
    c.port = 5433;
    c.user = "ann".into();
    c.database = "shop".into();
    c.ssl.enabled = mode.is_some();
    c.ssl.mode = mode.unwrap_or_default();
    c
}

fn get<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

#[test]
fn the_connection_is_handed_over_in_the_environment() {
    let e = env(&server(None), Some("secret"), None, 18).unwrap();
    for (key, value) in [
        ("PGHOST", "db.example.com"),
        ("PGPORT", "5433"),
        ("PGUSER", "ann"),
        ("PGDATABASE", "shop"),
        ("PGPASSWORD", "secret"),
        ("PGSSLMODE", "disable"),
        ("PGCLIENTENCODING", "UTF8"),
    ] {
        assert_eq!(get(&e, key), Some(value), "{key}");
    }
    assert_eq!(
        get(&env(&server(None), None, None, 18).unwrap(), "PGPASSWORD"),
        None
    );
}

#[test]
fn a_tunnel_keeps_the_real_host_for_certificates() {
    let e = env(&server(None), None, Some(61000), 18).unwrap();
    assert_eq!(
        (get(&e, "PGHOST"), get(&e, "PGHOSTADDR"), get(&e, "PGPORT")),
        (Some("db.example.com"), Some("127.0.0.1"), Some("61000"))
    );
}

#[test]
fn ssl_is_never_weakened() {
    for (mode, expected) in [
        (SslMode::Disable, "disable"),
        (SslMode::Prefer, "prefer"),
        (SslMode::Require, "require"),
    ] {
        assert_eq!(
            get(
                &env(&server(Some(mode)), None, None, 18).unwrap(),
                "PGSSLMODE"
            ),
            Some(expected)
        );
    }
    let mut with_ca = server(Some(SslMode::VerifyCa));
    with_ca.ssl.ca_cert = Some("/etc/ca.pem".into());
    with_ca.ssl.client_cert = Some("/etc/me.pem".into());
    with_ca.ssl.client_key = Some("/etc/me.key".into());
    let e = env(&with_ca, None, None, 18).unwrap();
    assert_eq!(
        (get(&e, "PGSSLMODE"), get(&e, "PGSSLROOTCERT")),
        (Some("verify-ca"), Some("/etc/ca.pem"))
    );
    assert_eq!(
        (get(&e, "PGSSLCERT"), get(&e, "PGSSLKEY")),
        (Some("/etc/me.pem"), Some("/etc/me.key"))
    );
    // Without a CA only full checking against the system's roots can be asked for.
    let e = env(&server(Some(SslMode::VerifyFull)), None, None, 16).unwrap();
    assert_eq!(get(&e, "PGSSLROOTCERT"), Some("system"));
    assert!(env(&server(Some(SslMode::VerifyFull)), None, None, 15).is_err());
    assert!(env(&server(Some(SslMode::VerifyCa)), None, None, 18).is_err());
}

/// `pg_restore -l -v` of a real dump, pg_dump 18.
const LIST: &str = "\
;
; Selected TOC Entries:
;
3922; 0 0 ENCODING - ENCODING 
20; 2615 30982 SCHEMA - Lx rp
269; 1255 30983 FUNCTION Lx tf() rp
;\tdepends on: 20
3926; 0 0 COMMENT Lx FUNCTION tf() rp
;\tdepends on: 269
265; 1259 30986 TABLE Lx t rp
;\tdepends on: 20
3927; 0 0 COMMENT Lx COLUMN t.n rp
;\tdepends on: 265
268; 1259 31009 MATERIALIZED VIEW Lx m rp
;\tdepends on: 265 20
263; 1259 30984 SEQUENCE Lx t_id_seq rp
;\tdepends on: 20 265
264; 1259 30985 SEQUENCE Lx t_s_seq rp
;\tdepends on: 20 265
3928; 0 0 SEQUENCE OWNED BY Lx t_s_seq rp
;\tdepends on: 264
267; 1259 31005 VIEW Lx v rp
;\tdepends on: 265 20
3756; 2604 30989 DEFAULT Lx t s rp
;\tdepends on: 264 265 265
3917; 0 30986 TABLE DATA Lx t rp
;\tdepends on: 265
3929; 0 0 SEQUENCE SET Lx t_id_seq rp
;\tdepends on: 263
3930; 0 0 SEQUENCE SET Lx t_s_seq rp
;\tdepends on: 264
3760; 2606 30994 CONSTRAINT Lx t t_pkey rp
;\tdepends on: 265
3761; 1259 31016 INDEX Lx mi rp
;\tdepends on: 268
3763; 2620 31004 TRIGGER Lx t g rp
;\tdepends on: 269 265
3919; 0 31009 MATERIALIZED VIEW DATA Lx m rp
;\tdepends on: 268 3921
";

const ALL: [ObjectKind; 8] = [
    ObjectKind::Tables,
    ObjectKind::Views,
    ObjectKind::MaterializedViews,
    ObjectKind::Functions,
    ObjectKind::Triggers,
    ObjectKind::Types,
    ObjectKind::Sequences,
    ObjectKind::Grants,
];

/// The dump ids kept.
fn kept(without: &[ObjectKind], contents: Contents) -> Vec<u32> {
    let kinds: BTreeSet<ObjectKind> = ALL.into_iter().filter(|k| !without.contains(k)).collect();
    let mut ids: Vec<u32> = filter_list(LIST, &kinds, contents)
        .lines()
        .map(|l| l.split(';').next().unwrap().parse().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

#[test]
fn the_listing_is_cut_to_what_was_ticked() {
    let all = [
        20, 263, 264, 265, 267, 268, 269, 3756, 3760, 3761, 3763, 3917, 3919, 3922, 3926, 3927,
        3928, 3929, 3930,
    ];
    let without = |gone: &[u32]| {
        all.iter()
            .copied()
            .filter(|id| !gone.contains(id))
            .collect::<Vec<_>>()
    };
    assert_eq!(kept(&[], Contents::StructureAndData), all);
    // The function, its comment, and the trigger that calls it.
    assert_eq!(
        kept(&[ObjectKind::Functions], Contents::StructureAndData),
        without(&[269, 3926, 3763])
    );
    assert_eq!(
        kept(&[ObjectKind::Views], Contents::StructureAndData),
        without(&[267])
    );
    // A serial's sequence goes with Sequences; an identity's belongs to its table.
    assert_eq!(
        kept(&[ObjectKind::Sequences], Contents::StructureAndData),
        without(&[264, 3928, 3930, 3756])
    );
    assert_eq!(kept(&[], Contents::Data), [3917, 3929, 3930]);
    assert_eq!(
        kept(&[], Contents::Structure),
        without(&[3917, 3919, 3929, 3930])
    );
    let no_tables = kept(&[ObjectKind::Tables], Contents::StructureAndData);
    for gone in [265, 3927, 3917, 3760, 3763, 263, 3929, 3928] {
        assert!(!no_tables.contains(&gone), "{gone} in {no_tables:?}");
    }
}

#[test]
fn the_public_schema_is_not_made_again() {
    let list =
        "20; 2615 2200 SCHEMA - public rp\n5; 0 0 COMMENT - SCHEMA public rp\n;\tdepends on: 20\n";
    assert_eq!(filter_list(list, &ALL.into(), Contents::Structure), "");
}

#[tokio::test]
async fn live_pg_dump_round_trip() {
    let Some(pool) = pool().await else { return };
    let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_PG_{k}")).unwrap();
    let dirs = default_dirs();
    let (Some(dump), Some(restore)) = (
        find("pg_dump", None, &dirs),
        find("pg_restore", None, &dirs),
    ) else {
        panic!("pg_dump is needed for this test");
    };
    let mut config = server(None);
    config.host = var("HOST");
    config.port = var("PORT").parse().unwrap();
    config.user = var("USER");
    config.database = var("DB");
    let env = env(&config, Some(&var("PASSWORD")), None, dump.major).unwrap();
    run(&pool, DROP).await;
    run(&pool, SETUP).await;
    let dir = tempfile::Builder::new()
        .prefix("rp-export-")
        .tempdir()
        .unwrap();
    let path = dir.path().join("out.sql");
    let req = ExportRequest {
        engine: Default::default(),
        schema: "Rp Exp".into(),
        contents: Contents::StructureAndData,
        kinds: ALL
            .into_iter()
            .filter(|k| *k != ObjectKind::Grants)
            .collect(),
    };
    let mut out = Output::create(
        path.to_str().unwrap(),
        false,
        Default::default(),
        Box::new(|_| {}),
    )
    .unwrap();
    export(
        (&dump, &restore),
        &env,
        &req,
        &mut out,
        &["a note".into()],
        &[r#""Rp Exp".zdefault()"#.into()],
    )
    .await
    .unwrap();
    out.finish().unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    let before = snapshot(&pool).await;
    assert!(
        script.contains("-- Not included: a note")
            && script.ends_with("ALTER ROUTINE \"Rp Exp\".zdefault() SECURITY INVOKER;\n"),
        "{script}"
    );
    run(&pool, DROP).await;
    let psql = dump.path.with_file_name("psql");
    let loaded = std::process::Command::new(psql)
        .args(["-X", "-q", "-v", "ON_ERROR_STOP=1", "-f"])
        .arg(&path)
        .envs(env.iter().cloned())
        .output()
        .unwrap();
    assert!(
        loaded.status.success(),
        "{}\n{script}",
        String::from_utf8_lossy(&loaded.stderr)
    );
    let after = snapshot(&pool).await;
    for (i, (a, b)) in after.iter().zip(&before).enumerate() {
        assert_eq!(a, b, "comparison {i}\n{script}");
    }
    // Cancelling leaves no file behind.
    let cancelled = dir.path().join("cancelled.sql");
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut out =
        Output::create(cancelled.to_str().unwrap(), false, flag, Box::new(|_| {})).unwrap();
    assert!(
        export((&dump, &restore), &env, &req, &mut out, &[], &[])
            .await
            .is_err()
    );
    drop(out);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    run(&pool, DROP).await;
}

/// A build from before psql could be told to refuse commands in a script.
#[cfg(unix)]
#[tokio::test]
async fn a_dump_tool_that_does_not_guard_its_script_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::Builder::new()
        .prefix("rp-export-")
        .tempdir()
        .unwrap();
    let fake = |name: &str, body: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Tool {
            path,
            major: 17,
            mariadb: false,
        }
    };
    let dump = fake("pg_dump", "exit 0");
    let req = ExportRequest {
        engine: Default::default(),
        schema: "s".into(),
        contents: Contents::Structure,
        kinds: ALL.into(),
    };
    for (restore, guarded) in [
        (
            "case $1 in --list) ;; *) printf -- '-- old\\n\\nSELECT 1;\\n';; esac",
            false,
        ),
        (
            "case $1 in --list) ;; *) printf -- '-- new\\n\\n\\\\restrict k1\\nSELECT 1;\\n\\\\unrestrict k1\\n';; esac",
            true,
        ),
        (
            "case $1 in --list) ;; *) printf -- '\\\\restrict k1\\nSELECT 1;\\n';; esac",
            false,
        ),
    ] {
        let restore = fake("pg_restore", restore);
        let path = dir.path().join("out.sql");
        let mut out = Output::create(
            path.to_str().unwrap(),
            true,
            Default::default(),
            Box::new(|_| {}),
        )
        .unwrap();
        let result = export((&dump, &restore), &[], &req, &mut out, &[], &[]).await;
        assert_eq!(result.is_ok(), guarded, "{result:?}");
    }
}

#[test]
fn a_signature_psql_would_obey_is_not_appended() {
    let plain = ["public.f(integer)".to_string()];
    assert_eq!(
        invoker_lines(&plain).unwrap(),
        "ALTER ROUTINE public.f(integer) SECURITY INVOKER;\n"
    );
    let hostile = ["public.f() \\! id".to_string()];
    assert!(invoker_lines(&hostile).is_err());
}
