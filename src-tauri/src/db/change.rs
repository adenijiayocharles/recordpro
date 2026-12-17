//! Structure changes: the front end sends structured `Change`s, and the SQL
//! is written here, after checking every name against the real table. Nothing
//! the front end sends as text is ever executed as a statement. The few free
//! text fields (type, default, partial-index condition) are checked to be a
//! single expression first.

use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, MySqlPool, PgPool, SqlitePool};

use super::detail::TableDetail;
use super::detail::postgres::qi;
use super::{mysql, sqlite};
use crate::config::Driver;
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

/// A type name such as `varchar(255)`, `double precision` or `int[]`.
pub fn check_type(t: &str) -> AppResult<()> {
    let t = t.trim();
    let mut depth = 0i32;
    let ok = !t.is_empty()
        && t.len() <= 64
        && t.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && t.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | '(' | ')' | ',' | '[' | ']')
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

fn plan_column(
    driver: Driver,
    qt: &str,
    table: &str,
    c: &AddColumn,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    check_name("Column name", &c.name)?;
    check_type(&c.data_type)?;
    let default = c
        .default
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());
    if let Some(d) = default {
        check_fragment("The default value", d)?;
    }
    if known.has_column(&c.name) {
        return invalid(format!("{table} already has a column named {}", c.name));
    }
    if c.key == ColumnKey::PrimaryKey && known.has_primary_key {
        return invalid(format!("{table} already has a primary key"));
    }
    let check = c.check.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(e) = check {
        check_fragment("The CHECK expression", e)?;
    }
    let fk = c
        .references
        .as_ref()
        .map(|r| fk_clause(driver, r, known))
        .transpose()?;
    let comment = c.comment.as_deref().filter(|s| !s.is_empty());
    if comment.is_some_and(|s| s.chars().any(|ch| ch == '\0')) {
        return invalid("The comment cannot contain a NUL character");
    }
    let name = q(driver, &c.name);
    let ty = c.data_type.trim();
    let step = |sql: String, label: &str, no_tx: bool| Planned {
        sql,
        label: label.into(),
        change: idx,
        no_transaction: no_tx,
        destructive: false,
    };
    let mut out = Vec::new();

    match driver {
        Driver::Mongodb | Driver::Redis => return Err(super::not_sql()),
        Driver::Postgres => {
            if c.position != Position::Last {
                return invalid("PostgreSQL adds new columns at the end of the table");
            }
            let mut sql = format!("ALTER TABLE {qt} ADD COLUMN {name} {ty}");
            if let Some(d) = default {
                sql.push_str(&format!(" DEFAULT {d}"));
            }
            if c.not_null {
                sql.push_str(" NOT NULL");
            }
            match c.key {
                ColumnKey::PrimaryKey => sql.push_str(" PRIMARY KEY"),
                ColumnKey::Unique => sql.push_str(" UNIQUE"),
                _ => {}
            }
            if let Some(e) = check {
                sql.push_str(&format!(" CHECK ({e})"));
            }
            if let Some(f) = &fk {
                sql.push_str(&format!(" {f}"));
            }
            out.push(step(sql, "ALTER TABLE", false));
            if let Some(text) = comment {
                out.push(step(
                    format!("COMMENT ON COLUMN {qt}.{name} IS {}", literal(driver, text)),
                    "COMMENT",
                    false,
                ));
            }
        }
        Driver::Mysql => {
            let mut sql = format!("ALTER TABLE {qt} ADD COLUMN {name} {ty}");
            if c.not_null {
                sql.push_str(" NOT NULL");
            }
            if let Some(d) = default {
                sql.push_str(&format!(" DEFAULT {d}"));
            }
            if let Some(text) = comment {
                sql.push_str(&format!(" COMMENT {}", literal(driver, text)));
            }
            if let Some(e) = check {
                sql.push_str(&format!(" CHECK ({e})"));
            }
            match &c.position {
                Position::Last => {}
                Position::First => sql.push_str(" FIRST"),
                Position::After(col) => {
                    if !known.has_column(col) {
                        return invalid(format!("There is no column {col} to place it after"));
                    }
                    sql.push_str(&format!(" AFTER {}", q(driver, col)));
                }
            }
            match c.key {
                ColumnKey::PrimaryKey => sql.push_str(&format!(", ADD PRIMARY KEY ({name})")),
                ColumnKey::Unique => sql.push_str(&format!(", ADD UNIQUE KEY ({name})")),
                ColumnKey::Index => sql.push_str(&format!(", ADD INDEX ({name})")),
                ColumnKey::None => {}
            }
            // MySQL ignores REFERENCES written inside a column definition, so it is a separate clause.
            if let Some(f) = &fk {
                sql.push_str(&format!(", ADD FOREIGN KEY ({name}) {f}"));
            }
            out.push(step(sql, "ALTER TABLE", false));
        }
        Driver::Sqlite => {
            if c.position != Position::Last {
                return invalid("SQLite adds new columns at the end of the table");
            }
            if comment.is_some() {
                return invalid("SQLite has no column comments");
            }
            if c.key == ColumnKey::PrimaryKey {
                return invalid("SQLite cannot add a primary key column to an existing table");
            }
            if c.not_null && default.is_none_or(|d| d.eq_ignore_ascii_case("null")) {
                return invalid(
                    "SQLite only adds a NOT NULL column when it has a default that is not NULL",
                );
            }
            let mut sql = format!("ALTER TABLE {qt} ADD COLUMN {name} {ty}");
            if c.not_null {
                sql.push_str(" NOT NULL");
            }
            if let Some(d) = default {
                sql.push_str(&format!(" DEFAULT {d}"));
            }
            if let Some(e) = check {
                sql.push_str(&format!(" CHECK ({e})"));
            }
            if let Some(f) = &fk {
                sql.push_str(&format!(" {f}"));
            }
            out.push(step(sql, "ALTER TABLE", false));
        }
    }

    // Keys the dialect cannot write inside ADD COLUMN become an index of their own.
    let separate = match (driver, c.key) {
        (Driver::Postgres, ColumnKey::Index) => Some(("idx", false)),
        (Driver::Sqlite, ColumnKey::Index) => Some(("idx", false)),
        (Driver::Sqlite, ColumnKey::Unique) => Some(("key", true)),
        _ => None,
    };
    if let Some((suffix, unique)) = separate {
        let ix = format!("{table}_{}_{suffix}", c.name);
        if known.has_index(&ix) {
            return invalid(format!("An index named {ix} already exists"));
        }
        let sql = format!(
            "CREATE {}INDEX {} ON {qt} ({name})",
            if unique { "UNIQUE " } else { "" },
            q(driver, &ix)
        );
        out.push(step(sql, "CREATE INDEX", false));
        known.add_index(ix, vec![c.name.clone()]);
    }

    known.columns.push(c.name.clone());
    if c.key == ColumnKey::PrimaryKey {
        known.has_primary_key = true;
    }
    Ok(out)
}

const ACTIONS: [&str; 5] = [
    "NO ACTION",
    "RESTRICT",
    "CASCADE",
    "SET NULL",
    "SET DEFAULT",
];

/// `REFERENCES schema.table (column) ON DELETE ...`, after checking the target exists.
fn fk_clause(driver: Driver, r: &Reference, known: &Known) -> AppResult<String> {
    check_name("Referenced table", &r.table)?;
    let schema = r.schema.as_deref().filter(|_| driver != Driver::Sqlite);
    let key = ref_key(driver, schema, &known.schema, &r.table);
    let Some(columns) = known.refs.get(&key) else {
        return invalid(format!("There is no table {} to point at", r.table));
    };
    if !columns.iter().any(|c| known.same(c, &r.column)) {
        return invalid(format!("{} has no column {}", r.table, r.column));
    }
    let target = qualified(driver, schema.unwrap_or(&known.schema), &r.table);
    let mut out = format!("REFERENCES {target} ({})", q(driver, &r.column));
    for (label, value) in [("ON DELETE", &r.on_delete), ("ON UPDATE", &r.on_update)] {
        if let Some(v) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            let v = v.to_ascii_uppercase();
            if !ACTIONS.contains(&v.as_str()) {
                return invalid(format!("{v} is not a foreign key action"));
            }
            if v == "NO ACTION" {
                continue; // the default
            }
            out.push_str(&format!(" {label} {v}"));
        }
    }
    Ok(out)
}

fn destructive(idx: usize, label: &str, sql: String) -> Vec<Planned> {
    vec![Planned {
        sql,
        label: label.into(),
        change: idx,
        no_transaction: false,
        destructive: true,
    }]
}

