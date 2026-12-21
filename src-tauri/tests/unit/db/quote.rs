use super::*;

#[test]
fn literals_double_quotes_and_escape_backslashes_per_dialect() {
    assert_eq!(literal(Driver::Sqlite, "it's"), "'it''s'");
    assert_eq!(literal(Driver::Postgres, "a\\b"), "E'a\\\\b'");
    assert_eq!(literal(Driver::Postgres, "plain"), "'plain'");
    assert_eq!(literal(Driver::Mysql, "a\\b"), "'a\\\\b'");
}

#[test]
fn names_are_quoted_and_schemas_are_skipped_for_sqlite() {
    assert_eq!(q(Driver::Mysql, "a`b"), "`a``b`");
    assert_eq!(q(Driver::Sqlite, "a\"b"), "\"a\"\"b\"");
    assert_eq!(qualified(Driver::Sqlite, "main", "t"), "\"t\"");
    assert_eq!(qualified(Driver::Mysql, "s", "t"), "`s`.`t`");
    assert_eq!(
        qualified(Driver::Postgres, "public", "Orders"),
        "public.\"Orders\""
    );
}
