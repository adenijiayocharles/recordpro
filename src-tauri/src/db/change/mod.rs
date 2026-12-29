//! Structure changes: the front end sends structured `Change`s, and the SQL
//! is written here, after checking every name against the real table. Nothing
//! the front end sends as text is ever executed as a statement. The few free
//! text fields (type, default, partial-index condition) are checked to be a
//! single expression first.

use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, MySqlPool, PgPool, SqlitePool};

use super::detail::{ObjectType, TableDetail};
use super::quote::{literal, q, qualified};
use crate::connection::config::Driver;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKey {
    #[default]
    None,
    PrimaryKey,
    Unique,
    Index,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "at", content = "column", rename_all = "snake_case")]
pub enum Position {
    #[default]
    Last,
    First,
    After(String),
}

/// The column a new column points at (a foreign key).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Reference {
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
    pub column: String,
    #[serde(default)]
    pub on_delete: Option<String>,
    #[serde(default)]
    pub on_update: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct AddColumn {
    pub name: String,
    pub data_type: String,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub not_null: bool,
    #[serde(default)]
    pub key: ColumnKey,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub position: Position,
    /// A CHECK expression on the new column.
    #[serde(default)]
    pub check: Option<String>,
    #[serde(default)]
    pub references: Option<Reference>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct AddIndex {
    pub name: String,
    pub columns: Vec<String>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub unique: bool,
    #[serde(default)]
    pub descending: bool,
    /// PostgreSQL only: `Some(true)` = NULLS FIRST, `Some(false)` = NULLS LAST.
    #[serde(default)]
    pub nulls_first: Option<bool>,
    #[serde(default)]
    pub partial: Option<String>,
    #[serde(default)]
    pub concurrently: bool,
    #[serde(default)]
    pub if_not_exists: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    /// Destructive: everything that uses the old name stops working.
    RenameTable {
        to: String,
    },
    /// Destructive: every row is gone.
    TruncateTable,
    /// Destructive: the table (or view) is gone.
    DropTable,
    AddColumn(AddColumn),
    AddIndex(AddIndex),
    /// Destructive: the column and its data are gone.
    DropColumn {
        name: String,
    },
    DropIndex {
        name: String,
    },
    RenameColumn {
        from: String,
        to: String,
    },
    /// Destructive: values may be converted, or fail to convert.
    #[serde(rename = "change_type")]
    SetType {
        name: String,
        data_type: String,
        #[serde(default)]
        using: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Planned {
    pub sql: String,
    /// "ALTER TABLE", "CREATE INDEX" or "COMMENT", for the badge.
    pub label: String,
    /// Index into the list of changes this statement came from.
    pub change: usize,
    /// True for statements PostgreSQL refuses inside a transaction.
    pub no_transaction: bool,
    /// Loses data or cannot be undone by running the opposite change.
    pub destructive: bool,
    /// For a row edit: what the row held when it was loaded.
    #[serde(skip)]
    pub guard: Option<Guard>,
}

/// Read before an UPDATE runs, in the same transaction, to see that nobody has
/// changed the values it replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    pub sql: String,
    /// By column, as the window was given them.
    pub expected: Vec<(String, serde_json::Value)>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct StatementOutcome {
    pub sql: String,
    pub ran: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ApplyReport {
    pub statements: Vec<StatementOutcome>,
    pub committed: bool,
    pub rolled_back: bool,
    pub note: Option<String>,
}

pub(super) fn invalid<T>(msg: impl Into<String>) -> AppResult<T> {
    Err(AppError::Invalid(msg.into()))
}

/// MySQL's own databases are shown, but nothing in them is ever changed.
pub(super) fn check_not_system(driver: Driver, schema: &str) -> AppResult<()> {
    if driver == Driver::Mysql && crate::db::drivers::mysql::is_system(schema) {
        return invalid("This is one of the server's own databases");
    }
    Ok(())
}

pub(super) fn check_name(what: &str, name: &str) -> AppResult<()> {
    if name.trim().is_empty() {
        return invalid(format!("{what} cannot be empty"));
    }
    if name.chars().count() > 128 {
        return invalid(format!("{what} is longer than 128 characters"));
    }
    if name.chars().any(|c| c.is_control()) {
        return invalid(format!("{what} cannot contain control characters"));
    }
    Ok(())
}

/// PostgreSQL cuts a longer name short and only says so in a notice nobody sees.
pub(super) fn check_length(driver: Driver, name: &str) -> AppResult<()> {
    if driver == Driver::Postgres && name.len() > 63 {
        return invalid("PostgreSQL names can be at most 63 bytes long");
    }
    Ok(())
}

/// A type name such as `varchar(255)`, `double precision` or `int[]`.
pub fn check_type(t: &str) -> AppResult<()> {
    let t = t.trim();
    let mut depth = 0i32;
    let ok = !t.is_empty()
        && t.len() <= 64
        && t.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && t.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | '(' | ')' | ',' | '[' | ']' | '.')
        })
        && t.chars().all(|c| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            depth >= 0
        })
        && depth == 0;
    if ok {
        Ok(())
    } else {
        invalid(format!(
            "'{t}' is not a type name. Use letters, digits and a size such as varchar(255)."
        ))
    }
}