fn plan_drop_column(
    driver: Driver,
    qt: &str,
    name: &str,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    if !known.has_column(name) {
        return invalid(format!("There is no column {name} to drop"));
    }
    if let Some(ix) = known
        .indexes
        .iter()
        .find(|i| i.columns.iter().any(|c| known.same(c, name)))
    {
        return invalid(format!(
            "Index {} uses column {name}. Drop the index first.",
            ix.name
        ));
    }
    let keep: Vec<String> = known
        .columns
        .iter()
        .filter(|c| !known.same(c, name))
        .cloned()
        .collect();
    if keep.is_empty() {
        return invalid("A table needs at least one column");
    }
    known.columns = keep;
    Ok(destructive(
        idx,
        "ALTER TABLE",
        format!("ALTER TABLE {qt} DROP COLUMN {}", q(driver, name)),
    ))
}

fn plan_drop_index(
    driver: Driver,
    schema: &str,
    qt: &str,
    name: &str,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    let Some(pos) = known.indexes.iter().position(|i| known.same(&i.name, name)) else {
        return invalid(format!("There is no index {name} to drop"));
    };
    if known.indexes[pos].primary {
        return invalid("The primary key cannot be dropped here");
    }
    known.indexes.remove(pos);
    let sql = match driver {
        Driver::Postgres => format!("DROP INDEX {}.{}", q(driver, schema), q(driver, name)),
        Driver::Mysql => format!("DROP INDEX {} ON {qt}", q(driver, name)),
        Driver::Sqlite => format!("DROP INDEX {}", q(driver, name)),
        Driver::Mongodb | Driver::Redis => return Err(super::not_sql()),
    };
    Ok(destructive(idx, "DROP INDEX", sql))
}

fn plan_rename(
    driver: Driver,
    qt: &str,
    from: &str,
    to: &str,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    check_name("New column name", to)?;
    if !known.has_column(from) {
        return invalid(format!("There is no column {from} to rename"));
    }
    if known.has_column(to) && !known.same(from, to) {
        return invalid(format!("There is already a column named {to}"));
    }
    if from == to {
        return invalid("The new name is the same as the old one");
    }
    let same = |a: &String| known.same(a, from);
    let renamed: Vec<String> = known
        .columns
        .iter()
        .map(|c| if same(c) { to.to_string() } else { c.clone() })
        .collect();
    let indexes: Vec<Vec<String>> = known
        .indexes
        .iter()
        .map(|i| {
            i.columns
                .iter()
                .map(|c| if same(c) { to.to_string() } else { c.clone() })
                .collect()
        })
        .collect();
    known.columns = renamed;
    for (i, cols) in known.indexes.iter_mut().zip(indexes) {
        i.columns = cols;
    }
    Ok(vec![Planned {
        sql: format!(
            "ALTER TABLE {qt} RENAME COLUMN {} TO {}",
            q(driver, from),
            q(driver, to)
        ),
        label: "ALTER TABLE".into(),
        change: idx,
        no_transaction: false,
        // Queries and code that use the old name stop working, so it is confirmed too.
        destructive: true,
    }])
}

fn plan_type(
    driver: Driver,
    qt: &str,
    name: &str,
    ty: &str,
    using: Option<&str>,
    known: &Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    if driver != Driver::Postgres {
        return invalid(
            "Changing a column's type is only available for PostgreSQL. MySQL would need the whole column definition restated, and SQLite cannot do it.",
        );
    }
    check_type(ty)?;
    if !known.has_column(name) {
        return invalid(format!("There is no column {name} to change"));
    }
    let using = using.map(str::trim).filter(|u| !u.is_empty());
    if let Some(u) = using {
        check_fragment("The USING expression", u)?;
    }
    let mut sql = format!(
        "ALTER TABLE {qt} ALTER COLUMN {} TYPE {}",
        q(driver, name),
        ty.trim()
    );
    if let Some(u) = using {
        sql.push_str(&format!(" USING {u}"));
    }
    Ok(destructive(idx, "ALTER TABLE", sql))
}

fn plan_index(
    driver: Driver,
    qt: &str,
    ix: &AddIndex,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    check_name("Index name", &ix.name)?;
    if ix.columns.is_empty() {
        return invalid("Pick at least one column for the index");
    }
    if known.has_index(&ix.name) {
        return invalid(format!("An index named {} already exists", ix.name));
    }
    let mut cols = Vec::new();
    for (n, col) in ix.columns.iter().enumerate() {
        if ix.columns[..n].iter().any(|c| known.same(c, col)) {
            return invalid(format!("Column {col} is listed twice"));
        }
        if !known.has_column(col) {
            return invalid(format!("There is no column {col} in this table"));
        }
        let mut part = q(driver, col);
        if ix.descending {
            part.push_str(" DESC");
        }
        if driver == Driver::Postgres {
            // The defaults are NULLS LAST for ascending and NULLS FIRST for descending.
            if let Some(first) = ix.nulls_first
                && first != ix.descending
            {
                part.push_str(if first { " NULLS FIRST" } else { " NULLS LAST" });
            }
        }
        cols.push(part);
    }
    let partial = ix
        .partial
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(p) = partial {
        check_fragment("The index condition", p)?;
    }
    let method = ix
        .method
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_ascii_lowercase);
    let name = q(driver, &ix.name);
    let unique = if ix.unique { "UNIQUE " } else { "" };

    let (sql, no_tx) = match driver {
        Driver::Mongodb | Driver::Redis => return Err(super::not_sql()),
        Driver::Postgres => {
            if let Some(m) = &method
                && !["btree", "hash", "gin", "gist", "brin", "spgist"].contains(&m.as_str())
            {
                return invalid(format!("{m} is not a PostgreSQL index method"));
            }
            let mut s = format!("CREATE {unique}INDEX ");
            if ix.concurrently {
                s.push_str("CONCURRENTLY ");
            }
            if ix.if_not_exists {
                s.push_str("IF NOT EXISTS ");
            }
            s.push_str(&format!("{name} ON {qt}"));
            if let Some(m) = &method {
                s.push_str(&format!(" USING {m}"));
            }
            s.push_str(&format!(" ({})", cols.join(", ")));
            if let Some(p) = partial {
                s.push_str(&format!(" WHERE {p}"));
            }
            (s, ix.concurrently)
        }
        Driver::Mysql => {
            if partial.is_some() {
                return invalid("MySQL does not support partial indexes");
            }
            if ix.concurrently || ix.if_not_exists {
                return invalid("MySQL does not support CONCURRENTLY or IF NOT EXISTS on indexes");
            }
            let mut s = format!("CREATE {unique}INDEX {name} ON {qt} ({})", cols.join(", "));
            if let Some(m) = &method {
                if !["btree", "hash"].contains(&m.as_str()) {
                    return invalid(format!("{m} is not a MySQL index method"));
                }
                s.push_str(&format!(" USING {}", m.to_ascii_uppercase()));
            }
            (s, false)
        }
        Driver::Sqlite => {
            if ix.concurrently {
                return invalid("SQLite does not support CONCURRENTLY");
            }
            if method.as_deref().is_some_and(|m| m != "btree") {
                return invalid("SQLite only has btree indexes");
            }
            let mut s = format!("CREATE {unique}INDEX ");
            if ix.if_not_exists {
                s.push_str("IF NOT EXISTS ");
            }
            s.push_str(&format!("{name} ON {qt} ({})", cols.join(", ")));
            if let Some(p) = partial {
                s.push_str(&format!(" WHERE {p}"));
            }
            (s, false)
        }
    };
    known.add_index(ix.name.clone(), ix.columns.clone());
    Ok(vec![Planned {
        sql,
        label: "CREATE INDEX".into(),
        change: idx,
        no_transaction: no_tx,
        destructive: false,
    }])
}

