use super::*;

fn header(sql: &str) -> Header {
    check_routine(sql, "").unwrap_or_else(|e| panic!("{sql}: {e}"))
}

#[test]
fn accepts_a_body_with_semicolons() {
    for sql in [
        "CREATE PROCEDURE p() BEGIN SELECT 1; SELECT ';END;'; END",
        "CREATE PROCEDURE p() BEGIN SELECT 1; -- END; DROP\n END;\n",
        "create procedure p() begin select 1; end ;; ",
    ] {
        let h = header(sql);
        assert_eq!((h.name.as_str(), h.kind), ("p", RoutineKind::Procedure));
        assert_eq!(h.schema, None);
    }
}

#[test]
fn accepts_nested_blocks() {
    header(
        "CREATE PROCEDURE p() BEGIN \
         IF 1 THEN SELECT IF(1,2,3); END IF; \
         CASE WHEN 1 THEN SELECT 1; END CASE; \
         lbl: LOOP LEAVE lbl; END LOOP lbl; \
         WHILE 0 DO SELECT REPEAT('a', 2); END WHILE; \
         REPEAT SELECT 1; UNTIL 1 END REPEAT; \
         BEGIN SELECT CASE WHEN 1 THEN 2 END; END; \
         END",
    );
}

#[test]
fn accepts_what_show_create_writes() {
    let h = header(
        "CREATE DEFINER=`a b`@`%` FUNCTION `we``ird`(x INT) RETURNS int\n    DETERMINISTIC\nRETURN x + 1",
    );
    assert_eq!((h.name.as_str(), h.kind), ("we`ird", RoutineKind::Function));
    let h = header("CREATE DEFINER = CURRENT_USER() PROCEDURE `my db`.`do it`() SELECT 1");
    assert_eq!(h.schema.as_deref(), Some("my db"));
    assert_eq!(h.name, "do it");
}

#[test]
fn refuses_text_after_the_routine() {
    for sql in [
        "CREATE PROCEDURE p() BEGIN SELECT 1; END; DROP TABLE t",
        "CREATE PROCEDURE p() SELECT 1; SELECT 2",
        "CREATE PROCEDURE p() BEGIN END # c\n; DELETE FROM t",
        "CREATE PROCEDURE p() BEGIN END; BEGIN DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN SELECT end FROM t; DROP TABLE t; END",
    ] {
        assert!(check_routine(sql, "").is_err(), "{sql}");
    }
}

#[test]
fn refuses_other_statements() {
    for sql in [
        "",
        "DROP TABLE t",
        "CREATE TABLE t(a int)",
        "CREATE VIEW v AS SELECT 1",
        "CREATE OR REPLACE PROCEDURE p() SELECT 1",
        "CREATE PROCEDURE IF NOT EXISTS p() SELECT 1",
        "CREATE PROCEDURE p SELECT 1",
        "CREATE PROCEDURE p() /*!50000 SELECT 1 */",
        "CREATE PROCEDURE p() /*M! SELECT 1 */ SELECT 1",
        "CREATE PROCEDURE p() BEGIN SELECT 1;",
        "CREATE PROCEDURE p() END",
    ] {
        assert!(check_routine(sql, "").is_err(), "{sql}");
    }
}

#[test]
fn renames_and_adds_or_replace() {
    let sql = "-- hi\nCREATE DEFINER=`u`@`h` PROCEDURE `d`.`p`() SELECT 'p'";
    let h = header(sql);
    assert_eq!(
        with_name(sql, &h, "rp`x"),
        "-- hi\nCREATE DEFINER=`u`@`h` PROCEDURE `d`.`rp``x`() SELECT 'p'"
    );
    assert_eq!(
        or_replace(sql, &h),
        "-- hi\nCREATE OR REPLACE DEFINER=`u`@`h` PROCEDURE `d`.`p`() SELECT 'p'"
    );
}

#[test]
fn words_used_as_names_cannot_hide_a_second_statement() {
    for sql in [
        "CREATE PROCEDURE p() BEGIN SELECT 1 AS begin; END; DROP TABLE t; SELECT 1 AS end",
        "CREATE PROCEDURE p() SELECT 1 AS begin; DROP TABLE t; END",
        "CREATE PROCEDURE p() SELECT begin FROM x; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN DO begin; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN SET @begin = 1; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN SELECT t.begin FROM t; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN SELECT CASE WHEN 1 THEN begin END; END; DROP TABLE t; END",
        "CREATE FUNCTION f() RETURNS int RETURN 1; DROP TABLE t",
    ] {
        assert!(check_routine(sql, "").is_err(), "{sql}");
    }
}

