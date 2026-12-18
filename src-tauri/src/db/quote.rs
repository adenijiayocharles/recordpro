//! The one place that decides how a value or a name is written into SQL for
//! each dialect. Everything that builds statements (structure changes, row
//! edits, export, compare, DDL) goes through here, so a quoting fix lands once.

use super::detail::postgres::qi;
use super::{mysql, sqlite};
use crate::connection::config::Driver;

/// A string literal for `driver`. MySQL always treats the backslash as an
/// escape. PostgreSQL only does when `standard_conforming_strings` is off, so
/// a value with a backslash uses the `E''` form, which escapes it either way.
pub(crate) fn literal(driver: Driver, s: &str) -> String {
    let doubled = s.replace('\'', "''");
    match driver {
        Driver::Mysql => format!("'{}'", doubled.replace('\\', "\\\\")),
        Driver::Postgres if s.contains('\\') => format!("E'{}'", doubled.replace('\\', "\\\\")),
        _ => format!("'{doubled}'"),
    }
}

pub(crate) fn q(driver: Driver, name: &str) -> String {
    match driver {
        Driver::Postgres => qi(name),
        Driver::Mysql => mysql::quote_ident(name),
        // Never planned for MongoDB: it has no table detail to plan against.
        Driver::Sqlite | Driver::Mongodb | Driver::Redis => sqlite::quote_ident(name),
    }
}

pub(crate) fn qualified(driver: Driver, schema: &str, table: &str) -> String {
    match driver {
        Driver::Sqlite => q(driver, table),
        _ => format!("{}.{}", q(driver, schema), q(driver, table)),
    }
}

#[cfg(test)]
mod tests {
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
}
