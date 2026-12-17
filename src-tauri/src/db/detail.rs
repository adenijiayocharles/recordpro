//! Table structure, DDL, relations and query plans: the read-only schema tools.

pub mod mysql;
pub mod plan;
pub mod postgres;
pub mod sqlite;

use serde::{Deserialize, Serialize};

use super::{Db, TableKind};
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

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TableDetail {
    pub schema: String,
    pub name: String,
    pub kind: TableKind,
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
}

impl Default for DdlOptions {
    fn default() -> Self {
        Self {
            indexes: true,
            comments: true,
            qualify: true,
        }
    }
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

/// Why a statement deserves a second look before it runs, or `None`. It reads
/// each `;`-separated piece: DROP and TRUNCATE remove data for good, and a
/// DELETE or UPDATE with no WHERE touches every row. It reads words, not
/// quotes, so it errs towards asking.
pub fn destructive_reason(sql: &str) -> Option<&'static str> {
    for piece in sql.split(';') {
        let first = leading_keyword(piece);
        let has_where = piece
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|w| w.eq_ignore_ascii_case("WHERE"));
        match first.as_str() {
            "DROP" => return Some("DROP removes the object and everything in it for good."),
            "TRUNCATE" => return Some("TRUNCATE empties the table for good."),
            "DELETE" if !has_where => {
                return Some("This DELETE has no WHERE, so it removes every row.");
            }
            "UPDATE" if !has_where => {
                return Some("This UPDATE has no WHERE, so it changes every row.");
            }
            _ => {}
        }
    }
    None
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
mod tests {
    use super::*;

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
            assert!(destructive_reason(sql).is_some(), "{sql}");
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
            assert_eq!(destructive_reason(sql), None, "{sql}");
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
}
