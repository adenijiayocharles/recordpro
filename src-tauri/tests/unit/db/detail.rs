use super::*;
use crate::connection::config::Driver;

#[test]
fn only_a_final_semicolon_is_allowed() {
    for ok in [
        "SELECT 1",
        "SELECT 1;",
        "SELECT 1 ;\n  ",
        "/* c */ SELECT 'a'",
    ] {
        assert!(is_single_statement(ok), "{ok}");
    }
    for sql in [
        "SELECT 1; DROP TABLE t",
        "SELECT 1;SELECT 2;",
        "SELECT 1; -- x\n DELETE FROM t",
        "SELECT ';'",
        // Writes that only one database's quoting rules reveal.
        r"SELECT 'a\'; COMMIT; DELETE FROM t; --'",
        "SELECT 1 # '\n; COMMIT; DELETE FROM t",
        "SELECT 1 /* /* */ ' */ ; COMMIT; DELETE FROM t; --'",
    ] {
        assert!(!is_single_statement(sql), "{sql}");
    }
}

#[test]
fn destructive_statements_are_noticed() {
    for sql in [
        "DROP TABLE t",
        "  drop schema s cascade",
        "TRUNCATE t",
        "DELETE FROM t",
        "update t set a = 1",
        "SELECT 1; DELETE FROM t",
        "-- tidy\nDROP INDEX i",
    ] {
        assert!(destructive_reason(Driver::Postgres, sql).is_some(), "{sql}");
    }
    for sql in [
        "SELECT * FROM t",
        "DELETE FROM t WHERE id = 1",
        "update t set a = 1 where b = 2",
        "INSERT INTO t VALUES (1)",
        "CREATE TABLE t (a int)",
        "ALTER TABLE t ADD COLUMN b int",
        "",
    ] {
        assert_eq!(destructive_reason(Driver::Postgres, sql), None, "{sql}");
    }
}

/// Which of the three dialects would ask about this.
fn asks(sql: &str) -> [bool; 3] {
    [Driver::Postgres, Driver::Mysql, Driver::Sqlite].map(|d| destructive_reason(d, sql).is_some())
}

#[test]
fn a_where_that_the_server_never_reads_does_not_count() {
    for sql in [
        "DELETE FROM t -- where id = 1",
        "DELETE FROM t /* where id = 1 */",
        "UPDATE t SET note = 'where'",
        "UPDATE t SET note = 'it''s where'",
        "UPDATE \"where\" SET a = 1",
        "UPDATE t SET a = (SELECT b FROM u WHERE u.id = 1)",
        "WITH gone AS (DELETE FROM t RETURNING *) SELECT * FROM gone WHERE id = 1",
        "WITH k AS (SELECT 1 FROM u WHERE x) DELETE FROM t",
        "EXPLAIN ANALYZE DELETE FROM t",
        "EXPLAIN (ANALYZE, BUFFERS) UPDATE t SET a = 1",
        "/* tidy */ (DELETE FROM t)",
    ] {
        assert_eq!(asks(sql), [true; 3], "{sql}");
    }
    // Each database's own quoting and comments.
    assert!(asks("UPDATE t SET note = $$ where $$")[0]);
    assert!(asks("UPDATE t SET note = E'\\' where '")[0]);
    assert!(asks("DELETE FROM t /* a /* b */ where */")[0]);
    assert!(asks("DELETE FROM t # where id = 1")[1]);
    assert!(asks("UPDATE t SET note = 'a\\' where '")[1]);
    assert!(asks("/*! DELETE FROM t */")[1]);
    assert!(asks("DELETE FROM `t` -- where")[1]);
    assert!(asks("DELETE FROM [where]")[2]);
    assert!(asks("DO $$ BEGIN DELETE FROM t; END $$")[0]);
}

#[test]
fn words_that_are_not_a_bare_delete_or_update_do_not_ask() {
    for sql in [
        "SELECT * FROM t FOR UPDATE",
        "SELECT * FROM t FOR NO KEY UPDATE",
        "INSERT INTO t VALUES (1) ON CONFLICT (id) DO UPDATE SET a = 2",
        "INSERT INTO t VALUES (1) ON DUPLICATE KEY UPDATE a = 2",
        "CREATE TABLE t (a int REFERENCES u ON DELETE CASCADE ON UPDATE SET NULL)",
        "GRANT SELECT, UPDATE, DELETE ON t TO r",
        "SELECT 'x; DROP TABLE t'",
        "SELECT 1 -- ; DELETE FROM t",
        "EXPLAIN DELETE FROM t",
        "WITH gone AS (DELETE FROM t WHERE id = 1 RETURNING *) SELECT * FROM gone",
        "UPDATE t SET a = (SELECT max(b) FROM u) WHERE id = 1",
        "DELETE FROM t\n-- the old one\nWHERE id = 1",
    ] {
        assert_eq!(asks(sql), [false; 3], "{sql}");
    }
}