#[test]
fn quoting_is_read_as_the_sql_mode_says() {
    // With backslashes as ordinary characters the string ends at the second quote.
    let hidden = r"CREATE PROCEDURE p() BEGIN SELECT 'a\'; END; DROP TABLE t; SELECT '1'; END";
    assert!(check_routine(hidden, "NO_BACKSLASH_ESCAPES").is_err());
    let hidden =
        r#"CREATE PROCEDURE p() BEGIN SELECT 1 AS "a\"; END; DROP TABLE t; SELECT 1 AS "b"; END"#;
    assert!(check_routine(hidden, "STRICT_TRANS_TABLES,ANSI_QUOTES").is_err());
    check_routine(r"CREATE PROCEDURE p() SELECT 'it\'s; fine'", "").unwrap();
    assert!(check_routine("CREATE PROCEDURE p() SELECT 'open", "").is_err());
    assert!(check_routine("CREATE PROCEDURE p() SELECT 1", "ORACLE").is_err());
}

#[test]
fn only_a_host_name_is_read_as_a_host() {
    header("CREATE DEFINER=root@localhost PROCEDURE p() SELECT 1");
    header("CREATE DEFINER = app@10.0.%.my-host PROCEDURE p() SELECT 1");
    assert!(
        check_routine(
            "CREATE DEFINER=a@x;DROP/**/TABLE/**/t PROCEDURE p() SELECT 1",
            ""
        )
        .is_err()
    );
}

#[test]
fn accepts_handlers_labels_and_characteristics() {
    header(
        "CREATE PROCEDURE p() COMMENT 'begin; end' SQL SECURITY INVOKER READS SQL DATA main: BEGIN \
         DECLARE done INT DEFAULT 0; \
         DECLARE EXIT HANDLER FOR SQLEXCEPTION BEGIN ROLLBACK; END; \
         DECLARE CONTINUE HANDLER FOR NOT FOUND, SQLSTATE '42000' BEGIN SET done = 1; END; \
         IF done THEN BEGIN END; ELSE BEGIN SELECT 1; END; END IF; \
         inner_block: BEGIN LEAVE inner_block; END inner_block; \
         END main;",
    );
    header(
        "CREATE FUNCTION f(a varchar(10)) RETURNS varchar(10) CHARSET utf8mb4 COLLATE utf8mb4_bin\n    NOT DETERMINISTIC NO SQL\nBEGIN RETURN a; END",
    );
}

#[test]
fn only_a_real_handler_declaration_opens_a_block_after_it() {
    for sql in [
        "CREATE PROCEDURE p() BEGIN SELECT handler begin END; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN SELECT `a` AS handler, x begin END; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN DECLARE EXIT HANDLER FOR SQLEXCEPTION SELECT begin END; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN DECLARE EXIT HANDLER FOR begin END; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN SELECT handler FROM t GROUP BY begin WITH ROLLUP; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN DECLARE EXIT HANDLER FOR SQLEXCEPTION SELECT a FROM t GROUP BY begin WITH ROLLUP; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN END --\u{7f}x\n; DROP TABLE t",
        "CREATE PROCEDURE p() BEGIN SELECT 1 AS a\u{a0}begin; END; DROP TABLE t; SELECT 1 AS a\u{a0}end",
    ] {
        assert!(check_routine(sql, "").is_err(), "{sql}");
    }
    header(
        "CREATE PROCEDURE p() BEGIN \
         DECLARE EXIT HANDLER FOR 1062, SQLSTATE VALUE '23000', `my cond`, SQLWARNING BEGIN END; \
         DECLARE UNDO HANDLER FOR NOT FOUND BEGIN SELECT 1; END; END",
    );
}

#[test]
fn a_block_opens_only_after_a_statement_that_takes_one() {
    for sql in [
        "CREATE PROCEDURE p() BEGIN DO begin start; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN DO begin truncate; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN SELECT CASE WHEN 1 THEN begin start END; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN IF CASE WHEN 1 THEN begin start END THEN SELECT 1; END IF; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN SELECT CASE WHEN 1 THEN 2 ELSE begin start END; END; DROP TABLE t; END",
        "CREATE PROCEDURE p() BEGIN SELECT loop begin start; END; DROP TABLE t; END",
    ] {
        assert!(check_routine(sql, "").is_err(), "{sql}");
    }
    header(
        "CREATE PROCEDURE p(x INT) BEGIN \
         IF x THEN BEGIN SELECT 1; END; ELSEIF x > 1 THEN BEGIN END; ELSE BEGIN END; END IF; \
         CASE x WHEN 1 THEN BEGIN END; WHEN 2 THEN IF x THEN BEGIN END; END IF; ELSE BEGIN END; END CASE; \
         WHILE x > 0 DO BEGIN SET x = x - 1; END; END WHILE; \
         a: LOOP BEGIN LEAVE a; END; END LOOP; \
         REPEAT BEGIN END; UNTIL 1 END REPEAT; \
         BEGIN WHILE 0 DO BEGIN BEGIN END; END; END WHILE; END; \
         DECLARE CONTINUE HANDLER FOR SQLEXCEPTION IF x THEN BEGIN END; END IF; \
         END",
    );
}
