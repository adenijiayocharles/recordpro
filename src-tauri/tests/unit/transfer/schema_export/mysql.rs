use std::collections::BTreeSet;
use std::io::Write;
use std::process::{Command, Stdio};

use sqlx::mysql::MySqlPool;
use sqlx::{AssertSqlSafe, Row};

use super::*;
use crate::connection::config::{ConnectionConfig, Driver};
use crate::transfer::schema_export::Contents;

pub(crate) struct Server {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) password: String,
}

pub(crate) fn server() -> Option<Server> {
    let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).ok();
    Some(Server {
        host: var("HOST")?,
        port: var("PORT")?.parse().unwrap(),
        user: var("USER")?,
        password: var("PASSWORD")?,
    })
}

pub(crate) async fn pool(s: &Server, user: &str, password: &str) -> MySqlPool {
    let mut c = ConnectionConfig::sqlite("x".into(), "x".into(), String::new());
    c.driver = Driver::Mysql;
    c.file = None;
    c.host = s.host.clone();
    c.port = s.port;
    c.user = user.into();
    c.database = String::new();
    crate::db::drivers::mysql::connect(&c, Some(password), None)
        .await
        .unwrap()
}

/// Load a script the way a person would, with the `mysql` client.
pub(crate) fn load(s: &Server, sql: &str) {
    let client = std::env::var("RECORDPRO_TEST_MYSQL_CLIENT").unwrap_or_else(|_| "mysql".into());
    let mut child = Command::new(client)
        .args([
            "--no-defaults",
            "--default-character-set=utf8mb4",
            "--protocol=TCP",
            "--binary-mode",
        ])
        .args([
            format!("-h{}", s.host),
            format!("-P{}", s.port),
            format!("-u{}", s.user),
        ])
        .env("MYSQL_PWD", &s.password)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(sql.as_bytes())
        .unwrap();
    let done = child.wait_with_output().unwrap();
    assert!(
        done.status.success(),
        "{}\n{sql}",
        String::from_utf8_lossy(&done.stderr)
    );
}

pub(crate) async fn run(pool: &MySqlPool, sql: &str) {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{sql}"));
}