#[test]
fn a_read_only_source_runs_only_reads() {
    for ok in [
        "SELECT * FROM t",
        "select 1;",
        "(SELECT 1) UNION (SELECT 2)",
        "VALUES (1)",
        "TABLE t",
        "SHOW TABLES",
        "DESCRIBE t",
        "EXPLAIN SELECT 1",
        "WITH a AS (SELECT 1) SELECT * FROM a",
        "-- note\nSELECT 1",
    ] {
        assert_eq!(read_only_violation(ok), None, "{ok}");
    }
    for bad in [
        // The ways a console can switch writes back on.
        "SET default_transaction_read_only = off",
        "SET SESSION TRANSACTION READ WRITE",
        "BEGIN READ WRITE",
        "START TRANSACTION READ WRITE",
        "SET TRANSACTION READ WRITE",
        "RESET default_transaction_read_only",
        // Writes and things that look like reads.
        "INSERT INTO t VALUES (1)",
        "UPDATE t SET a = 1",
        "DELETE FROM t",
        "DROP TABLE t",
        "TRUNCATE t",
        "CALL p()",
        "COPY t TO '/tmp/x'",
        "SELECT * INTO newt FROM t",
        "SELECT 1 INTO OUTFILE '/tmp/x'",
        "EXPLAIN ANALYZE SELECT 1",
        "EXPLAIN (ANALYZE) DELETE FROM t",
        "EXPLAIN DELETE FROM t",
        "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
        // Comment tricks that the two databases read differently.
        "/*!50000 DROP TABLE t */",
        "/*!50000 SELECT 1 */ ; DROP TABLE t",
        "/* /* */ DROP TABLE t */ SELECT 1",
        "/* hi */ SELECT 1",
        // Functions that reach outside the tables.
        "SELECT set_config('default_transaction_read_only', 'off', false)",
        "SELECT \"set_config\"('x', 'y', false)",
        "SELECT U&\"set\\005fconfig\"('x', 'y', false)",
        "SELECT dblink_exec('host=x', 'DROP TABLE t')",
        "SELECT pg_terminate_backend(1)",
        "SELECT LOAD_FILE('/etc/passwd')",
        "SELECT pg_read_file('/etc/passwd')",
        "SELECT lo_import('/etc/passwd')",
        "SELECT dblink_connect('x')",
        "SELECT query_to_xml('DELETE FROM t', true, false, '')",
        "SELECT pg_create_logical_replication_slot('a', 'b')",
        "SELECT 1; DROP TABLE t",
        "SELECT 1; SET default_transaction_read_only = off",
        "",
    ] {
        assert!(read_only_violation(bad).is_some(), "{bad:?} was allowed");
    }
}

#[test]
fn leading_keyword_skips_comments_and_parens() {
    assert_eq!(leading_keyword("  select 1"), "SELECT");
    assert_eq!(leading_keyword("-- hi\n/* x */ (SELECT 1)"), "SELECT");
    assert_eq!(leading_keyword("delete from t"), "DELETE");
    assert_eq!(leading_keyword(""), "");
}

#[test]
fn analyze_is_only_for_plain_selects() {
    assert!(is_safe_to_analyze("SELECT * FROM t"));
    assert!(is_safe_to_analyze("(select 1);"));
    assert!(is_safe_to_analyze("VALUES (1)"));
    for sql in [
        "UPDATE t SET a = 1",
        "DELETE FROM t",
        "INSERT INTO t VALUES (1)",
        "WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x",
        "SELECT 1; DELETE FROM t",
        "CREATE TABLE x AS SELECT 1",
        "EXPLAIN SELECT 1",
    ] {
        assert!(!is_safe_to_analyze(sql), "{sql}");
    }
}

#[test]
fn only_a_single_plain_read_can_be_paged() {
    assert!(can_page("SELECT * FROM t ORDER BY id;"));
    for sql in [
        "DELETE FROM t RETURNING *",
        "WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x",
        "SELECT 1; DELETE FROM t",
        "UPDATE t SET a = 1",
        // Second statements that only some databases' quoting rules reveal.
        r"SELECT 'a\'; DELETE FROM t; --'",
        "SELECT 1 # '\n; DELETE FROM t",
        "SELECT 1 /* /* */ ' */ ; DELETE FROM t; --'",
    ] {
        assert!(!can_page(sql), "{sql}");
    }
}

