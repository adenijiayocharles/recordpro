use super::*;

fn header(sql: &str) -> Header {
    check_routine(sql).unwrap_or_else(|e| panic!("{sql}: {e}"))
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
        assert!(check_routine(sql).is_err(), "{sql}");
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
        assert!(check_routine(sql).is_err(), "{sql}");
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
