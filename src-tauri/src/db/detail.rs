//! Table structure, DDL, relations and query plans: the read-only schema tools.

pub mod mysql;
pub mod plan;
pub mod postgres;
pub mod sqlite;

use serde::{Deserialize, Serialize};

use super::words::{self, Token};
use super::{Db, SchemaInfo, TableKind};
use crate::connection::config::Driver;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct ColumnDetail {
    pub name: String,
    pub data_type: String,
    pub not_null: bool,
    pub default: Option<String>,
    /// `identity` / `auto_increment` / `generated`, when the database fills it in.
    pub generated: Option<String>,
    /// Any of PK, FK, UQ, IDX, CHECK.
    pub keys: Vec<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct IndexDetail {
    pub name: String,
    pub columns: Vec<String>,
    pub method: String,
    pub unique: bool,
    pub primary: bool,
    pub size_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ForeignKey {
    pub name: String,
    pub from_schema: String,
    pub from_table: String,
    pub from_columns: Vec<String>,
    pub to_schema: String,
    pub to_table: String,
    pub to_columns: Vec<String>,
    pub on_delete: String,
    pub on_update: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CheckConstraint {
    pub name: String,
    pub definition: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct TableStats {
    pub rows_estimate: Option<i64>,
    pub total_bytes: Option<i64>,
    pub owner: Option<String>,
    pub last_analyzed: Option<String>,
    pub comment: Option<String>,
}

/// Something the server has that belongs to no table, such as a role or an
/// extension.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ServerObject {
    pub name: String,
    pub detail: Option<String>,
}

/// One kind of server object. A user may be allowed to read some kinds and not
/// others, so each carries its own error.
#[derive(Debug, Clone, Serialize)]
pub struct ServerGroup {
    pub label: String,
    pub objects: Vec<ServerObject>,
    pub error: Option<String>,
}

impl ServerGroup {
    fn new(label: &str, read: AppResult<Vec<ServerObject>>) -> Self {
        let (objects, error) = match read {
            Ok(objects) => (objects, None),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        ServerGroup {
            label: label.into(),
            objects,
            error,
        }
    }
}

/// The kinds of PostgreSQL relation that are dropped with their own statement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ObjectType {
    #[default]
    Ordinary,
    MaterializedView,
    ForeignTable,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TableDetail {
    pub schema: String,
    pub name: String,
    pub kind: TableKind,
    /// What it really is, where `kind` is not enough to write SQL for it. PostgreSQL only.
    #[serde(skip)]
    pub object: ObjectType,
    pub columns: Vec<ColumnDetail>,
    pub indexes: Vec<IndexDetail>,
    pub foreign_keys: Vec<ForeignKey>,
    pub referenced_by: Vec<ForeignKey>,
    pub checks: Vec<CheckConstraint>,
    pub stats: TableStats,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub struct DdlOptions {
    pub indexes: bool,
    pub comments: bool,
    /// Write `schema.table` rather than `table`.
    pub qualify: bool,
    /// Add the owner (PostgreSQL) and the privileges granted on the table.
    #[serde(default)]
    pub grants: bool,
    /// Write foreign keys as `ALTER TABLE … ADD CONSTRAINT` after the table and its indexes, so tables can be
    /// created in any order. PostgreSQL only: MySQL and SQLite write them inside CREATE TABLE.
    #[serde(default)]
    pub fk_last: bool,
    /// PostgreSQL: keep `nextval(…)` defaults rather than writing `serial`, when the sequences are written too.
    #[serde(default)]
    pub keep_sequences: bool,
    /// PostgreSQL: create a materialized view without filling it, for a script that fills it after the data.
    #[serde(default)]
    pub no_data: bool,
}

impl Default for DdlOptions {
    fn default() -> Self {
        Self {
            indexes: true,
            comments: true,
            qualify: true,
            grants: false,
            fk_last: false,
            keep_sequences: false,
            no_data: false,
        }
    }
}

/// One privilege held by one grantee on a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    /// As it must appear after `TO`: already quoted, or `PUBLIC`.
    pub grantee: String,
    pub privilege: String,
    pub grantable: bool,
}

/// The usual table privileges come first, in this order; any other (MySQL has many) follow alphabetically.
const PRIVILEGE_ORDER: [&str; 7] = [
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "TRUNCATE",
    "REFERENCES",
    "TRIGGER",
];

fn privilege_rank(p: &str) -> (usize, String) {
    let at = PRIVILEGE_ORDER
        .iter()
        .position(|k| *k == p)
        .unwrap_or(PRIVILEGE_ORDER.len());
    (at, p.to_string())
}

/// `GRANT` statements for one object (`on` is what follows `ON`): one per grantee, and a separate one for the
/// privileges that carry `WITH GRANT OPTION`. Sorted, so the same grants always give the same text.
/// True only for a plain `'user'@'host'`: neither part holds a quote, a
/// backslash or a control character. The server does not escape those inside
/// information_schema's GRANTEE, so anything else could end the name early and
/// add text to the script.
pub fn is_plain_grantee(g: &str) -> bool {
    let Some(rest) = g.strip_prefix('\'') else {
        return false;
    };
    let Some(rest) = rest.strip_suffix('\'') else {
        return false;
    };
    let Some((user, host)) = rest.split_once("'@'") else {
        return false;
    };
    let ok = |p: &str| !p.chars().any(|c| c == '\'' || c == '\\' || c.is_control());
    ok(user) && ok(host)
}

pub fn grant_statements(on: &str, grants: &[Grant]) -> Vec<String> {
    let mut groups: Vec<(String, bool, Vec<String>)> = Vec::new();
    for g in grants {
        match groups
            .iter_mut()
            .find(|(who, opt, _)| *who == g.grantee && *opt == g.grantable)
        {
            Some((_, _, list)) => {
                if !list.contains(&g.privilege) {
                    list.push(g.privilege.clone());
                }
            }
            None => groups.push((g.grantee.clone(), g.grantable, vec![g.privilege.clone()])),
        }
    }
    groups.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    groups
        .into_iter()
        .map(|(who, opt, mut list)| {
            list.sort_by_key(|p| privilege_rank(p));
            format!(
                "GRANT {} ON {on} TO {who}{};",
                list.join(", "),
                if opt { " WITH GRANT OPTION" } else { "" }
            )
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct PlanNode {
    /// "Seq Scan", "Hash Join", "SEARCH orders USING INDEX ..." and so on.
    pub label: String,
    /// What the node works on or how: relation, condition, index.
    pub detail: Option<String>,
    pub est_rows: Option<f64>,
    pub actual_rows: Option<f64>,
    /// Time in this node alone, in ms (children excluded).
    pub self_ms: Option<f64>,
    pub total_ms: Option<f64>,
    pub loops: Option<f64>,
    /// Further name/value facts shown for the selected node.
    pub extra: Vec<(String, String)>,
    pub children: Vec<PlanNode>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Plan {
    pub root: Option<PlanNode>,
    /// The database's own output, for the Raw tab.
    pub raw: String,
    pub planning_ms: Option<f64>,
    pub execution_ms: Option<f64>,
    /// Whether the statement was actually run to time it.
    pub analyzed: bool,
    pub summary: Vec<(String, String)>,
}

/// True when `sql` cannot hold a second statement. `explain` sends user text in
/// a form that runs several, and each database quotes text and comments
/// differently, so nothing is parsed: any `;` other than a final one is refused,
/// even inside a string.
pub fn is_single_statement(sql: &str) -> bool {
    let body = sql.trim_end();
    !body.strip_suffix(';').unwrap_or(body).contains(';')
}

/// The first word of a statement after comments and parentheses, upper-cased.
pub fn leading_keyword(sql: &str) -> String {
    let mut rest = sql.trim_start();
    loop {
        if let Some(r) = rest.strip_prefix("--") {
            rest = r.split_once('\n').map_or("", |(_, t)| t).trim_start();
        } else if let Some(r) = rest.strip_prefix("/*") {
            rest = r.split_once("*/").map_or("", |(_, t)| t).trim_start();
        } else if let Some(r) = rest.strip_prefix('(') {
            rest = r.trim_start();
        } else {
            break;
        }
    }
    rest.split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or("")
        .to_ascii_uppercase()
}

/// Whether timing a statement with ANALYZE can only read: it must be a plain
/// SELECT (or VALUES / TABLE). `WITH` is left out because a CTE can write.
pub fn is_safe_to_analyze(sql: &str) -> bool {
    matches!(leading_keyword(sql).as_str(), "SELECT" | "VALUES" | "TABLE")
        && is_single_statement(sql)
}

impl Db {
    pub async fn table_detail(&self, schema: &str, table: &str) -> AppResult<TableDetail> {
        match self {
            Db::Sqlite(p) => sqlite::table_detail(p, schema, table).await,
            Db::Postgres(p) => postgres::table_detail(p, schema, table).await,
            Db::MySql(p) => mysql::table_detail(p, schema, table).await,
            Db::Mongo(_) | Db::Redis(_) => Err(crate::db::not_sql()),
        }
    }

    /// Types this database defines beyond the built-in ones (PostgreSQL enums,
    /// domains and extension types such as citext), as names that can be used in
    /// a column definition as they are: `schema.name`, or just `name` in `public`.
    /// Other databases have none to list.
    pub async fn custom_types(&self) -> AppResult<Vec<String>> {
        match self {
            Db::Postgres(p) => postgres::custom_types(p).await,
            Db::Sqlite(_) | Db::MySql(_) => Ok(Vec::new()),
            Db::Mongo(_) | Db::Redis(_) => Err(crate::db::not_sql()),
        }
    }

    /// The character sets a MySQL server offers, for a new database.
    pub async fn charsets(&self) -> AppResult<Vec<crate::db::change::Charset>> {
        match self {
            Db::MySql(p) => mysql::charsets(p).await,
            Db::Sqlite(_) | Db::Postgres(_) => Ok(Vec::new()),
            Db::Mongo(_) | Db::Redis(_) => Err(crate::db::not_sql()),
        }
    }

    pub async fn table_ddl(
        &self,
        schema: &str,
        table: &str,
        options: DdlOptions,
    ) -> AppResult<String> {
        match self {
            Db::Sqlite(p) => sqlite::table_ddl(p, schema, table, options).await,
            Db::Postgres(p) => postgres::table_ddl(p, schema, table, options).await,
            Db::MySql(p) => mysql::table_ddl(p, schema, table, options).await,
            Db::Mongo(_) | Db::Redis(_) => Err(crate::db::not_sql()),
        }
    }

    /// One of MySQL's own databases, which the schema only names.
    pub async fn system_schema(&self, name: &str) -> AppResult<SchemaInfo> {
        match self {
            Db::MySql(p) => crate::db::drivers::mysql::system_schema(p, name).await,
            _ => Err(AppError::Invalid(
                "Only MySQL lists databases this way".into(),
            )),
        }
    }

    /// The server's own objects, by kind. SQLite has no server.
    pub async fn server_objects(&self) -> AppResult<Vec<ServerGroup>> {
        match self {
            Db::Postgres(p) => Ok(postgres::server_objects(p).await),
            Db::MySql(p) => Ok(mysql::server_objects(p).await),
            Db::Sqlite(_) => Err(AppError::Invalid("SQLite has no server objects".into())),
            Db::Mongo(_) | Db::Redis(_) => Err(crate::db::not_sql()),
        }
    }

    /// Every foreign key between tables of one schema (or database).
    pub async fn relations(&self, schema: &str) -> AppResult<Vec<ForeignKey>> {
        match self {
            Db::Sqlite(p) => sqlite::relations(p, schema).await,
            Db::Postgres(p) => postgres::relations(p, schema).await,
            Db::MySql(p) => mysql::relations(p, schema).await,
            Db::Mongo(_) | Db::Redis(_) => Err(crate::db::not_sql()),
        }
    }

    pub async fn explain(&self, sql: &str, analyze: bool) -> AppResult<Plan> {
        if !is_single_statement(sql) {
            return Err(AppError::Invalid(
                "Explain works on one statement at a time, with no ';' except at the end".into(),
            ));
        }
        if analyze && !is_safe_to_analyze(sql) {
            return Err(AppError::Invalid(
                "Analyze runs the statement to time it, so it is only allowed for a plain SELECT. Use Explain without Analyze for this one.".into(),
            ));
        }
        match self {
            Db::Sqlite(p) => sqlite::explain(p, sql).await,
            Db::Postgres(p) => postgres::explain(p, sql, analyze).await,
            Db::MySql(p) => mysql::explain(p, sql, analyze).await,
            Db::Mongo(_) | Db::Redis(_) => Err(crate::db::not_sql()),
        }
    }
}

/// Why a statement deserves a second look before it runs, or `None`. DROP and
/// TRUNCATE remove data for good, and a DELETE or UPDATE with no WHERE of its
/// own touches every row. A WHERE in a comment, a string or a subquery is not
/// its own.
pub fn destructive_reason(driver: Driver, sql: &str) -> Option<&'static str> {
    // MySQL runs or skips the inside of `/*! … */` by its version, and a
    // skipped one can hold quotes and comment marks that change how everything
    // after it reads. So it is not parsed: any of the words is enough.
    if driver == Driver::Mysql
        && (sql.contains("/*!") || sql.contains("/*M!"))
        && sql
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            // A version number may be stuck to the word: `/*!50000DROP`.
            .map(|w| w.trim_start_matches(|c: char| c.is_ascii_digit()))
            .any(|w| CHANGING.iter().any(|v| w.eq_ignore_ascii_case(v)))
    {
        return Some("A /*! */ comment hides what this statement will change or remove.");
    }
    words::statements(driver, sql)
        .iter()
        .find_map(|s| destructive_statement(driver, s))
}

const CHANGING: &[&str] = &["DELETE", "UPDATE", "DROP", "TRUNCATE"];

fn destructive_statement(driver: Driver, tokens: &[Token]) -> Option<&'static str> {
    let word = |t: &Token| match t {
        Token::Word(w) => Some(w.clone()),
        _ => None,
    };
    match tokens.iter().find_map(word).as_deref() {
        Some("DROP") => return Some("DROP removes the object and everything in it for good."),
        Some("TRUNCATE") => return Some("TRUNCATE empties the table for good."),
        // PostgreSQL's DO is code, which can build its statements as it runs.
        Some("DO") if driver == Driver::Postgres => {
            return Some("A DO block runs code that can change or remove data.");
        }
        Some("ALTER") if drops_data(tokens) => {
            return Some("This DROP removes a column or partition and the data in it for good.");
        }
        _ => {}
    }
    let is = |t: &Token, w: &str| matches!(t, Token::Word(x) if x == w);
    if tokens.iter().any(|t| is(t, "MERGE"))
        && tokens
            .windows(2)
            .any(|p| is(&p[0], "THEN") && is(&p[1], "DELETE"))
    {
        return Some("This MERGE deletes rows.");
    }
    for (i, token) in tokens.iter().enumerate() {
        let Token::Word(verb) = token else { continue };
        let reason = match verb.as_str() {
            "DELETE" => "This DELETE has no WHERE, so it removes every row.",
            "UPDATE" => "This UPDATE has no WHERE, so it changes every row.",
            _ => continue,
        };
        // Only where a statement can start, which leaves out FOR UPDATE,
        // ON DELETE, DO UPDATE and privilege lists.
        let starts = match i.checked_sub(1).map(|p| &tokens[p]) {
            None | Some(Token::Open | Token::Close) => true,
            Some(Token::Word(w)) => ["ANALYZE", "ANALYSE", "VERBOSE"].contains(&w.as_str()),
            _ => false,
        };
        if starts && !has_own_where(&tokens[i + 1..]) {
            return Some(reason);
        }
    }
    None
}

/// Whether an `ALTER TABLE` drops something that holds data. What else `DROP`
/// can name in one (a constraint, an index, a default) loses none.
fn drops_data(tokens: &[Token]) -> bool {
    const KEEPS_DATA: &[&str] = &[
        "CONSTRAINT",
        "INDEX",
        "KEY",
        "PRIMARY",
        "FOREIGN",
        "CHECK",
        "DEFAULT",
        "NOT",
        "IDENTITY",
        "EXPRESSION",
    ];
    matches!(tokens.get(1), Some(Token::Word(w)) if w == "TABLE")
        && tokens.windows(2).any(|p| {
            matches!(&p[0], Token::Word(w) if w == "DROP")
                && !matches!(&p[1], Token::Word(w) if KEEPS_DATA.contains(&w.as_str()))
        })
}

/// Whether a condition is one of the usual ways of saying "every row".
fn always_true(tokens: &[Token]) -> bool {
    let mut depth = 0usize;
    let end = tokens
        .iter()
        .position(|t| match t {
            Token::Open => {
                depth += 1;
                false
            }
            Token::Close if depth == 0 => true,
            Token::Close => {
                depth -= 1;
                false
            }
            Token::Word(w) => depth == 0 && ["RETURNING", "ORDER", "LIMIT"].contains(&w.as_str()),
            _ => false,
        })
        .unwrap_or(tokens.len());
    let mut condition = &tokens[..end];
    while let [Token::Open, inside @ .., Token::Close] = condition {
        condition = inside;
    }
    match condition {
        [Token::Word(w)] => w == "TRUE" || w == "1",
        [Token::Word(a), Token::Other, Token::Word(b)] => {
            a == b && a.chars().all(|c| c.is_ascii_digit())
        }
        _ => false,
    }
}

/// Whether a WHERE follows at the same depth of brackets, before they close.
fn has_own_where(tokens: &[Token]) -> bool {
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Token::Open => depth += 1,
            Token::Close if depth == 0 => return false,
            Token::Close => depth -= 1,
            Token::Word(w) if depth == 0 && w == "WHERE" => {
                return !always_true(&tokens[i + 1..]);
            }
            _ => {}
        }
    }
    false
}

/// Why a statement may not run on a read-only source, or `None` if it may.
///
/// The database's own read-only setting is only a session default that a
/// console can undo (`SET ...`, `BEGIN READ WRITE`), so the app refuses
/// anything that is not plainly a read: one statement, starting with SELECT,
/// VALUES, TABLE, SHOW, DESCRIBE or EXPLAIN (not EXPLAIN ANALYZE, which runs
/// the statement), or WITH that holds no write keyword. `INTO` is refused
/// because `SELECT ... INTO` creates a table or, in MySQL, writes a file.
/// It reads words, not quotes, so a write word inside a string also refuses.
pub fn read_only_violation(sql: &str) -> Option<&'static str> {
    if !is_single_statement(sql) {
        return Some("A read-only data source runs one statement at a time");
    }
    // PostgreSQL ends a `--` comment at a carriage return and MySQL does not,
    // so where a lone one stands, the first word cannot be told.
    if sql.replace("\r\n", "\n").contains('\r') {
        return Some("A read-only data source does not accept a lone carriage return");
    }
    // Databases disagree about block comments (MySQL runs the inside of
    // `/*! ... */`, PostgreSQL nests them), so none are accepted here; `--`
    // comments are read the same by a statement's first word either way.
    if sql.contains("/*") {
        return Some("A read-only data source does not accept /* */ comments; use -- instead");
    }
    // U&"..." can spell a function name with escapes that the word check cannot read.
    if sql.to_ascii_uppercase().contains("U&") {
        return Some("A read-only data source does not accept Unicode-escaped names");
    }
    let first = leading_keyword(sql);
    let words: Vec<String> = sql
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_uppercase())
        .collect();
    let has = |names: &[&str]| words.iter().any(|w| names.contains(&w.as_str()));
    const WRITES: &[&str] = &[
        "INSERT", "UPDATE", "DELETE", "MERGE", "UPSERT", "CREATE", "ALTER", "DROP", "TRUNCATE",
        "GRANT", "REVOKE", "CALL", "COPY", "DO", "LOCK", "VACUUM", "REINDEX", "SET",
    ];
    // Functions that act on the server or the session rather than on tables,
    // by name and by family. The READ ONLY transaction every statement runs in
    // is the real barrier; a database role without write rights is the firm one.
    const EXACT: &[&str] = &[
        "SET_CONFIG",
        "LOAD_FILE",
        "QUERY_TO_XML",
        "QUERY_TO_XMLSCHEMA",
        "QUERY_TO_XML_AND_XMLSCHEMA",
        "CURSOR_TO_XML",
        "CURSOR_TO_XMLSCHEMA",
        // These run a query given to them as text.
        "TS_STAT",
        "TS_REWRITE",
    ];
    const FAMILIES: &[&str] = &[
        "DBLINK",
        "LO_",
        "PG_READ_",
        "PG_LS_",
        "PG_TERMINATE",
        "PG_CANCEL",
        "PG_RELOAD",
        "PG_ROTATE",
        "PG_DROP_",
        "PG_CREATE_",
        "PG_PROMOTE",
        "PG_WAL_",
        "PG_SWITCH_",
        "PG_START_",
        "PG_STOP_",
        "PG_LOGICAL_",
        "PG_REPLICATION_",
        "PG_COPY_",
        "PG_BACKUP_",
        "PG_STAT_RESET",
    ];
    if words
        .iter()
        .any(|w| EXACT.contains(&w.as_str()) || FAMILIES.iter().any(|f| w.starts_with(f)))
    {
        return Some(
            "A read-only data source cannot call a function that changes the server or the session",
        );
    }
    match first.as_str() {
        "SELECT" | "VALUES" | "TABLE" | "SHOW" | "DESCRIBE" | "DESC" => {
            has(&["INTO"]).then_some("A read-only data source cannot run SELECT ... INTO")
        }
        "EXPLAIN" => has(&["ANALYZE", "ANALYSE"])
            .then_some(
                "A read-only data source cannot run EXPLAIN ANALYZE, which runs the statement",
            )
            .or_else(|| {
                has(WRITES).then_some(
                    "A read-only data source cannot explain a statement that changes data",
                )
            }),
        "WITH" => (has(WRITES) || has(&["INTO"]))
            .then_some("A read-only data source cannot run a WITH query that changes data"),
        _ => Some(
            "A read-only data source only runs SELECT, SHOW, DESCRIBE, EXPLAIN, VALUES, TABLE and WITH queries",
        ),
    }
}

/// Whether a later page of this statement's rows may be fetched by running it
/// again: the same plain read that is safe to run for timing.
pub fn can_page(sql: &str) -> bool {
    is_safe_to_analyze(sql)
}

#[cfg(test)]
#[path = "../../tests/unit/db/detail.rs"]
mod tests;