fn grant(grantee: &str, privilege: &str, grantable: bool) -> Grant {
    Grant {
        grantee: grantee.into(),
        privilege: privilege.into(),
        grantable,
    }
}

#[test]
fn grants_are_grouped_per_grantee_in_a_fixed_privilege_order() {
    let grants = [
        grant("\"bob\"", "UPDATE", false),
        grant("\"alice\"", "SELECT", false),
        grant("\"bob\"", "SELECT", false),
        grant("\"bob\"", "INSERT", false),
    ];
    assert_eq!(
        grant_statements("TABLE public.orders", &grants),
        [
            "GRANT SELECT ON TABLE public.orders TO \"alice\";",
            "GRANT SELECT, INSERT, UPDATE ON TABLE public.orders TO \"bob\";",
        ]
    );
}

#[test]
fn a_grant_option_gets_its_own_statement() {
    let grants = [
        grant("\"alice\"", "SELECT", true),
        grant("\"alice\"", "INSERT", false),
    ];
    assert_eq!(
        grant_statements("TABLE t", &grants),
        [
            "GRANT INSERT ON TABLE t TO \"alice\";",
            "GRANT SELECT ON TABLE t TO \"alice\" WITH GRANT OPTION;",
        ]
    );
}

#[test]
fn unknown_privileges_follow_the_usual_ones_alphabetically_and_repeats_are_dropped() {
    let grants = [
        grant("'a'@'%'", "CREATE VIEW", false),
        grant("'a'@'%'", "ALTER", false),
        grant("'a'@'%'", "SELECT", false),
        grant("'a'@'%'", "SELECT", false),
    ];
    assert_eq!(
        grant_statements("`db`.`t`", &grants),
        ["GRANT SELECT, ALTER, CREATE VIEW ON `db`.`t` TO 'a'@'%';"]
    );
}

#[test]
fn no_grants_means_no_statements() {
    assert!(grant_statements("TABLE t", &[]).is_empty());
}

#[test]
fn only_plain_user_at_host_grantees_are_written() {
    assert!(is_plain_grantee("'app'@'%'"));
    assert!(is_plain_grantee("'app user'@'10.0.0.%'"));
    assert!(!is_plain_grantee("'x'@'%'; DROP TABLE t; --'@'%'"));
    assert!(!is_plain_grantee("'a\\'@'%'"));
    assert!(!is_plain_grantee("'a'@'h\n'"));
    assert!(!is_plain_grantee("app@localhost"));
    assert!(!is_plain_grantee(""));
}

#[test]
fn every_do_block_asks_because_its_body_is_not_read() {
    for sql in [
        "DO 'BEGIN NULL; DROP TABLE t; END'",
        "DO $$ BEGIN EXECUTE 'DELETE FROM t'; END $$",
        "DO $$ BEGIN EXECUTE 'DR' || 'OP TABLE t'; END $$",
        "DO LANGUAGE plpgsql $$ BEGIN NULL; END $$",
    ] {
        assert!(asks(sql)[0], "{sql}");
    }
}

#[test]
fn a_mysql_conditional_comment_that_the_server_may_skip_is_not_trusted() {
    for sql in [
        "DELETE FROM t /*!99999 WHERE id = 1 */",
        "DELETE FROM t /*M! WHERE id = 1 */",
        "/*!99999 SELECT */ DELETE FROM t",
        "/*!99999 SELECT 1 */ DROP TABLE t",
        "/*!99999 ; SELECT */ DROP TABLE t",
        "/*!00000 DELETE FROM t */ /*!99999 WHERE id = 1 */",
    ] {
        assert!(asks(sql)[1], "{sql}");
    }
    assert!(!asks("/*!40101 SET NAMES utf8mb4 */")[1]);
    assert!(!asks("SELECT /*+ MAX_EXECUTION_TIME(1) */ * FROM t")[1]);
}

#[test]
fn nothing_inside_a_conditional_comment_can_hide_what_follows_it() {
    for sql in [
        "/*!99999 # */ DROP TABLE t",
        "/*!99999 -- */ DELETE FROM t",
        "/*!99999 ' */ DROP TABLE t -- '",
        "/*!99999 /* */ UPDATE t SET a = 1",
    ] {
        assert!(asks(sql)[1], "{sql}");
    }
}