pub(crate) async fn lines(pool: &MySqlPool, sql: &str) -> Vec<String> {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .fetch_all(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{sql}"))
        .iter()
        .map(|r| {
            (0..r.len())
                .map(|i| {
                    String::from_utf8_lossy(
                        &r.try_get_unchecked::<Option<Vec<u8>>, _>(i)
                            .unwrap()
                            .unwrap_or_else(|| b"NULL".to_vec()),
                    )
                    .into_owned()
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect()
}

async fn try_script(
    pool: &MySqlPool,
    contents: Contents,
    kinds: &[ObjectKind],
) -> crate::error::AppResult<String> {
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
    let req = ExportRequest {
        engine: Default::default(),
        schema: "Rp Exp".into(),
        contents,
        kinds: kinds.iter().copied().collect::<BTreeSet<_>>(),
    };
    export(pool, &req, &mut out).await?;
    out.finish().unwrap();
    Ok(std::fs::read_to_string(path).unwrap())
}

const ALL: [ObjectKind; 5] = [
    ObjectKind::Tables,
    ObjectKind::Views,
    ObjectKind::Functions,
    ObjectKind::Triggers,
    ObjectKind::Events,
];

pub(crate) const SETUP: &str = r#"
DROP DATABASE IF EXISTS `Rp Exp`;
CREATE DATABASE `Rp Exp` CHARACTER SET utf8mb4;
USE `Rp Exp`;
CREATE TABLE z_parent (id int AUTO_INCREMENT PRIMARY KEY) AUTO_INCREMENT = 50;
CREATE TABLE `a.Values` (
  id int AUTO_INCREMENT PRIMARY KEY,
  parent int, `select` text, b bit(10), vb varbinary(8), bl blob, f float, d double, big decimal(40,10),
  j json, e enum('x','it''s'), s set('a','b'), g geometry, zero date, at timestamp(6) NULL, latin varchar(20) CHARACTER SET latin1,
  twice int GENERATED ALWAYS AS (parent * 2) STORED,
  FOREIGN KEY (parent) REFERENCES z_parent (id)
);
CREATE TABLE log (note text);
SET sql_mode = 'NO_AUTO_VALUE_ON_ZERO', time_zone = '+00:00';
INSERT INTO z_parent VALUES (0), (3);
INSERT INTO `a.Values` (parent, `select`, b, vb, bl, f, d, big, j, e, s, g, zero, at, latin) VALUES
  (3, 'a''b\\c\nd\0e ;; $$ 😀', b'1010000001', X'00FF', X'', 1.2345678, 0.1, 123456789012345678901234567890.0000000001,
   '{"k": "v\\n"}', 'it''s', 'a,b', ST_GeomFromText('POINT(1 2)'), '0000-00-00', '2026-01-02 03:04:05.000006', 'café'),
  (NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '');
CREATE FUNCTION zfn() RETURNS int DETERMINISTIC RETURN 1;
CREATE VIEW m_base AS SELECT id, zfn() AS one FROM `a.Values`;
CREATE VIEW b_top AS SELECT * FROM m_base;
CREATE PROCEDURE tidy() BEGIN DELETE FROM log WHERE note = ';;'; SELECT '$$'; END;
CREATE TRIGGER noted AFTER INSERT ON `a.Values` FOR EACH ROW BEGIN INSERT INTO log VALUES ('added'); END;
CREATE EVENT nightly ON SCHEDULE EVERY 1 DAY DO DELETE FROM `Rp Exp`.log;
"#;

pub(crate) const SAME: [&str; 6] = [
    "CHECKSUM TABLE `Rp Exp`.`a.Values`, `Rp Exp`.z_parent, `Rp Exp`.log",
    "SELECT id, parent, HEX(`select`), HEX(b), HEX(vb), HEX(bl), f * 1e0, d, big, j, e, s, HEX(g), zero, UNIX_TIMESTAMP(at), HEX(latin), twice FROM `Rp Exp`.`a.Values` ORDER BY id",
    "SELECT id FROM `Rp Exp`.z_parent ORDER BY id",
    "SELECT TABLE_NAME, TABLE_TYPE, AUTO_INCREMENT FROM information_schema.TABLES WHERE TABLE_SCHEMA = 'Rp Exp' ORDER BY 1",
    "SELECT ROUTINE_NAME, ROUTINE_TYPE, ROUTINE_DEFINITION, SQL_MODE FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = 'Rp Exp' ORDER BY 1",
    "SELECT TRIGGER_NAME, ACTION_STATEMENT FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = 'Rp Exp' UNION ALL SELECT EVENT_NAME, EVENT_DEFINITION FROM information_schema.EVENTS WHERE EVENT_SCHEMA = 'Rp Exp' ORDER BY 1",
];

#[test]
fn strip_definer_leaves_strings_alone() {
    assert_eq!(
        strip_definer("CREATE DEFINER=`a`@`%` PROCEDURE p() SELECT 1"),
        "CREATE PROCEDURE p() SELECT 1"
    );
    assert_eq!(
        strip_definer(
            "CREATE ALGORITHM=UNDEFINED DEFINER=`a``b`@`localhost` SQL SECURITY DEFINER VIEW v AS select 1"
        ),
        "CREATE ALGORITHM=UNDEFINED SQL SECURITY DEFINER VIEW v AS select 1"
    );
    // As mysqldump writes a trigger: the account ends inside a comment.
    assert_eq!(
        strip_definer("/*!50003 CREATE*/ /*!50017 DEFINER=`rp`@`127.0.0.1`*/ /*!50003 TRIGGER `t`"),
        "/*!50003 CREATE*/ /*!50017 */ /*!50003 TRIGGER `t`"
    );
    assert_eq!(
        strip_definer("CREATE DEFINER=CURRENT_USER() VIEW v"),
        "CREATE VIEW v"
    );
    let kept = "CREATE PROCEDURE p() SELECT 'DEFINER=`a`@`%` '";
    assert_eq!(strip_definer(kept), kept);
}

#[test]
fn what_the_mysql_client_would_obey_is_found() {
    for bad in [
        "BEGIN SELECT /*+ \\! id */ 1; END",
        "BEGIN /*!50000 \\! id */ SELECT 1; END",
        "BEGIN SELECT 1 \\! id\n; END",
        "BEGIN\n  delimiter x\nSELECT 1; END",
        "BEGIN SELECT '",
        "BEGIN SELECT 1 /* open",
    ] {
        assert!(client_would_obey(bad, ""), "{bad}");
    }
    for fine in [
        "BEGIN SELECT 'a\\'b \\! c', \"\\\\\", `x\\y`; END",
        "BEGIN -- \\! a comment\nSELECT 1; # \\! another\n/* C:\\temp\ndelimiter */ SELECT 1; END",
        "BEGIN SELECT delimiter_count, 'delimiter' FROM t; END",
    ] {
        assert!(!client_would_obey(fine, ""), "{fine}");
    }
    // Only ASCII space makes `--` a comment to the client.
    assert!(client_would_obey("SELECT 1 --\u{1} \\! id", ""));
    assert!(client_would_obey("SELECT 1 --\u{a0}\\! id", ""));
    // Optimizer hints and nested comments are read differently by the two.
    assert!(client_would_obey("SELECT /*+ ' \\! id ' */ 1", ""));
    assert!(client_would_obey("SELECT /*+ ' */ '\\! id ' FROM t", ""));
    assert!(client_would_obey("SELECT /*! 1 /* x */ */ 1", ""));
    assert!(!client_would_obey(
        "SELECT /*+ MAX_EXECUTION_TIME(5) */ 1",
        ""
    ));
    assert!(client_would_obey(
        "SELECT \"a\\b\"",
        "REAL_AS_FLOAT,ANSI_QUOTES"
    ));
    // The client also takes the command in the middle of a line.
    assert!(client_would_obey("SELECT 1 AS x; delimiter $$", ""));
    assert!(client_would_obey("SELECT 1 AS delimiter ;", ""));
    // Whatever stands before it.
    assert!(client_would_obey("SELECT my_delimiter FROM t", ""));
    assert!(!client_would_obey(
        "SELECT delimiter_count, 'delimiter x', `delimiter x` FROM t",
        ""
    ));
    // Under this mode a backslash does not escape, so the string ends at the next quote.
    assert!(client_would_obey(
        "SELECT 'a\\' \\! id -- '",
        "NO_BACKSLASH_ESCAPES"
    ));
}

#[tokio::test]
async fn live_mysql_a_body_the_client_would_obey_is_refused() {
    let Some(s) = server() else { return };
    let pool = pool(&s, &s.user, &s.password).await;
    run(&pool, "DROP DATABASE IF EXISTS `Rp Exp`").await;
    run(&pool, "CREATE DATABASE `Rp Exp`").await;
    run(
        &pool,
        "CREATE PROCEDURE `Rp Exp`.trap() SELECT /*+ \\! id */ 1",
    )
    .await;
    let err = try_script(&pool, Contents::Structure, &ALL)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("trap"), "{err}");
    run(&pool, "DROP DATABASE `Rp Exp`").await;
}

#[tokio::test]
async fn live_mysql_round_trip() {
    let Some(s) = server() else { return };
    let pool = pool(&s, &s.user, &s.password).await;
    load(
        &s,
        &format!(
            "DELIMITER |\n{}",
            SETUP.trim().replace(";\n", "|\n").trim_end_matches(';')
        ),
    );
    let script = try_script(&pool, Contents::StructureAndData, &ALL)
        .await
        .unwrap();
    assert!(!script.contains("DEFINER=`"), "{script}");
    let mut before = Vec::new();
    for sql in SAME {
        before.push(lines(&pool, sql).await);
    }
    run(&pool, "DROP DATABASE `Rp Exp`").await;
    load(&s, &script);
    for (sql, expected) in SAME.iter().zip(before) {
        assert_eq!(lines(&pool, sql).await, expected, "{sql}\n{script}");
    }
    // Without their definer they must not run with the rights of whoever loaded them.
    let rights = "SELECT CONCAT(ROUTINE_NAME, ' ', SECURITY_TYPE) FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = 'Rp Exp' \
        UNION ALL SELECT CONCAT(TABLE_NAME, ' ', SECURITY_TYPE) FROM information_schema.VIEWS WHERE TABLE_SCHEMA = 'Rp Exp' ORDER BY 1";
    assert_eq!(
        lines(&pool, rights).await,
        [
            "b_top INVOKER",
            "m_base INVOKER",
            "tidy INVOKER",
            "zfn INVOKER"
        ]
    );
    assert!(
        script
            .contains("-- Warning: triggers and events run as the account that loads this script"),
        "{script}"
    );
    let data = try_script(&pool, Contents::Data, &ALL).await.unwrap();
    assert!(!data.contains("CREATE "), "{data}");
    run(&pool, "DROP DATABASE `Rp Exp`").await;
}

#[tokio::test]
async fn live_mysql_unreadable_routine_is_an_error() {
    let Some(s) = server() else { return };
    let admin = pool(&s, &s.user, &s.password).await;
    run(&admin, "DROP DATABASE IF EXISTS `Rp Exp`").await;
    run(&admin, "CREATE DATABASE `Rp Exp`").await;
    run(&admin, "CREATE PROCEDURE `Rp Exp`.secret() SELECT 1").await;
    run(&admin, "DROP USER IF EXISTS rp_low@'%'").await;
    run(&admin, "CREATE USER rp_low@'%' IDENTIFIED BY 'low'").await;
    // It may run the routine, so it is listed, but not read it.
    run(&admin, "GRANT SELECT, EXECUTE ON `Rp Exp`.* TO rp_low@'%'").await;
    let low = pool(&s, "rp_low", "low").await;
    let err = try_script(&low, Contents::Structure, &ALL)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("secret"), "{err}");
    // With no right to it at all it is not even listed, so the script says so.
    run(&admin, "REVOKE EXECUTE ON `Rp Exp`.* FROM rp_low@'%'").await;
    let low = pool(&s, "rp_low", "low").await;
    let script = try_script(&low, Contents::Structure, &ALL).await.unwrap();
    assert!(
        script.contains("-- Not included: any stored routine this account cannot see"),
        "{script}"
    );
    run(&admin, "DROP USER rp_low@'%'").await;
    run(&admin, "DROP DATABASE `Rp Exp`").await;
}

#[tokio::test]
async fn live_mysql_lists_what_reaches_into_another_database() {
    let Some(s) = server() else { return };
    let pool = pool(&s, &s.user, &s.password).await;
    for sql in [
        "DROP DATABASE IF EXISTS rp_near",
        "DROP DATABASE IF EXISTS rp_far",
        "CREATE DATABASE rp_far",
        "CREATE DATABASE rp_near",
        "CREATE TABLE rp_far.t (id int)",
        "CREATE FUNCTION rp_far.one() RETURNS int DETERMINISTIC RETURN 1",
        "CREATE VIEW rp_near.v AS SELECT id FROM rp_far.t",
        "CREATE VIEW rp_near.w AS SELECT rp_far.one() AS n",
        "CREATE TABLE rp_near.own (id int)",
    ] {
        run(&pool, sql).await;
    }
    let notes = unsupported(&pool, "rp_near").await.unwrap().join("\n");
    for sql in ["DROP DATABASE rp_near", "DROP DATABASE rp_far"] {
        run(&pool, sql).await;
    }
    assert!(
        notes.contains("rp_far.t") && notes.contains("rp_far.one"),
        "{notes}"
    );
}

#[tokio::test]
async fn live_mysql_an_event_keeps_the_time_it_fires() {
    let Some(s) = server() else { return };
    let pool = pool(&s, &s.user, &s.password).await;
    run(&pool, "DROP DATABASE IF EXISTS `Rp Exp`").await;
    load(
        &s,
        "CREATE DATABASE `Rp Exp`; SET time_zone = '+05:00'; CREATE EVENT `Rp Exp`.later ON SCHEDULE AT '2030-01-01 10:00:00' DO SELECT 1;\n",
    );
    const WHEN: &str = "SELECT CONCAT(EXECUTE_AT, ' ', TIME_ZONE) FROM information_schema.EVENTS WHERE EVENT_SCHEMA = 'Rp Exp'";
    let before = lines(&pool, WHEN).await;
    let script = try_script(&pool, Contents::Structure, &ALL).await.unwrap();
    run(&pool, "DROP DATABASE `Rp Exp`").await;
    load(&s, &script);
    let after = lines(&pool, WHEN).await;
    run(&pool, "DROP DATABASE `Rp Exp`").await;
    assert_eq!(after, before, "{script}");
}

#[tokio::test]
async fn live_mysql_writes_database_column_and_routine_grants() {
    let Some(s) = server() else { return };
    let pool = pool(&s, &s.user, &s.password).await;
    for sql in [
        "DROP DATABASE IF EXISTS `Rp Exp`",
        "DROP USER IF EXISTS rp_db@'%'",
        "CREATE DATABASE `Rp Exp`",
        "CREATE TABLE `Rp Exp`.t (id int, secret int)",
        "CREATE FUNCTION `Rp Exp`.one() RETURNS int DETERMINISTIC RETURN 1",
        "CREATE USER rp_db@'%' IDENTIFIED BY 'x'",
        "GRANT SELECT, INSERT ON `Rp Exp`.* TO rp_db@'%'",
        "GRANT UPDATE (secret) ON `Rp Exp`.t TO rp_db@'%'",
        "GRANT EXECUTE ON FUNCTION `Rp Exp`.one TO rp_db@'%'",
    ] {
        run(&pool, sql).await;
    }
    let mut kinds = ALL.to_vec();
    kinds.push(ObjectKind::Grants);
    let script = try_script(&pool, Contents::Structure, &kinds)
        .await
        .unwrap();
    const HELD: &str = "SHOW GRANTS FOR rp_db@'%'";
    let before = lines(&pool, HELD).await;
    for sql in [
        "DROP DATABASE `Rp Exp`",
        "DROP USER rp_db@'%'",
        "CREATE USER rp_db@'%' IDENTIFIED BY 'x'",
    ] {
        run(&pool, sql).await;
    }
    load(&s, &script);
    let after = lines(&pool, HELD).await;
    for sql in ["DROP DATABASE `Rp Exp`", "DROP USER rp_db@'%'"] {
        run(&pool, sql).await;
    }
    assert_eq!(after, before, "{script}");
}

#[tokio::test]
async fn live_mysql_warns_of_functions_only_when_a_view_calls_one() {
    let Some(s) = server() else { return };
    let pool = pool(&s, &s.user, &s.password).await;
    for sql in [
        "DROP DATABASE IF EXISTS rp_need",
        "CREATE DATABASE rp_need",
        "CREATE TABLE rp_need.t (id int)",
        "CREATE FUNCTION rp_need.one() RETURNS int DETERMINISTIC RETURN 1",
        "CREATE VIEW rp_need.v AS SELECT id FROM rp_need.t",
    ] {
        run(&pool, sql).await;
    }
    let plain = needs(&pool, "rp_need").await.unwrap();
    run(&pool, "CREATE VIEW rp_need.w AS SELECT rp_need.one() AS n").await;
    let calling = needs(&pool, "rp_need").await.unwrap();
    run(&pool, "DROP DATABASE rp_need").await;
    assert_eq!(plain, [(ObjectKind::Views, ObjectKind::Tables)]);
    assert!(
        calling.contains(&(ObjectKind::Views, ObjectKind::Functions)),
        "{calling:?}"
    );
}

#[tokio::test]
async fn live_mysql_show_routine_among_other_privileges_is_seen() {
    let Some(s) = server() else { return };
    let admin = pool(&s, &s.user, &s.password).await;
    for sql in [
        "DROP DATABASE IF EXISTS rp_show",
        "CREATE DATABASE rp_show",
        "DROP USER IF EXISTS rp_shower@'%'",
        "CREATE USER rp_shower@'%' IDENTIFIED BY 'x'",
        "GRANT SELECT ON rp_show.* TO rp_shower@'%'",
        "GRANT SHOW_ROUTINE, BACKUP_ADMIN ON *.* TO rp_shower@'%'",
    ] {
        run(&admin, sql).await;
    }
    let limited = pool(&s, "rp_shower", "x").await;
    let notes = unsupported(&limited, "rp_show").await.unwrap().join("\n");
    limited.close().await;
    for sql in ["DROP DATABASE rp_show", "DROP USER rp_shower@'%'"] {
        run(&admin, sql).await;
    }
    assert!(!notes.contains("routine"), "{notes}");
}

/// `_` and `%` are wildcards in a grant on a database, so a name that was
/// escaped must stay escaped.
#[tokio::test]
async fn live_mysql_a_database_grant_is_not_widened() {
    let Some(s) = server() else { return };
    let pool = pool(&s, &s.user, &s.password).await;
    for sql in [
        "DROP DATABASE IF EXISTS rp_wild",
        "DROP USER IF EXISTS rp_exact@'%', rp_loose@'%'",
        "CREATE DATABASE rp_wild",
        "CREATE USER rp_exact@'%' IDENTIFIED BY 'x', rp_loose@'%' IDENTIFIED BY 'x'",
        "GRANT SELECT ON `rp\\_wild`.* TO rp_exact@'%'",
        "GRANT INSERT ON `rp_wild`.* TO rp_loose@'%'",
    ] {
        run(&pool, sql).await;
    }
    let request = ExportRequest {
        schema: "rp_wild".into(),
        contents: Contents::Structure,
        kinds: [ObjectKind::Grants].into(),
        engine: Default::default(),
    };
    let script = other_grants(&pool, &request).await.unwrap();
    for sql in [
        "DROP DATABASE rp_wild",
        "DROP USER rp_exact@'%', rp_loose@'%'",
    ] {
        run(&pool, sql).await;
    }
    assert!(
        script.contains("GRANT SELECT ON `rp\\_wild`.* TO 'rp_exact'@'%';"),
        "{script}"
    );
    assert!(
        script.contains("GRANT INSERT ON `rp_wild`.* TO 'rp_loose'@'%';"),
        "{script}"
    );
}
