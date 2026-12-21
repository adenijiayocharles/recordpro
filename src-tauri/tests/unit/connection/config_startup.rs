use super::*;

#[test]
fn startup_script_refuses_destructive_words() {
    for sql in [
        "DELETE FROM t",
        "delete from t where a = 1",
        "SET x = 1; DROP TABLE t",
        "truncate t",
        "UPDATE t SET a = 1",
        "ALTER TABLE t ADD c int",
        "GRANT ALL ON t TO u",
        "/*! DROP TABLE t */",
    ] {
        assert!(destructive_startup_word(sql).is_some(), "{sql}");
    }
}

#[test]
fn startup_script_allows_settings_and_quoted_text() {
    for sql in [
        "",
        "SET search_path TO app;",
        "SET application_name = 'update the drop';",
        "SELECT 1 -- delete later",
        "SET @x = \"drop\";",
        "SELECT updated_at FROM t",
    ] {
        assert_eq!(destructive_startup_word(sql), None, "{sql}");
    }
}