/// An SQL fragment (default value, index condition) must be one expression:
/// no `;`, no comment markers and balanced quotes and brackets, so it cannot
/// end the statement it sits in and start another.
pub fn check_fragment(what: &str, s: &str) -> AppResult<()> {
    // Refused even inside quotes: databases disagree on where a string ends.
    if s.contains(';') {
        return invalid(format!("{what} cannot contain ';'"));
    }
    let c: Vec<char> = s.chars().collect();
    let (mut i, mut depth) = (0, 0i32);
    while i < c.len() {
        match c[i] {
            q @ ('\'' | '"' | '`') => {
                i += 1;
                loop {
                    match c.get(i) {
                        None => return invalid(format!("{what} has an unclosed quote")),
                        Some('\\') if q == '\'' => i += 2,
                        Some(&x) if x == q => {
                            if c.get(i + 1) == Some(&q) {
                                i += 2;
                            } else {
                                break;
                            }
                        }
                        Some(_) => i += 1,
                    }
                }
            }
            '-' if c.get(i + 1) == Some(&'-') => {
                return invalid(format!("{what} cannot contain a comment"));
            }
            '/' if c.get(i + 1) == Some(&'*') => {
                return invalid(format!("{what} cannot contain a comment"));
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return invalid(format!("{what} has an unmatched ')'"));
                }
            }
            x if x.is_control() && x != '\t' && x != ' ' => {
                return invalid(format!("{what} cannot contain control characters"));
            }
            _ => {}
        }
        i += 1;
    }
    if depth != 0 {
        return invalid(format!("{what} has an unclosed '('"));
    }
    Ok(())
}

/// Columns and index names the table will have after the changes planned so far.
struct Known {
    driver: Driver,
    columns: Vec<String>,
    indexes: Vec<KnownIndex>,
    has_primary_key: bool,
    /// Tables a foreign key may point at, by `schema.table` (the table itself included).
    refs: RefColumns,
    schema: String,
}

struct KnownIndex {
    name: String,
    columns: Vec<String>,
    primary: bool,
}

/// Columns of the tables that new foreign keys point at, keyed by `schema.table`
/// (`table` alone for SQLite). The command looks them up before planning.
pub type RefColumns = std::collections::HashMap<String, Vec<String>>;

pub fn ref_key(driver: Driver, schema: Option<&str>, default_schema: &str, table: &str) -> String {
    match driver {
        Driver::Sqlite => table.to_string(),
        _ => format!("{}.{table}", schema.unwrap_or(default_schema)),
    }
}

/// The tables the new foreign keys in `changes` point at, as (schema, table).
pub fn referenced_tables(
    driver: Driver,
    schema: &str,
    changes: &[Change],
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for c in changes {
        if let Change::AddColumn(AddColumn {
            references: Some(r),
            ..
        }) = c
        {
            let key = (
                r.schema
                    .clone()
                    .filter(|_| driver != Driver::Sqlite)
                    .unwrap_or_else(|| schema.to_string()),
                r.table.clone(),
            );
            if !out.contains(&key) {
                out.push(key);
            }
        }
    }
    out
}

impl Known {
    fn same(&self, a: &str, b: &str) -> bool {
        if self.driver == Driver::Postgres {
            a == b
        } else {
            a.eq_ignore_ascii_case(b)
        }
    }
    fn has_column(&self, n: &str) -> bool {
        self.columns.iter().any(|c| self.same(c, n))
    }
    fn has_index(&self, n: &str) -> bool {
        self.indexes.iter().any(|i| self.same(&i.name, n))
    }
    fn add_index(&mut self, name: String, columns: Vec<String>) {
        self.indexes.push(KnownIndex {
            name,
            columns,
            primary: false,
        });
    }
}

mod create;
mod plan;
mod run;
#[cfg(test)]
#[path = "../../../tests/unit/db/change/change.rs"]
mod tests;

pub use create::{
    Charset, Encoding, NewTable, NewView, plan_create_schema, plan_create_table, plan_create_view,
    plan_drop_schema,
};
pub use plan::{check_rename_target, plan};