/// The statements for `changes`, in order. Each change is checked against the
/// table as it stands plus the changes before it, so an index may use a column
/// added just above it.
pub fn plan(
    driver: Driver,
    schema: &str,
    table: &str,
    existing: &TableDetail,
    changes: &[Change],
    refs: &RefColumns,
) -> AppResult<Vec<Planned>> {
    let mut refs = refs.clone();
    refs.insert(
        ref_key(driver, Some(schema), schema, table),
        existing.columns.iter().map(|c| c.name.clone()).collect(),
    );
    if existing.kind == super::TableKind::View {
        return invalid("Views cannot be changed here");
    }
    let mut known = Known {
        driver,
        columns: existing.columns.iter().map(|c| c.name.clone()).collect(),
        indexes: existing
            .indexes
            .iter()
            .map(|i| KnownIndex {
                name: i.name.clone(),
                columns: i.columns.clone(),
                primary: i.primary,
            })
            .collect(),
        refs,
        schema: schema.to_string(),
        has_primary_key: existing.indexes.iter().any(|i| i.primary)
            || existing
                .columns
                .iter()
                .any(|c| c.keys.iter().any(|k| k == "PK")),
    };
    let qt = qualified(driver, schema, table);
    let mut out = Vec::new();
    for (i, change) in changes.iter().enumerate() {
        let steps = match change {
            Change::AddColumn(c) => plan_column(driver, &qt, table, c, &mut known, i),
            Change::AddIndex(ix) => plan_index(driver, &qt, ix, &mut known, i),
            Change::DropColumn { name } => plan_drop_column(driver, &qt, name, &mut known, i),
            Change::DropIndex { name } => plan_drop_index(driver, schema, &qt, name, &mut known, i),
            Change::RenameColumn { from, to } => plan_rename(driver, &qt, from, to, &mut known, i),
            Change::SetType {
                name,
                data_type,
                using,
            } => plan_type(driver, &qt, name, data_type, using.as_deref(), &known, i),
        }
        .map_err(|e| AppError::Invalid(format!("Change {}: {e}", i + 1)))?;
        out.extend(steps);
    }
    Ok(out)
}

// ---- running them ----

fn outcomes(planned: &[Planned]) -> Vec<StatementOutcome> {
    planned
        .iter()
        .map(|p| StatementOutcome {
            sql: p.sql.clone(),
            ran: false,
            error: None,
        })
        .collect()
}

macro_rules! run_on {
    ($pool:expr, $planned:expr, $one_tx:expr, $begin:expr, $mysql:expr) => {{
        let planned: &[Planned] = $planned;
        let mut report = ApplyReport {
            statements: outcomes(planned),
            committed: false,
            rolled_back: false,
            note: None,
        };
        let mut conn = $pool.acquire().await?;
        if $one_tx {
            sqlx::raw_sql($begin).execute(&mut *conn).await?;
        }
        let mut failed = false;
        for (i, p) in planned.iter().enumerate() {
            match sqlx::raw_sql(AssertSqlSafe(p.sql.clone()))
                .execute(&mut *conn)
                .await
            {
                Ok(done) => {
                    match super::edit::row_count_problem(&p.label, done.rows_affected(), $mysql) {
                        None => report.statements[i].ran = true,
                        Some(problem) => {
                            report.statements[i].error = Some(problem);
                            failed = true;
                            break;
                        }
                    }
                }
                Err(e) => {
                    report.statements[i].error = Some(e.to_string());
                    failed = true;
                    break;
                }
            }
        }
        if $one_tx {
            if failed {
                let _ = sqlx::raw_sql("ROLLBACK").execute(&mut *conn).await;
                report.rolled_back = true;
                for s in &mut report.statements {
                    s.ran = false;
                }
            } else {
                sqlx::raw_sql("COMMIT").execute(&mut *conn).await?;
                report.committed = true;
            }
        } else {
            report.committed = !failed;
        }
        report
    }};
}

pub async fn apply_pg(pool: &PgPool, planned: &[Planned], one_tx: bool) -> AppResult<ApplyReport> {
    if one_tx && planned.iter().any(|p| p.no_transaction) {
        return invalid(
            "CREATE INDEX CONCURRENTLY cannot run inside a transaction. Turn off \"Run as one transaction\" or drop CONCURRENTLY.",
        );
    }
    Ok(run_on!(pool, planned, one_tx, "BEGIN", false))
}

pub async fn apply_sqlite(
    pool: &SqlitePool,
    planned: &[Planned],
    one_tx: bool,
) -> AppResult<ApplyReport> {
    Ok(run_on!(pool, planned, one_tx, "BEGIN", false))
}

/// MySQL commits every ALTER and CREATE INDEX as it runs, so a transaction
/// would not undo those: they run one by one and the report says so. Row edits
/// (InnoDB) do run in a transaction when asked.
pub async fn apply_mysql(
    pool: &MySqlPool,
    planned: &[Planned],
    one_tx: bool,
) -> AppResult<ApplyReport> {
    let only_rows = planned
        .iter()
        .all(|p| matches!(p.label.as_str(), "UPDATE" | "INSERT" | "DELETE"));
    let mut report = run_on!(
        pool,
        planned,
        one_tx && only_rows,
        "START TRANSACTION",
        true
    );
    if one_tx && !only_rows && planned.len() > 1 {
        report.note = Some("MySQL commits each statement on its own, so statements that ran before a failure stay applied.".into());
    }
    Ok(report)
}