#[test]
fn a_carriage_return_ends_a_postgres_line_comment() {
    assert!(asks("SELECT 1; -- note\rDELETE FROM t")[0]);
}

#[test]
fn a_version_number_stuck_to_a_word_does_not_hide_it() {
    for sql in [
        "/*!50000DROP TABLE t */",
        "/*!50000DELETE FROM t */",
        "/*M!100000TRUNCATE t */",
        "/*!UPDATE t SET a = 1 */",
    ] {
        assert!(asks(sql)[1], "{sql}");
    }
}

#[test]
fn dropping_a_column_and_merge_deletes_ask() {
    for sql in [
        "ALTER TABLE t DROP COLUMN a",
        "ALTER TABLE t DROP a",
        "alter table s.t add b int, drop column if exists a",
        "ALTER TABLE t DROP IF EXISTS a",
        "ALTER TABLE t DROP \"constraint\"",
        "ALTER TABLE t DROP PARTITION p0",
        "MERGE INTO t USING s ON s.id = t.id WHEN MATCHED THEN DELETE",
        "WITH x AS (SELECT 1) MERGE INTO t USING x ON true WHEN MATCHED AND t.a > 1 THEN DELETE",
    ] {
        assert!(destructive_reason(Driver::Postgres, sql).is_some(), "{sql}");
    }
    for sql in [
        "ALTER TABLE t DROP CONSTRAINT c",
        "ALTER TABLE t ALTER COLUMN a DROP DEFAULT",
        "ALTER TABLE t ALTER a DROP NOT NULL",
        "ALTER TABLE t ALTER a DROP IDENTITY IF EXISTS",
        "ALTER TABLE t ALTER a DROP EXPRESSION",
        "ALTER TABLE t DROP INDEX i, DROP FOREIGN KEY f, DROP PRIMARY KEY, DROP KEY k, DROP CHECK c",
        "MERGE INTO t USING s ON s.id = t.id WHEN MATCHED THEN UPDATE SET a = s.a",
        "SELECT CASE WHEN x THEN delete ELSE 1 END FROM t",
    ] {
        assert_eq!(destructive_reason(Driver::Postgres, sql), None, "{sql}");
    }
}

#[test]
fn a_where_that_is_always_true_does_not_count() {
    for sql in [
        "DELETE FROM t WHERE true",
        "DELETE FROM t WHERE 1",
        "delete from t where 1=1",
        "UPDATE t SET a = 1 WHERE (1 = 1)",
        "DELETE FROM t WHERE TRUE RETURNING *",
        "WITH g AS (DELETE FROM t WHERE 1=1) SELECT 1",
    ] {
        assert_eq!(asks(sql), [true; 3], "{sql}");
    }
    for sql in [
        "DELETE FROM t WHERE 1=1 AND id = 2",
        "DELETE FROM t WHERE 1=0",
        "DELETE FROM t WHERE 0",
        "DELETE FROM t WHERE done",
        "DELETE FROM t WHERE true = done",
        "DELETE FROM t WHERE (1=1) AND id = 2",
    ] {
        assert_eq!(asks(sql), [false; 3], "{sql}");
    }
}

#[test]
fn a_bare_carriage_return_cannot_hide_the_statement_behind_a_comment() {
    // PostgreSQL ends a `--` comment at a carriage return; reading on to the
    // next line would take the wrong first word.
    for sql in [
        "--\rCOPY (SELECT 1) TO PROGRAM 'true --\nSELECT 1'",
        "SELECT 1 --\rx",
        "--\rDELETE FROM t",
    ] {
        assert!(read_only_violation(sql).is_some(), "{sql:?}");
    }
    assert_eq!(read_only_violation("-- note\r\nSELECT 1\r\n"), None);
}

#[test]
fn functions_that_run_text_as_sql_are_refused() {
    for sql in [
        "SELECT * FROM ts_stat('select ' || 'to_tsvector(1)')",
        "SELECT ts_rewrite('a'::tsquery, 'select 1')",
    ] {
        assert!(read_only_violation(sql).is_some(), "{sql}");
    }
}

#[test]
fn functions_that_hold_server_resources_are_refused() {
    for sql in [
        "SELECT pg_copy_logical_replication_slot('a', 'b')",
        "SELECT pg_backup_start('x')",
        "SELECT pg_stat_reset()",
    ] {
        assert!(read_only_violation(sql).is_some(), "{sql}");
    }
}