impl super::Db {
    pub async fn apply_planned(&self, planned: &[Planned], one_tx: bool) -> AppResult<ApplyReport> {
        match self {
            super::Db::Sqlite(p) => apply_sqlite(p, planned, one_tx).await,
            super::Db::Postgres(p) => apply_pg(p, planned, one_tx).await,
            super::Db::MySql(p) => apply_mysql(p, planned, one_tx).await,
            super::Db::Mongo(_) | super::Db::Redis(_) => Err(super::not_sql()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TableKind;
    use crate::db::detail::{ColumnDetail, IndexDetail, TableStats};

    fn detail() -> TableDetail {
        let col = |n: &str, keys: &[&str]| ColumnDetail {
            name: n.into(),
            data_type: "text".into(),
            keys: keys.iter().map(|k| k.to_string()).collect(),
            ..Default::default()
        };
        TableDetail {
            schema: "public".into(),
            name: "customers".into(),
            kind: TableKind::Table,
            columns: vec![col("id", &["PK"]), col("name", &[]), col("plan", &[])],
            indexes: vec![IndexDetail {
                name: "customers_pkey".into(),
                columns: vec!["id".into()],
                method: "btree".into(),
                unique: true,
                primary: true,
                size_bytes: None,
            }],
            foreign_keys: vec![],
            referenced_by: vec![],
            checks: vec![],
            stats: TableStats::default(),
        }
    }

    fn col(name: &str, ty: &str) -> AddColumn {
        AddColumn {
            name: name.into(),
            data_type: ty.into(),
            default: None,
            not_null: false,
            key: ColumnKey::None,
            comment: None,
            position: Position::Last,
            check: None,
            references: None,
        }
    }
    fn index(name: &str, cols: &[&str]) -> AddIndex {
        AddIndex {
            name: name.into(),
            columns: cols.iter().map(|c| c.to_string()).collect(),
            method: None,
            unique: false,
            descending: false,
            nulls_first: None,
            partial: None,
            concurrently: false,
            if_not_exists: false,
        }
    }
    fn sql(driver: Driver, changes: Vec<Change>) -> Vec<String> {
        plan(
            driver,
            "public",
            "customers",
            &detail(),
            &changes,
            &RefColumns::new(),
        )
        .unwrap()
        .into_iter()
        .map(|p| p.sql)
        .collect()
    }
    fn err(driver: Driver, changes: Vec<Change>) -> String {
        plan(
            driver,
            "public",
            "customers",
            &detail(),
            &changes,
            &RefColumns::new(),
        )
        .unwrap_err()
        .to_string()
    }

    #[test]
    fn fragments_must_be_one_expression() {
        for ok in [
            "now()",
            "'it''s fine'",
            "0",
            "(a + b) * 2",
            "'a\\'b'",
            "\"odd name\" > 1",
            "CURRENT_TIMESTAMP",
        ] {
            assert!(check_fragment("x", ok).is_ok(), "{ok}");
        }
        for bad in [
            "1; DROP TABLE t",
            "'a;b'",
            r"'x\'; DROP TABLE t; --'",
            "1 -- x",
            "1 /* x */",
            "'open",
            "(1",
            "1)",
            "now()); DROP",
            "a\0b",
            "a\nb",
        ] {
            assert!(check_fragment("x", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn types_are_names_with_an_optional_size() {
        for ok in [
            "bigint",
            "varchar(255)",
            "numeric(10,2)",
            "double precision",
            "timestamp with time zone",
            "int[]",
            "text",
        ] {
            assert!(check_type(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "1abc",
            "int; DROP TABLE t",
            "text--",
            "varchar(255",
            "int)",
            "a'b",
            "a\"b",
            "int\nx",
        ] {
            assert!(check_type(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn postgres_add_column_with_everything() {
        let mut c = col("account_no", "bigint");
        c.default = Some("0".into());
        c.not_null = true;
        c.key = ColumnKey::Unique;
        c.comment = Some("it's the number".into());
        assert_eq!(
            sql(Driver::Postgres, vec![Change::AddColumn(c)]),
            [
                "ALTER TABLE public.customers ADD COLUMN account_no bigint DEFAULT 0 NOT NULL UNIQUE",
                "COMMENT ON COLUMN public.customers.account_no IS 'it''s the number'"
            ]
        );
    }

    #[test]
    fn names_are_quoted_when_they_need_it() {
        let c = col("Last Login\"x", "timestamptz");
        assert_eq!(
            sql(Driver::Postgres, vec![Change::AddColumn(c.clone())]),
            ["ALTER TABLE public.customers ADD COLUMN \"Last Login\"\"x\" timestamptz"]
        );
        assert_eq!(
            sql(Driver::Mysql, vec![Change::AddColumn(c)]),
            ["ALTER TABLE `public`.`customers` ADD COLUMN `Last Login\"x` timestamptz"]
        );
    }

    #[test]
    fn index_key_on_postgres_and_sqlite_is_a_separate_statement() {
        let mut c = col("region", "text");
        c.key = ColumnKey::Index;
        let pg = sql(Driver::Postgres, vec![Change::AddColumn(c.clone())]);
        assert_eq!(
            pg,
            [
                "ALTER TABLE public.customers ADD COLUMN region text",
                "CREATE INDEX customers_region_idx ON public.customers (region)"
            ]
        );
        let lite = sql(Driver::Sqlite, vec![Change::AddColumn(c)]);
        assert_eq!(
            lite,
            [
                "ALTER TABLE \"customers\" ADD COLUMN \"region\" text",
                "CREATE INDEX \"customers_region_idx\" ON \"customers\" (\"region\")"
            ]
        );
    }

    #[test]
    fn mysql_puts_position_comment_and_key_in_one_statement() {
        let mut c = col("region", "varchar(20)");
        c.not_null = true;
        c.default = Some("'eu'".into());
        c.comment = Some("a\\b'c".into());
        c.position = Position::After("name".into());
        c.key = ColumnKey::Unique;
        assert_eq!(
            sql(Driver::Mysql, vec![Change::AddColumn(c)]),
            [
                "ALTER TABLE `public`.`customers` ADD COLUMN `region` varchar(20) NOT NULL DEFAULT 'eu' COMMENT 'a\\\\b''c' AFTER `name`, ADD UNIQUE KEY (`region`)"
            ]
        );
        let mut first = col("x", "int");
        first.position = Position::First;
        assert!(sql(Driver::Mysql, vec![Change::AddColumn(first)])[0].ends_with(" FIRST"));
    }

    #[test]
    fn dialect_limits_are_reported() {
        let mut after = col("x", "int");
        after.position = Position::First;
        assert!(
            err(Driver::Postgres, vec![Change::AddColumn(after.clone())]).contains("at the end")
        );
        assert!(err(Driver::Sqlite, vec![Change::AddColumn(after)]).contains("at the end"));
        let mut nn = col("x", "int");
        nn.not_null = true;
        assert!(err(Driver::Sqlite, vec![Change::AddColumn(nn.clone())]).contains("default"));
        nn.default = Some("0".into());
        assert!(
            sql(Driver::Sqlite, vec![Change::AddColumn(nn)])[0].ends_with("NOT NULL DEFAULT 0")
        );
        let mut pk = col("x", "int");
        pk.key = ColumnKey::PrimaryKey;
        assert!(err(Driver::Sqlite, vec![Change::AddColumn(pk)]).contains("primary key"));
        let mut cm = col("x", "int");
        cm.comment = Some("c".into());
        assert!(err(Driver::Sqlite, vec![Change::AddColumn(cm)]).contains("comments"));
    }

    #[test]
    fn existing_names_and_keys_are_refused() {
        assert!(
            err(
                Driver::Postgres,
                vec![Change::AddColumn(col("name", "text"))]
            )
            .contains("already has a column")
        );
        assert!(
            err(Driver::Mysql, vec![Change::AddColumn(col("NAME", "text"))])
                .contains("already has a column"),
            "MySQL names ignore case"
        );
        assert!(
            sql(
                Driver::Postgres,
                vec![Change::AddColumn(col("NAME", "text"))]
            )[0]
            .contains("\"NAME\""),
            "PostgreSQL names do not"
        );
        let mut pk = col("x", "int");
        pk.key = ColumnKey::PrimaryKey;
        assert!(
            err(Driver::Postgres, vec![Change::AddColumn(pk)])
                .contains("already has a primary key")
        );
        assert!(
            err(
                Driver::Postgres,
                vec![Change::AddIndex(index("customers_pkey", &["name"]))]
            )
            .contains("already exists")
        );
        assert!(
            err(
                Driver::Postgres,
                vec![Change::AddColumn(col("a", "int; DROP TABLE x"))]
            )
            .contains("not a type")
        );
        let mut bad = col("a", "int");
        bad.default = Some("1; DROP TABLE x".into());
        assert!(err(Driver::Postgres, vec![Change::AddColumn(bad)]).contains("default"));
        assert!(err(Driver::Postgres, vec![Change::AddColumn(col("", "int"))]).contains("empty"));
        assert!(
            err(
                Driver::Postgres,
                vec![Change::AddColumn(col("a\nb", "int"))]
            )
            .contains("control")
        );
    }

    #[test]
    fn changes_see_the_ones_before_them_and_errors_name_the_change() {
        let changes = vec![
            Change::AddColumn(col("region", "text")),
            Change::AddIndex(index("customers_region_idx", &["region", "plan"])),
        ];
        assert_eq!(
            sql(Driver::Postgres, changes.clone()),
            [
                "ALTER TABLE public.customers ADD COLUMN region text",
                "CREATE INDEX customers_region_idx ON public.customers (region, plan)"
            ]
        );
        let e = err(Driver::Postgres, vec![changes[1].clone()]);
        assert!(
            e.starts_with("Change 1:") && e.contains("no column region"),
            "{e}"
        );
        let twice = vec![
            Change::AddColumn(col("z", "int")),
            Change::AddColumn(col("z", "int")),
        ];
        assert!(err(Driver::Postgres, twice).starts_with("Change 2:"));
    }

    #[test]
    fn postgres_index_options() {
        let mut ix = index("customers_plan_idx", &["plan", "name"]);
        ix.method = Some("BTREE".into());
        ix.unique = true;
        ix.descending = true;
        ix.nulls_first = Some(false);
        ix.partial = Some("plan <> 'free'".into());
        ix.if_not_exists = true;
        assert_eq!(
            sql(Driver::Postgres, vec![Change::AddIndex(ix)]),
            [
                "CREATE UNIQUE INDEX IF NOT EXISTS customers_plan_idx ON public.customers USING btree (plan DESC NULLS LAST, name DESC NULLS LAST) WHERE plan <> 'free'"
            ]
        );
        let mut plain = index("i", &["plan"]);
        plain.nulls_first = Some(false); // the default for ascending: not written
        assert_eq!(
            sql(Driver::Postgres, vec![Change::AddIndex(plain)]),
            ["CREATE INDEX i ON public.customers (plan)"]
        );
        let mut conc = index("i", &["plan"]);
        conc.concurrently = true;
        let p = plan(
            Driver::Postgres,
            "public",
            "customers",
            &detail(),
            &[Change::AddIndex(conc)],
            &RefColumns::new(),
        )
        .unwrap();
        assert!(p[0].sql.starts_with("CREATE INDEX CONCURRENTLY") && p[0].no_transaction);
        let mut m = index("i", &["plan"]);
        m.method = Some("btree; DROP".into());
        assert!(
            err(Driver::Postgres, vec![Change::AddIndex(m)])
                .contains("not a PostgreSQL index method")
        );
        let mut w = index("i", &["plan"]);
        w.partial = Some("1; DROP TABLE x".into());
        assert!(err(Driver::Postgres, vec![Change::AddIndex(w)]).contains("condition"));
        assert!(
            err(Driver::Postgres, vec![Change::AddIndex(index("i", &[]))]).contains("at least one")
        );
        assert!(
            err(
                Driver::Postgres,
                vec![Change::AddIndex(index("i", &["plan", "plan"]))]
            )
            .contains("twice")
        );
    }

    #[test]
    fn mysql_and_sqlite_index_limits() {
        let mut p = index("i", &["plan"]);
        p.partial = Some("plan > 1".into());
        assert!(err(Driver::Mysql, vec![Change::AddIndex(p.clone())]).contains("partial"));
        assert!(sql(Driver::Sqlite, vec![Change::AddIndex(p)])[0].ends_with("WHERE plan > 1"));
        let mut h = index("i", &["plan"]);
        h.method = Some("hash".into());
        assert!(
            sql(Driver::Mysql, vec![Change::AddIndex(h.clone())])[0]
                .ends_with("(`plan`) USING HASH")
        );
        assert!(err(Driver::Sqlite, vec![Change::AddIndex(h)]).contains("btree"));
        let mut c = index("i", &["plan"]);
        c.concurrently = true;
        assert!(err(Driver::Mysql, vec![Change::AddIndex(c.clone())]).contains("CONCURRENTLY"));
        assert!(err(Driver::Sqlite, vec![Change::AddIndex(c)]).contains("CONCURRENTLY"));
    }

    #[test]
    fn views_cannot_be_changed() {
        let mut d = detail();
        d.kind = TableKind::View;
        assert!(
            plan(
                Driver::Postgres,
                "public",
                "v",
                &d,
                &[Change::AddColumn(col("a", "int"))],
                &RefColumns::new()
            )
            .is_err()
        );
    }

    #[test]
    fn changes_deserialize_from_the_front_end_shape() {
        let c: Vec<Change> = serde_json::from_str(
            r#"[{"kind":"add_column","name":"a","data_type":"int","key":"primary_key","position":{"at":"after","column":"id"}},
                {"kind":"add_index","name":"i","columns":["a"]}]"#,
        )
        .unwrap();
        assert!(
            matches!(&c[0], Change::AddColumn(a) if a.key == ColumnKey::PrimaryKey && a.position == Position::After("id".into()))
        );
        assert!(matches!(&c[1], Change::AddIndex(i) if i.columns == ["a"]));
        assert!(
            serde_json::from_str::<Vec<Change>>(r#"[{"kind":"drop_table","name":"x"}]"#).is_err()
        );
    }

    // ---- execution ----

    async fn lite() -> (crate::db::Db, SqlitePool) {
        let pool = crate::db::sqlite::open_memory().await.unwrap();
        sqlx::query("CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT, plan TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        (crate::db::Db::Sqlite(pool.clone()), pool)
    }

    #[tokio::test]
    async fn sqlite_applies_in_one_transaction_and_rolls_everything_back_on_failure() {
        let (db, pool) = lite().await;
        let existing = db.table_detail("main", "customers").await.unwrap();
        let ok = plan(
            Driver::Sqlite,
            "main",
            "customers",
            &existing,
            &[
                Change::AddColumn(col("region", "text")),
                Change::AddIndex(index("customers_region", &["region"])),
            ],
            &RefColumns::new(),
        )
        .unwrap();
        let report = db.apply_planned(&ok, true).await.unwrap();
        assert!(
            report.committed
                && !report.rolled_back
                && report.statements.iter().all(|s| s.ran && s.error.is_none())
        );
        let after = db.table_detail("main", "customers").await.unwrap();
        assert!(
            after.columns.iter().any(|c| c.name == "region")
                && after.indexes.iter().any(|i| i.name == "customers_region")
        );

        // The second statement fails, so the first is undone as well.
        let bad = vec![
            Planned {
                sql: "ALTER TABLE \"customers\" ADD COLUMN \"extra\" text".into(),
                label: "ALTER TABLE".into(),
                change: 0,
                no_transaction: false,
                destructive: false,
            },
            Planned {
                sql: "CREATE INDEX nope ON missing_table (x)".into(),
                label: "CREATE INDEX".into(),
                change: 1,
                no_transaction: false,
                destructive: false,
            },
        ];
        let report = db.apply_planned(&bad, true).await.unwrap();
        assert!(report.rolled_back && !report.committed);
        assert!(report.statements[1].error.is_some() && report.statements.iter().all(|s| !s.ran));
        let still = db.table_detail("main", "customers").await.unwrap();
        assert!(
            !still.columns.iter().any(|c| c.name == "extra"),
            "rolled back"
        );
        sqlx::query("INSERT INTO customers (name) VALUES ('usable after rollback')")
            .execute(&pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn without_a_transaction_earlier_statements_stay_and_the_run_stops() {
        let (db, _) = lite().await;
        let stmts = vec![
            Planned {
                sql: "ALTER TABLE \"customers\" ADD COLUMN \"a\" text".into(),
                label: "ALTER TABLE".into(),
                change: 0,
                no_transaction: false,
                destructive: false,
            },
            Planned {
                sql: "THIS IS NOT SQL".into(),
                label: "ALTER TABLE".into(),
                change: 1,
                no_transaction: false,
                destructive: false,
            },
            Planned {
                sql: "ALTER TABLE \"customers\" ADD COLUMN \"b\" text".into(),
                label: "ALTER TABLE".into(),
                change: 2,
                no_transaction: false,
                destructive: false,
            },
        ];
        let report = db.apply_planned(&stmts, false).await.unwrap();
        assert!(!report.committed && !report.rolled_back);
        assert_eq!(
            report.statements.iter().map(|s| s.ran).collect::<Vec<_>>(),
            [true, false, false]
        );
        let d = db.table_detail("main", "customers").await.unwrap();
        assert!(
            d.columns.iter().any(|c| c.name == "a") && !d.columns.iter().any(|c| c.name == "b")
        );
    }

    // ---- live servers ----

    #[tokio::test]
    async fn live_postgres_apply() {
        use crate::db::postgres::connect;
        let Ok(host) = std::env::var("RECORDPRO_TEST_PG_HOST") else {
            return;
        };
        let var = |k: &str, d: &str| {
            std::env::var(format!("RECORDPRO_TEST_PG_{k}")).unwrap_or_else(|_| d.into())
        };
        let mut c = crate::config::ConnectionConfig::sqlite(
            "pg-change".into(),
            "pg-change".into(),
            String::new(),
        );
        c.driver = Driver::Postgres;
        c.file = None;
        c.host = host;
        c.port = var("PORT", "5432").parse().unwrap();
        c.user = var("USER", "postgres");
        c.database = var("DB", "postgres");
        let pool = connect(
            &c,
            std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok().as_deref(),
            None,
        )
        .await
        .unwrap();
        for s in [
            "DROP SCHEMA IF EXISTS rp_change CASCADE",
            "CREATE SCHEMA rp_change",
            "CREATE TABLE rp_change.t (id bigint PRIMARY KEY, name text)",
        ] {
            sqlx::raw_sql(AssertSqlSafe(s.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        let db = crate::db::Db::Postgres(pool);
        let existing = db.table_detail("rp_change", "t").await.unwrap();
        let mut acct = col("account_no", "bigint");
        acct.default = Some("0".into());
        acct.not_null = true;
        acct.key = ColumnKey::Unique;
        acct.comment = Some("it's a number".into());
        let mut region = col("region", "text");
        region.key = ColumnKey::Index;
        let mut ix = index("t_name_region_idx", &["name", "region"]);
        ix.partial = Some("name IS NOT NULL".into());
        ix.descending = true;
        let planned = plan(
            Driver::Postgres,
            "rp_change",
            "t",
            &existing,
            &[
                Change::AddColumn(acct),
                Change::AddColumn(region),
                Change::AddIndex(ix),
            ],
            &RefColumns::new(),
        )
        .unwrap();
        let report = db.apply_planned(&planned, true).await.unwrap();
        assert!(report.committed, "{report:?}");
        let d = db.table_detail("rp_change", "t").await.unwrap();
        let by = |n: &str| d.columns.iter().find(|c| c.name == n).unwrap().clone();
        assert!(by("account_no").not_null && by("account_no").keys.contains(&"UQ".to_string()));
        assert_eq!(by("account_no").comment.as_deref(), Some("it's a number"));
        assert!(by("region").keys.contains(&"IDX".to_string()));
        assert!(d.indexes.iter().any(|i| i.name == "t_name_region_idx"));

        // A failing statement undoes the ones before it.
        let bad = vec![
            Planned {
                sql: "ALTER TABLE rp_change.t ADD COLUMN gone text".into(),
                label: "ALTER TABLE".into(),
                change: 0,
                no_transaction: false,
                destructive: false,
            },
            Planned {
                sql: "ALTER TABLE rp_change.t ADD COLUMN gone text".into(),
                label: "ALTER TABLE".into(),
                change: 1,
                no_transaction: false,
                destructive: false,
            },
        ];
        let r = db.apply_planned(&bad, true).await.unwrap();
        assert!(
            r.rolled_back
                && r.statements[1]
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("already exists")
        );
        assert!(
            !db.table_detail("rp_change", "t")
                .await
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "gone")
        );

        // CONCURRENTLY is refused inside a transaction and works outside one.
        let mut conc = index("t_conc_idx", &["name"]);
        conc.concurrently = true;
        let existing = db.table_detail("rp_change", "t").await.unwrap();
        let p = plan(
            Driver::Postgres,
            "rp_change",
            "t",
            &existing,
            &[Change::AddIndex(conc)],
            &RefColumns::new(),
        )
        .unwrap();
        assert!(db.apply_planned(&p, true).await.is_err());
        assert!(db.apply_planned(&p, false).await.unwrap().committed);
    }

    #[tokio::test]
    async fn live_mysql_apply() {
        use crate::db::mysql::connect;
        let Ok(host) = std::env::var("RECORDPRO_TEST_MYSQL_HOST") else {
            return;
        };
        let var = |k: &str, d: &str| {
            std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
        };
        let mut c = crate::config::ConnectionConfig::sqlite(
            "my-change".into(),
            "my-change".into(),
            String::new(),
        );
        c.driver = Driver::Mysql;
        c.file = None;
        c.host = host;
        c.port = var("PORT", "3306").parse().unwrap();
        c.user = var("USER", "root");
        c.database = var("DB", "rp_test");
        let db_name = c.database.clone();
        let pool = connect(
            &c,
            std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD")
                .ok()
                .filter(|p| !p.is_empty())
                .as_deref(),
            None,
        )
        .await
        .unwrap();
        for s in [
            "DROP TABLE IF EXISTS rp_change",
            "CREATE TABLE rp_change (id BIGINT PRIMARY KEY, name VARCHAR(40))",
        ] {
            sqlx::raw_sql(AssertSqlSafe(s.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        let db = crate::db::Db::MySql(pool);
        let existing = db.table_detail(&db_name, "rp_change").await.unwrap();
        let mut acct = col("account_no", "bigint");
        acct.default = Some("0".into());
        acct.not_null = true;
        acct.key = ColumnKey::Unique;
        acct.comment = Some("it's a \\ number".into());
        acct.position = Position::After("id".into());
        let ix = index("rp_change_name_idx", &["name", "account_no"]);
        let planned = plan(
            Driver::Mysql,
            &db_name,
            "rp_change",
            &existing,
            &[Change::AddColumn(acct), Change::AddIndex(ix)],
            &RefColumns::new(),
        )
        .unwrap();
        let report = db.apply_planned(&planned, true).await.unwrap();
        assert!(report.committed && report.note.is_some(), "{report:?}");
        let d = db.table_detail(&db_name, "rp_change").await.unwrap();
        assert_eq!(d.columns[1].name, "account_no", "placed after id");
        assert_eq!(d.columns[1].comment.as_deref(), Some("it's a \\ number"));
        assert!(d.columns[1].keys.contains(&"UQ".to_string()));
        assert!(
            d.indexes
                .iter()
                .any(|i| i.name == "rp_change_name_idx" && i.columns == ["name", "account_no"])
        );

        let bad = vec![
            Planned {
                sql: format!("ALTER TABLE `{db_name}`.`rp_change` ADD COLUMN extra INT"),
                label: "ALTER TABLE".into(),
                change: 0,
                no_transaction: false,
                destructive: false,
            },
            Planned {
                sql: format!("ALTER TABLE `{db_name}`.`rp_change` ADD COLUMN extra INT"),
                label: "ALTER TABLE".into(),
                change: 1,
                no_transaction: false,
                destructive: false,
            },
        ];
        let r = db.apply_planned(&bad, true).await.unwrap();
        assert!(
            !r.committed && r.statements[0].ran && r.statements[1].error.is_some(),
            "the first statement stays: MySQL cannot roll back DDL"
        );
    }

    // ---- constraints, drops, renames ----

    fn refs() -> RefColumns {
        let mut r = RefColumns::new();
        r.insert("public.plans".into(), vec!["id".into(), "code".into()]);
        r
    }
    fn run_plan(driver: Driver, changes: Vec<Change>) -> AppResult<Vec<Planned>> {
        plan(driver, "public", "customers", &detail(), &changes, &refs())
    }
    fn fk(table: &str, column: &str) -> Reference {
        Reference {
            schema: None,
            table: table.into(),
            column: column.into(),
            on_delete: None,
            on_update: None,
        }
    }

    #[test]
    fn check_and_foreign_key_columns_per_dialect() {
        let mut c = col("plan_id", "bigint");
        c.check = Some("plan_id > 0".into());
        let mut r = fk("plans", "id");
        r.on_delete = Some("set null".into());
        r.on_update = Some("no action".into());
        c.references = Some(r);
        let pg = run_plan(Driver::Postgres, vec![Change::AddColumn(c.clone())]).unwrap();
        assert_eq!(
            pg[0].sql,
            "ALTER TABLE public.customers ADD COLUMN plan_id bigint CHECK (plan_id > 0) REFERENCES public.plans (id) ON DELETE SET NULL"
        );
        let my = run_plan(Driver::Mysql, vec![Change::AddColumn(c)]).unwrap();
        assert_eq!(
            my[0].sql,
            "ALTER TABLE `public`.`customers` ADD COLUMN `plan_id` bigint CHECK (plan_id > 0), ADD FOREIGN KEY (`plan_id`) REFERENCES `public`.`plans` (`id`) ON DELETE SET NULL"
        );
        assert!(!pg[0].destructive);
    }

    #[test]
    fn foreign_keys_must_point_at_something_real() {
        let with = |t: &str, col_: &str| {
            let mut c = col("p", "bigint");
            c.references = Some(fk(t, col_));
            run_plan(Driver::Postgres, vec![Change::AddColumn(c)])
        };
        assert!(with("plans", "id").is_ok());
        assert!(
            with("nope", "id")
                .unwrap_err()
                .to_string()
                .contains("no table")
        );
        assert!(
            with("plans", "zzz")
                .unwrap_err()
                .to_string()
                .contains("no column")
        );
        // The table itself is always known.
        let mut me = col("parent_id", "bigint");
        me.references = Some(fk("customers", "id"));
        assert!(run_plan(Driver::Postgres, vec![Change::AddColumn(me)]).is_ok());
        let mut bad = col("p", "bigint");
        let mut r = fk("plans", "id");
        r.on_delete = Some("cascade; drop table x".into());
        bad.references = Some(r);
        assert!(
            run_plan(Driver::Postgres, vec![Change::AddColumn(bad)])
                .unwrap_err()
                .to_string()
                .contains("not a foreign key action")
        );
        let mut chk = col("p", "int");
        chk.check = Some("p > 0); DROP TABLE x; --".into());
        assert!(run_plan(Driver::Postgres, vec![Change::AddColumn(chk)]).is_err());
        assert_eq!(
            referenced_tables(
                Driver::Postgres,
                "public",
                &[Change::AddColumn({
                    let mut c = col("p", "int");
                    c.references = Some(fk("plans", "id"));
                    c
                })]
            ),
            [("public".to_string(), "plans".to_string())]
        );
    }

    #[test]
    fn drops_renames_and_type_changes_are_marked_destructive() {
        let p = run_plan(
            Driver::Postgres,
            vec![
                Change::RenameColumn {
                    from: "plan".into(),
                    to: "tier".into(),
                },
                Change::SetType {
                    name: "tier".into(),
                    data_type: "varchar(20)".into(),
                    using: Some("tier::varchar".into()),
                },
                Change::DropColumn {
                    name: "name".into(),
                },
            ],
        )
        .unwrap();
        assert_eq!(
            p.iter().map(|p| p.sql.as_str()).collect::<Vec<_>>(),
            [
                "ALTER TABLE public.customers RENAME COLUMN plan TO tier",
                "ALTER TABLE public.customers ALTER COLUMN tier TYPE varchar(20) USING tier::varchar",
                "ALTER TABLE public.customers DROP COLUMN name"
            ]
        );
        assert!(p.iter().all(|p| p.destructive));
    }

    #[test]
    fn drops_and_renames_are_checked_against_the_table() {
        let e = |c: Change| run_plan(Driver::Postgres, vec![c]).unwrap_err().to_string();
        assert!(e(Change::DropColumn { name: "zzz".into() }).contains("no column"));
        assert!(
            e(Change::DropColumn { name: "id".into() }).contains("customers_pkey uses column id"),
            "an index uses it"
        );
        assert!(
            e(Change::RenameColumn {
                from: "plan".into(),
                to: "name".into()
            })
            .contains("already a column")
        );
        assert!(
            e(Change::RenameColumn {
                from: "zzz".into(),
                to: "a".into()
            })
            .contains("no column")
        );
        assert!(
            e(Change::RenameColumn {
                from: "plan".into(),
                to: "".into()
            })
            .contains("empty")
        );
        assert!(
            e(Change::DropIndex {
                name: "customers_pkey".into()
            })
            .contains("primary key")
        );
        assert!(e(Change::DropIndex { name: "zzz".into() }).contains("no index"));
        assert!(
            e(Change::SetType {
                name: "plan".into(),
                data_type: "int; x".into(),
                using: None
            })
            .contains("not a type")
        );
        assert!(
            e(Change::SetType {
                name: "plan".into(),
                data_type: "int".into(),
                using: Some("1; DROP".into())
            })
            .contains("USING")
        );
        for d in [Driver::Mysql, Driver::Sqlite] {
            let r = run_plan(
                d,
                vec![Change::SetType {
                    name: "plan".into(),
                    data_type: "int".into(),
                    using: None,
                }],
            );
            assert!(
                r.unwrap_err()
                    .to_string()
                    .contains("only available for PostgreSQL")
            );
        }
    }

    #[test]
    fn later_changes_see_earlier_drops_and_renames() {
        // Rename, then index the new name; drop an index, then reuse its name.
        let mut d = detail();
        d.indexes.push(IndexDetail {
            name: "customers_plan_idx".into(),
            columns: vec!["plan".into()],
            method: "btree".into(),
            unique: false,
            primary: false,
            size_bytes: None,
        });
        let ok = plan(
            Driver::Postgres,
            "public",
            "customers",
            &d,
            &[
                Change::DropIndex {
                    name: "customers_plan_idx".into(),
                },
                Change::RenameColumn {
                    from: "plan".into(),
                    to: "tier".into(),
                },
                Change::AddIndex(index("customers_plan_idx", &["tier"])),
                Change::DropColumn {
                    name: "name".into(),
                },
            ],
            &RefColumns::new(),
        )
        .unwrap();
        assert_eq!(ok[0].sql, "DROP INDEX public.customers_plan_idx");
        assert!(ok[2].sql.ends_with("(tier)") && !ok[2].destructive);
        // Dropping a renamed column is blocked by the index that follows the rename.
        let blocked = plan(
            Driver::Postgres,
            "public",
            "customers",
            &d,
            &[
                Change::RenameColumn {
                    from: "plan".into(),
                    to: "tier".into(),
                },
                Change::DropColumn {
                    name: "tier".into(),
                },
            ],
            &RefColumns::new(),
        );
        assert!(
            blocked
                .unwrap_err()
                .to_string()
                .contains("customers_plan_idx uses column tier")
        );
        assert_eq!(
            plan(
                Driver::Mysql,
                "db",
                "customers",
                &d,
                &[Change::DropIndex {
                    name: "customers_plan_idx".into()
                }],
                &RefColumns::new()
            )
            .unwrap()[0]
                .sql,
            "DROP INDEX `customers_plan_idx` ON `db`.`customers`"
        );
    }

    #[test]
    fn destructive_changes_deserialize_and_unknown_kinds_still_fail() {
        let c: Vec<Change> = serde_json::from_str(
            r#"[{"kind":"drop_column","name":"a"},{"kind":"drop_index","name":"i"},{"kind":"rename_column","from":"a","to":"b"},{"kind":"change_type","name":"a","data_type":"int"}]"#,
        )
        .unwrap();
        assert_eq!(c.len(), 4);
        assert!(
            serde_json::from_str::<Vec<Change>>(r#"[{"kind":"drop_table","name":"a"}]"#).is_err()
        );
    }

    #[tokio::test]
    async fn sqlite_drop_rename_and_constraints_run() {
        let (db, _) = lite().await;
        sqlx::query("CREATE TABLE plans (id INTEGER PRIMARY KEY)")
            .execute(match &db {
                crate::db::Db::Sqlite(p) => p,
                _ => unreachable!(),
            })
            .await
            .unwrap();
        let mut refs = RefColumns::new();
        refs.insert("plans".into(), vec!["id".into()]);
        let existing = db.table_detail("main", "customers").await.unwrap();
        let mut c = col("plan_id", "integer");
        c.check = Some("plan_id > 0".into());
        c.references = Some(fk("plans", "id"));
        let p = plan(
            Driver::Sqlite,
            "main",
            "customers",
            &existing,
            &[
                Change::AddColumn(c),
                Change::RenameColumn {
                    from: "plan".into(),
                    to: "tier".into(),
                },
                Change::AddIndex(index("c_tier", &["tier"])),
            ],
            &refs,
        )
        .unwrap();
        let r = db.apply_planned(&p, true).await.unwrap();
        assert!(r.committed, "{r:?}");
        let d = db.table_detail("main", "customers").await.unwrap();
        assert!(
            d.columns.iter().any(|c| c.name == "tier")
                && d.columns.iter().any(|c| c.name == "plan_id")
        );
        assert!(d.foreign_keys.iter().any(|f| f.to_table == "plans"));
        let existing = d;
        let p = plan(
            Driver::Sqlite,
            "main",
            "customers",
            &existing,
            &[
                Change::DropIndex {
                    name: "c_tier".into(),
                },
                Change::DropColumn {
                    name: "name".into(),
                },
            ],
            &refs,
        )
        .unwrap();
        assert!(p.iter().all(|p| p.destructive));
        assert!(db.apply_planned(&p, true).await.unwrap().committed);
        let d = db.table_detail("main", "customers").await.unwrap();
        assert!(
            !d.columns.iter().any(|c| c.name == "name")
                && !d.indexes.iter().any(|i| i.name == "c_tier")
        );
    }

    // ---- row edits ----

    use crate::db::edit::{RowEdit, Value, plan_edits};

    fn val(c: &str, v: Option<&str>) -> Value {
        Value {
            column: c.into(),
            value: v.map(str::to_string),
        }
    }

    /// Insert, update and delete through the planner, then a failing batch that must change nothing.
    async fn exercise_edits(db: &crate::db::Db, driver: Driver, schema: &str, table: &str) {
        let id = |n: &str| vec![val("id", Some(n))];
        let existing = db.table_detail(schema, table).await.unwrap();
        let edits = vec![
            RowEdit::Insert {
                values: vec![val("id", Some("1")), val("name", Some("it's \\ me"))],
            },
            RowEdit::Insert {
                values: vec![val("id", Some("2")), val("name", None)],
            },
            RowEdit::Update {
                key: id("2"),
                set: vec![val("name", Some("two"))],
            },
            RowEdit::Delete { key: id("1") },
        ];
        let planned = plan_edits(driver, schema, table, &existing, &edits).unwrap();
        let r = db.apply_planned(&planned, true).await.unwrap();
        assert!(r.committed, "{r:?}");
        let q = |sql: String| async move {
            match db.run(&sql, 10).await {
                crate::db::QueryRun::Ok { result } => result.rows,
                crate::db::QueryRun::Error { error } => panic!("{}", error.message),
            }
        };
        let qt = crate::db::change::qualified(driver, schema, table);
        let rows = q(format!("SELECT id, name FROM {qt} ORDER BY id")).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][1].as_str(), Some("two"));

        // The odd value survives a round trip.
        let p = plan_edits(
            driver,
            schema,
            table,
            &existing,
            &[RowEdit::Update {
                key: id("2"),
                set: vec![val("name", Some("it's \\ me"))],
            }],
        )
        .unwrap();
        assert!(db.apply_planned(&p, true).await.unwrap().committed);
        let rows = q(format!("SELECT name FROM {qt} WHERE id = 2")).await;
        assert_eq!(rows[0][0].as_str(), Some("it's \\ me"));

        // A delete of a row that is gone fails, and the earlier statement in the batch is undone.
        let bad = plan_edits(
            driver,
            schema,
            table,
            &existing,
            &[
                RowEdit::Insert {
                    values: vec![val("id", Some("3")), val("name", Some("x"))],
                },
                RowEdit::Delete { key: id("999") },
            ],
        )
        .unwrap();
        let r = db.apply_planned(&bad, true).await.unwrap();
        assert!(
            r.rolled_back && r.statements[1].error.as_deref().unwrap().contains("no row"),
            "{r:?}"
        );
        assert_eq!(
            q(format!("SELECT id FROM {qt}")).await.len(),
            1,
            "the insert was rolled back"
        );
    }

    #[tokio::test]
    async fn sqlite_row_edits() {
        let pool = crate::db::sqlite::open_memory().await.unwrap();
        sqlx::query("CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        exercise_edits(
            &crate::db::Db::Sqlite(pool),
            Driver::Sqlite,
            "main",
            "people",
        )
        .await;
    }

    #[tokio::test]
    async fn live_postgres_row_edits() {
        let Ok(host) = std::env::var("RECORDPRO_TEST_PG_HOST") else {
            return;
        };
        let var = |k: &str, d: &str| {
            std::env::var(format!("RECORDPRO_TEST_PG_{k}")).unwrap_or_else(|_| d.into())
        };
        let mut c = crate::config::ConnectionConfig::sqlite(
            "pg-edit".into(),
            "pg-edit".into(),
            String::new(),
        );
        c.driver = Driver::Postgres;
        c.file = None;
        c.host = host;
        c.port = var("PORT", "5432").parse().unwrap();
        c.user = var("USER", "postgres");
        c.database = var("DB", "postgres");
        let pool = crate::db::postgres::connect(
            &c,
            std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok().as_deref(),
            None,
        )
        .await
        .unwrap();
        for s in [
            "DROP SCHEMA IF EXISTS rp_edit CASCADE",
            "CREATE SCHEMA rp_edit",
            "CREATE TABLE rp_edit.people (id bigint PRIMARY KEY, name text)",
        ] {
            sqlx::raw_sql(AssertSqlSafe(s.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        exercise_edits(
            &crate::db::Db::Postgres(pool),
            Driver::Postgres,
            "rp_edit",
            "people",
        )
        .await;
    }

    #[tokio::test]
    async fn live_mysql_row_edits() {
        let Ok(host) = std::env::var("RECORDPRO_TEST_MYSQL_HOST") else {
            return;
        };
        let var = |k: &str, d: &str| {
            std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
        };
        let mut c = crate::config::ConnectionConfig::sqlite(
            "my-edit".into(),
            "my-edit".into(),
            String::new(),
        );
        c.driver = Driver::Mysql;
        c.file = None;
        c.host = host;
        c.port = var("PORT", "3306").parse().unwrap();
        c.user = var("USER", "root");
        c.database = var("DB", "rp_test");
        let db_name = c.database.clone();
        let pool = crate::db::mysql::connect(
            &c,
            std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD")
                .ok()
                .filter(|p| !p.is_empty())
                .as_deref(),
            None,
        )
        .await
        .unwrap();
        for s in [
            "DROP TABLE IF EXISTS rp_people",
            "CREATE TABLE rp_people (id BIGINT PRIMARY KEY, name VARCHAR(40)) ENGINE=InnoDB",
        ] {
            sqlx::raw_sql(AssertSqlSafe(s.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        exercise_edits(
            &crate::db::Db::MySql(pool),
            Driver::Mysql,
            &db_name,
            "rp_people",
        )
        .await;
    }

    // ---- live: constraints, drops, renames ----

    async fn exercise_destructive(
        db: &crate::db::Db,
        driver: Driver,
        schema: &str,
        table: &str,
        parent: &str,
    ) {
        let existing = db.table_detail(schema, table).await.unwrap();
        let mut refs = RefColumns::new();
        refs.insert(
            crate::db::change::ref_key(driver, Some(schema), schema, parent),
            vec!["id".into()],
        );
        let mut c = col("parent_id", "bigint");
        c.check = Some("parent_id > 0".into());
        let mut r = fk(parent, "id");
        r.schema = Some(schema.into());
        r.on_delete = Some("cascade".into());
        c.references = Some(r);
        let planned = plan(
            driver,
            schema,
            table,
            &existing,
            &[
                Change::AddColumn(c),
                Change::AddIndex(index("t_name_idx", &["name"])),
            ],
            &refs,
        )
        .unwrap();
        let rep = db.apply_planned(&planned, true).await.unwrap();
        assert!(rep.committed, "{rep:?}");
        let d = db.table_detail(schema, table).await.unwrap();
        assert!(
            d.foreign_keys
                .iter()
                .any(|f| f.to_table == parent && f.on_delete.to_uppercase().contains("CASCADE")),
            "{:?}",
            d.foreign_keys
        );
        assert!(
            !d.checks.is_empty() || driver == Driver::Mysql,
            "the CHECK exists"
        );

        // Rename, drop the index, drop the column: each is destructive.
        let mut steps = vec![Change::RenameColumn {
            from: "name".into(),
            to: "label".into(),
        }];
        steps.insert(
            0,
            Change::DropIndex {
                name: "t_name_idx".into(),
            },
        );
        if driver == Driver::Postgres {
            steps.push(Change::SetType {
                name: "label".into(),
                data_type: "varchar(50)".into(),
                using: None,
            });
        }
        // MySQL keeps an index (and the foreign key) on parent_id, which must be dropped first.
        let dropped_fk_column = driver != Driver::Mysql;
        if dropped_fk_column {
            steps.push(Change::DropColumn {
                name: "parent_id".into(),
            });
        }
        let planned = plan(driver, schema, table, &d, &steps, &refs).unwrap();
        assert!(planned.iter().all(|p| p.destructive));
        let rep = db.apply_planned(&planned, true).await.unwrap();
        assert!(rep.committed, "{rep:?}");
        let d = db.table_detail(schema, table).await.unwrap();
        let names: Vec<_> = d.columns.iter().map(|c| c.name.as_str()).collect();
        assert!(
            names.contains(&"label")
                && !names.contains(&"name")
                && names.contains(&"parent_id") != dropped_fk_column,
            "{names:?}"
        );
        assert!(!d.indexes.iter().any(|i| i.name == "t_name_idx"));
        if driver == Driver::Postgres {
            assert!(
                d.columns
                    .iter()
                    .find(|c| c.name == "label")
                    .unwrap()
                    .data_type
                    .contains("character varying")
            );
        }
    }

    #[tokio::test]
    async fn live_postgres_destructive() {
        let Ok(host) = std::env::var("RECORDPRO_TEST_PG_HOST") else {
            return;
        };
        let var = |k: &str, d: &str| {
            std::env::var(format!("RECORDPRO_TEST_PG_{k}")).unwrap_or_else(|_| d.into())
        };
        let mut c =
            crate::config::ConnectionConfig::sqlite("pg-d".into(), "pg-d".into(), String::new());
        c.driver = Driver::Postgres;
        c.file = None;
        c.host = host;
        c.port = var("PORT", "5432").parse().unwrap();
        c.user = var("USER", "postgres");
        c.database = var("DB", "postgres");
        let pool = crate::db::postgres::connect(
            &c,
            std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok().as_deref(),
            None,
        )
        .await
        .unwrap();
        for s in [
            "DROP SCHEMA IF EXISTS rp_destroy CASCADE",
            "CREATE SCHEMA rp_destroy",
            "CREATE TABLE rp_destroy.parent (id bigint PRIMARY KEY)",
            "CREATE TABLE rp_destroy.t (id bigint PRIMARY KEY, name text)",
        ] {
            sqlx::raw_sql(AssertSqlSafe(s.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        exercise_destructive(
            &crate::db::Db::Postgres(pool),
            Driver::Postgres,
            "rp_destroy",
            "t",
            "parent",
        )
        .await;
    }

    #[tokio::test]
    async fn live_mysql_destructive() {
        let Ok(host) = std::env::var("RECORDPRO_TEST_MYSQL_HOST") else {
            return;
        };
        let var = |k: &str, d: &str| {
            std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
        };
        let mut c =
            crate::config::ConnectionConfig::sqlite("my-d".into(), "my-d".into(), String::new());
        c.driver = Driver::Mysql;
        c.file = None;
        c.host = host;
        c.port = var("PORT", "3306").parse().unwrap();
        c.user = var("USER", "root");
        c.database = var("DB", "rp_test");
        let db_name = c.database.clone();
        let pool = crate::db::mysql::connect(
            &c,
            std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD")
                .ok()
                .filter(|p| !p.is_empty())
                .as_deref(),
            None,
        )
        .await
        .unwrap();
        for s in [
            "DROP TABLE IF EXISTS rp_dt",
            "DROP TABLE IF EXISTS rp_dparent",
            "CREATE TABLE rp_dparent (id BIGINT PRIMARY KEY) ENGINE=InnoDB",
            "CREATE TABLE rp_dt (id BIGINT PRIMARY KEY, name VARCHAR(40)) ENGINE=InnoDB",
        ] {
            sqlx::raw_sql(AssertSqlSafe(s.to_string()))
                .execute(&pool)
                .await
                .unwrap();
        }
        exercise_destructive(
            &crate::db::Db::MySql(pool),
            Driver::Mysql,
            &db_name,
            "rp_dt",
            "rp_dparent",
        )
        .await;
    }
}
