//! MySQL, without any outside tool: the server's own `SHOW CREATE` for
//! definitions, and rows it writes as literals. Read on one connection inside a
//! consistent snapshot. The script is for the `mysql` client (`DELIMITER`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::StreamExt;
use sqlx::mysql::{MySqlPool, MySqlPoolOptions, MySqlRow};
use sqlx::{AssertSqlSafe, Row};

use crate::connection::config::Driver;
use crate::db::detail::mysql::table_ddl;
use crate::db::detail::{DdlOptions, Grant, grant_statements, is_plain_grantee};
use crate::db::drivers::mysql::quote_ident;
use crate::db::quote::literal;
use crate::error::{AppError, AppResult};
use crate::transfer::schema_export::data::Inserts;
use crate::transfer::schema_export::output::Output;
use crate::transfer::schema_export::sqlite::in_dependency_order;
use crate::transfer::schema_export::{ExportRequest, ObjectKind};

const SESSION: &str =
    "SET NAMES utf8mb4; SET time_zone = '+00:00'; SET sql_mode = ''; SET max_execution_time = 0";
/// What the script sets before anything else, and returns to after a routine.
const SCRIPT_MODE: &str = "SET sql_mode = 'NO_AUTO_VALUE_ON_ZERO';\n";

/// A text column. `information_schema` sends some as binary.
fn text(row: &MySqlRow, i: usize) -> AppResult<Option<String>> {
    Ok(row
        .try_get_unchecked::<Option<Vec<u8>>, _>(i)?
        .map(|b| String::from_utf8_lossy(&b).into_owned()))
}

fn required(row: &MySqlRow, i: usize) -> AppResult<String> {
    Ok(text(row, i)?.unwrap_or_default())
}

async fn about(pool: &MySqlPool, sql: &str, schema: &str) -> AppResult<Vec<MySqlRow>> {
    Ok(sqlx::query(AssertSqlSafe(sql.to_string()))
        .bind(schema)
        .fetch_all(pool)
        .await?)
}

/// `SHOW …` statements only run over the text protocol.
async fn show(pool: &MySqlPool, sql: String) -> AppResult<Vec<MySqlRow>> {
    Ok(sqlx::raw_sql(AssertSqlSafe(sql)).fetch_all(pool).await?)
}

/// The statement without its `DEFINER=user@host`, so it loads where that
/// account does not exist. Text inside quotes is never changed.
pub fn strip_definer(sql: &str) -> String {
    let mut quote = None;
    for (i, c) in sql.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if matches!(c, '\'' | '"' | '`') => quote = Some(c),
            None if sql[i..].starts_with("DEFINER=") => {
                let account = &sql[i + "DEFINER=".len()..];
                let end = account_end(account);
                let rest = account[end..].strip_prefix(' ').unwrap_or(&account[end..]);
                return format!("{}{rest}", &sql[..i]);
            }
            None => {}
        }
    }
    sql.to_string()
}

/// The length of `` `user`@`host` `` or `CURRENT_USER` at the start of `s`.
/// What follows may be the end of a comment, with no space before it.
fn account_end(s: &str) -> usize {
    if let Some(rest) = s.strip_prefix("CURRENT_USER") {
        return s.len() - rest.strip_prefix("()").unwrap_or(rest).len();
    }
    // A name in backticks, where `` `` `` is one backtick, or a bare word.
    let name = |from: usize| {
        let mut chars = s[from..].char_indices().peekable();
        if chars.next_if(|&(_, c)| c == '`').is_none() {
            return from
                + s[from..]
                    .find(|c: char| c.is_whitespace() || c == '@' || c == '*')
                    .unwrap_or(s.len() - from);
        }
        while let Some((i, c)) = chars.next() {
            if c == '`' && chars.next_if(|&(_, n)| n == '`').is_none() {
                return from + i + 1;
            }
        }
        s.len()
    };
    let user = name(0);
    if s[user..].starts_with('@') {
        name(user + 1)
    } else {
        user
    }
}

/// Whether the account's grants let it see every object of one sort.
async fn may_see(
    pool: &MySqlPool,
    schema: &str,
    privileges: &[&str],
    global_only: bool,
) -> AppResult<bool> {
    let database = format!("ON {}.*", quote_ident(schema));
    for row in show(pool, "SHOW GRANTS".into()).await? {
        let grant = required(&row, 0)?.replace('\\', "");
        let Some((held, on)) = grant.split_once(" ON ") else {
            continue;
        };
        let applies = on.starts_with("*.*") || (!global_only && grant.contains(&database));
        if applies
            && (held.contains("ALL PRIVILEGES")
                || privileges.iter().any(|p| {
                    held.trim_start_matches("GRANT ")
                        .split(',')
                        .any(|h| h.trim() == *p)
                }))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `(view, database.function)` for every call a view of `schema` makes into one
/// of `databases`. MySQL keeps no list of them, so they are read from the
/// definitions, where it writes them as `` `db`.`name`( ``.
async fn view_calls(
    pool: &MySqlPool,
    schema: &str,
    databases: &[String],
) -> AppResult<std::collections::btree_set::IntoIter<(String, String)>> {
    let views = "SELECT TABLE_NAME, VIEW_DEFINITION FROM information_schema.VIEWS WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME";
    let mut found = std::collections::BTreeSet::new();
    for r in about(pool, views, schema).await? {
        let (view, definition) = (required(&r, 0)?, required(&r, 1)?);
        for database in databases {
            for after in definition
                .split(&format!("{}.`", quote_ident(database)))
                .skip(1)
            {
                if let Some((name, rest)) = after.split_once('`')
                    && rest.starts_with('(')
                {
                    found.insert((view.clone(), format!("{database}.{name}")));
                }
            }
        }
    }
    Ok(found.into_iter())
}

/// What the database holds, or may hold, that the script will not rebuild.
pub async fn unsupported(pool: &MySqlPool, schema: &str) -> AppResult<Vec<String>> {
    let mut found = Vec::new();
    let keys = "SELECT DISTINCT CONSTRAINT_NAME, TABLE_NAME, REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME FROM information_schema.KEY_COLUMN_USAGE \
         WHERE TABLE_SCHEMA = ? AND REFERENCED_TABLE_SCHEMA <> TABLE_SCHEMA";
    for r in about(pool, keys, schema).await? {
        found.push(format!(
            "the table {}.{} that foreign key {} on {} points to",
            required(&r, 2)?,
            required(&r, 3)?,
            required(&r, 0)?,
            required(&r, 1)?
        ));
    }
    let reached = "SELECT DISTINCT TABLE_SCHEMA, TABLE_NAME, VIEW_NAME FROM information_schema.VIEW_TABLE_USAGE WHERE VIEW_SCHEMA = ? AND TABLE_SCHEMA <> VIEW_SCHEMA";
    for r in about(pool, reached, schema).await? {
        found.push(format!(
            "{}.{}, in another database, which view {} uses",
            required(&r, 0)?,
            required(&r, 1)?,
            required(&r, 2)?
        ));
    }
    let mut others = Vec::new();
    for r in about(
        pool,
        "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME <> ?",
        schema,
    )
    .await?
    {
        others.push(required(&r, 0)?);
    }
    for (view, function) in view_calls(pool, schema, &others).await? {
        found.push(format!(
            "{function}, in another database, which view {view} uses"
        ));
    }
    // Objects an account has no right to are not even listed for it.
    if !may_see(pool, schema, &["SELECT", "SHOW_ROUTINE"], true).await? {
        found.push("any stored routine this account cannot see".into());
    }
    if !may_see(pool, schema, &["TRIGGER"], false).await? {
        found.push("triggers, which this account may not see".into());
    }
    if !may_see(pool, schema, &["EVENT"], false).await? {
        found.push("events, which this account may not see".into());
    }
    Ok(found)
}

/// Which kinds use which in this database.
pub async fn needs(pool: &MySqlPool, schema: &str) -> AppResult<Vec<(ObjectKind, ObjectKind)>> {
    let mut found = Vec::new();
    let tables = "SELECT 1 FROM information_schema.VIEW_TABLE_USAGE u JOIN information_schema.TABLES t \
         ON t.TABLE_SCHEMA = u.TABLE_SCHEMA AND t.TABLE_NAME = u.TABLE_NAME AND t.TABLE_TYPE <> 'VIEW' WHERE u.VIEW_SCHEMA = ? LIMIT 1";
    if !about(pool, tables, schema).await?.is_empty() {
        found.push((ObjectKind::Views, ObjectKind::Tables));
    }
    if view_calls(pool, schema, &[schema.to_string()])
        .await?
        .next()
        .is_some()
    {
        found.push((ObjectKind::Views, ObjectKind::Functions));
    }
    let triggers = "SELECT 1 FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = ? LIMIT 1";
    if !about(pool, triggers, schema).await?.is_empty() {
        found.push((ObjectKind::Triggers, ObjectKind::Tables));
    }
    Ok(found)
}

pub async fn counts(pool: &MySqlPool, schema: &str) -> AppResult<Vec<(ObjectKind, u64)>> {
    let mut found = Vec::new();
    for (kind, sql) in [
        (
            ObjectKind::Tables,
            "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_TYPE <> 'VIEW'",
        ),
        (
            ObjectKind::Views,
            "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_TYPE = 'VIEW'",
        ),
        (
            ObjectKind::Functions,
            "SELECT COUNT(*) FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = ?",
        ),
        (
            ObjectKind::Triggers,
            "SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = ?",
        ),
        (
            ObjectKind::Events,
            "SELECT COUNT(*) FROM information_schema.EVENTS WHERE EVENT_SCHEMA = ?",
        ),
    ] {
        let count: i64 = sqlx::query(sql)
            .bind(schema)
            .fetch_one(pool)
            .await?
            .try_get(0)?;
        found.push((kind, count.unsigned_abs()));
    }
    // Always a choice: there is something to own.
    found.push((ObjectKind::Grants, 1));
    Ok(found)
}

/// Every routine as `(PROCEDURE or FUNCTION, name)`.
pub async fn routines(pool: &MySqlPool, schema: &str) -> AppResult<Vec<(String, String)>> {
    let sql = "SELECT ROUTINE_NAME, ROUTINE_TYPE FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = ? ORDER BY ROUTINE_TYPE, ROUTINE_NAME";
    about(pool, sql, schema)
        .await?
        .iter()
        .map(|r| {
            let kind = if required(r, 1)? == "PROCEDURE" {
                "PROCEDURE"
            } else {
                "FUNCTION"
            };
            Ok((kind.to_string(), required(r, 0)?))
        })
        .collect()
}

/// The database's views, then its tables.
pub async fn names(pool: &MySqlPool, schema: &str) -> AppResult<(Vec<String>, Vec<String>)> {
    let sql = "SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME";
    let (mut views, mut tables) = (Vec::new(), Vec::new());
    for r in about(pool, sql, schema).await? {
        let name = required(&r, 0)?;
        if required(&r, 1)? == "VIEW" {
            views.push(name);
        } else {
            tables.push(name);
        }
    }
    Ok((views, tables))
}

pub async fn create_database(pool: &MySqlPool, schema: &str) -> AppResult<String> {
    let rows = show(
        pool,
        format!("SHOW CREATE DATABASE {}", quote_ident(schema)),
    )
    .await
    .map_err(|_| AppError::Invalid(format!("There is no database named {schema}")))?;
    let row = rows
        .first()
        .ok_or_else(|| AppError::Invalid(format!("There is no database named {schema}")))?;
    Ok(required(row, 1)?.replacen("CREATE DATABASE ", "CREATE DATABASE IF NOT EXISTS ", 1))
}

/// `table.column` of every `FLOAT`.
pub async fn float_columns(pool: &MySqlPool, schema: &str) -> AppResult<Vec<String>> {
    let sql = "SELECT CONCAT(c.TABLE_NAME, '.', c.COLUMN_NAME) FROM information_schema.COLUMNS c JOIN information_schema.TABLES t \
         ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME \
         WHERE c.TABLE_SCHEMA = ? AND c.DATA_TYPE = 'float' AND t.TABLE_TYPE <> 'VIEW' ORDER BY 1";
    about(pool, sql, schema)
        .await?
        .iter()
        .map(|r| required(r, 0))
        .collect()
}

/// Fail on a chosen routine, trigger or event whose body the `mysql` client
/// would read its own commands from, whoever writes the script.
pub async fn check_client_commands(pool: &MySqlPool, req: &ExportRequest) -> AppResult<()> {
    let schema = req.schema.as_str();
    if !req.structure() {
        return Ok(());
    }
    let mut chosen = Vec::new();
    if req.wants(ObjectKind::Functions) {
        for (kind, name) in routines(pool, schema).await? {
            chosen.push((
                if kind == "PROCEDURE" {
                    "PROCEDURE"
                } else {
                    "FUNCTION"
                },
                name,
                2,
            ));
        }
    }
    for (object, column, table) in [
        (ObjectKind::Triggers, "TRIGGER", "TRIGGERS"),
        (ObjectKind::Events, "EVENT", "EVENTS"),
    ] {
        if req.wants(object) {
            let sql = format!(
                "SELECT {column}_NAME FROM information_schema.{table} WHERE {column}_SCHEMA = ?"
            );
            for r in about(pool, &sql, schema).await? {
                chosen.push((
                    column,
                    required(&r, 0)?,
                    if column == "EVENT" { 3 } else { 2 },
                ));
            }
        }
    }
    for (kind, name, body) in chosen {
        delimited(&stored(pool, kind, schema, &name, 1, body).await?, false)?;
    }
    Ok(())
}

pub async fn export(pool: &MySqlPool, req: &ExportRequest, out: &mut Output) -> AppResult<()> {
    // A replacement connection would be outside the transaction, so there is
    // only ever the one.
    let connected = Arc::new(AtomicBool::new(false));
    let one = MySqlPoolOptions::new()
        .max_connections(1)
        .test_before_acquire(false)
        .max_lifetime(None)
        .idle_timeout(None)
        .after_connect(move |conn, _| {
            let again = connected.swap(true, Ordering::SeqCst);
            Box::pin(async move {
                if again {
                    return Err(sqlx::Error::Protocol(
                        "the export's connection was lost".into(),
                    ));
                }
                sqlx::raw_sql(SESSION).execute(conn).await?;
                Ok(())
            })
        })
        .connect_with((*pool.connect_options()).clone())
        .await?;
    // One connection, so this snapshot covers every read that follows.
    let done = match sqlx::raw_sql("START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY")
        .execute(&one)
        .await
    {
        Ok(_) => write(&one, req, out).await,
        Err(e) => Err(e.into()),
    };
    one.close().await;
    done
}

struct Stored {
    name: String,
    /// An event's times are read in this zone.
    zone: Option<String>,
    /// The mode it was written under; it can mean something else under another.
    mode: String,
    sql: String,
}

/// The `SHOW CREATE` of one routine, trigger or event.
async fn stored(
    pool: &MySqlPool,
    kind: &str,
    schema: &str,
    name: &str,
    mode: usize,
    body: usize,
) -> AppResult<Stored> {
    let rows = show(
        pool,
        format!(
            "SHOW CREATE {kind} {}.{}",
            quote_ident(schema),
            quote_ident(name)
        ),
    )
    .await?;
    let row = rows.first().ok_or_else(|| {
        AppError::Invalid(format!("Could not read the {} {name}", kind.to_lowercase()))
    })?;
    let sql = text(row, body)?.ok_or_else(|| {
        AppError::Invalid(format!(
            "This account is not allowed to read the {} {name}, so the export would be missing it. Use an account that can, or untick it.",
            kind.to_lowercase()
        ))
    })?;
    Ok(Stored {
        name: name.to_string(),
        zone: if kind == "EVENT" { text(row, 2)? } else { None },
        mode: required(row, mode)?,
        sql,
    })
}

/// Whether the `mysql` client would read part of `sql` as its own command:
/// a backslash outside a string (it runs `\\!` even inside `/*!` and `/*+`
/// comments), or the word `delimiter`. Text it would leave open
/// counts too.
pub fn client_would_obey(sql: &str, mode: &str) -> bool {
    let escapes = !mode.contains("NO_BACKSLASH_ESCAPES");
    // Double quotes then hold names, and clients differ over a backslash in one.
    let ansi = mode.contains("ANSI_QUOTES");
    let mut chars = sql.char_indices().peekable();
    let mut quote = None;
    // Inside `/*!`, which is read as SQL.
    let mut special = false;
    while let Some((i, c)) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' && q == '"' && ansi {
                return true;
            }
            if c == '\\' && escapes && q != '`' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            continue;
        }
        let rest = &sql[i..];
        // The client takes `delimiter` as its own command wherever it stands.
        if rest
            .get(..9)
            .is_some_and(|w| w.eq_ignore_ascii_case("delimiter"))
            && rest[9..].chars().next().is_none_or(char::is_whitespace)
        {
            return true;
        }
        // The client's idea of a space after `--`.
        let spaced = |n: char| n.is_ascii_whitespace() || n == '\u{b}';
        match c {
            '\\' => return true,
            '\'' | '"' | '`' => quote = Some(c),
            '*' if special && rest.starts_with("*/") => {
                special = false;
                chars.next();
            }
            '#' => while chars.next_if(|&(_, n)| n != '\n').is_some() {},
            '-' if rest.starts_with("--") && rest[2..].chars().next().is_none_or(spaced) => {
                while chars.next_if(|&(_, n)| n != '\n').is_some() {}
            }
            // Comments inside comments end at different places for each reader.
            '/' if special && rest.starts_with("/*") => return true,
            '/' if rest.starts_with("/*!") => {
                special = true;
                chars.next();
            }
            '/' if rest.starts_with("/*") => {
                let Some(end) = rest[2..].find("*/") else {
                    return true;
                };
                // A hint may or may not be read for strings, so it may hold neither.
                if rest.starts_with("/*+") && rest[..end + 2].contains(['\\', '\'', '"', '`']) {
                    return true;
                }
                let after = i + end + 4;
                while chars.next_if(|&(n, _)| n < after).is_some() {}
            }
            _ => {}
        }
    }
    quote.is_some() || special
}

/// A body holds `;`, so the client is given a delimiter the body does not.
fn delimited(s: &Stored, keep_definer: bool) -> AppResult<String> {
    if client_would_obey(&s.sql, &s.mode) {
        return Err(AppError::Invalid(format!(
            "{} holds text the mysql client would run as its own command (a backslash outside a string, or the word \"delimiter\"), so it was not exported. Change it, or untick its kind.",
            s.name
        )));
    }
    let sql = if keep_definer {
        s.sql.clone()
    } else {
        strip_definer(&s.sql)
    };
    let mut delimiter = ";;".to_string();
    while sql.contains(&delimiter) || sql.ends_with(';') && delimiter.starts_with(';') {
        delimiter = format!("${delimiter}$");
    }
    let mut script = format!(
        "\nSET sql_mode = {};\nDELIMITER {delimiter}\n{sql}\n{delimiter}\nDELIMITER ;\n{SCRIPT_MODE}",
        literal(Driver::Mysql, &s.mode)
    );
    if let Some(zone) = &s.zone {
        script = format!(
            "\nSET time_zone = {};{script}SET time_zone = '+00:00';\n",
            literal(Driver::Mysql, zone)
        );
    }
    Ok(script)
}

/// The `SELECT` expression that gives a column's value as a literal.
fn literal_of(column: &str, data_type: &str) -> String {
    let c = quote_ident(column);
    match data_type {
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "geometry"
        | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
        | "multipolygon" | "geomcollection" | "geometrycollection" | "vector" => {
            format!("IF({c} IS NULL, 'NULL', CONCAT('X''', HEX({c}), ''''))")
        }
        "bit" => format!("IF({c} IS NULL, 'NULL', CONCAT('b''', BIN({c}), ''''))"),
        // A FLOAT shows only six digits; as a DOUBLE it is exact.
        "float" => format!("QUOTE({c} * 1e0)"),
        _ => format!("QUOTE({c})"),
    }
}

async fn rows_of(pool: &MySqlPool, schema: &str, table: &str, out: &mut Output) -> AppResult<()> {
    let mut names = Vec::new();
    let mut literals = Vec::new();
    let columns = sqlx::query(
        "SELECT COLUMN_NAME, DATA_TYPE, EXTRA FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await?;
    for r in &columns {
        let extra = required(r, 2)?.to_ascii_uppercase();
        // Generated columns are worked out again on load.
        if extra.contains("VIRTUAL GENERATED") || extra.contains("STORED GENERATED") {
            continue;
        }
        let name = required(r, 0)?;
        literals.push(literal_of(&name, &required(r, 1)?.to_ascii_lowercase()));
        names.push(quote_ident(&name));
    }
    if names.is_empty() {
        return Ok(());
    }
    let mut inserts = Inserts::new(format!(
        "INSERT INTO {} ({}) VALUES ",
        quote_ident(table),
        names.join(", ")
    ));
    let sql = format!(
        "SELECT {} FROM {}.{}",
        literals.join(", "),
        quote_ident(schema),
        quote_ident(table)
    );
    let mut stream = sqlx::raw_sql(AssertSqlSafe(sql)).fetch(pool);
    while let Some(row) = stream.next().await {
        let row = row?;
        let values = (0..names.len())
            .map(|i| {
                text(&row, i)?.ok_or_else(|| {
                    AppError::Invalid(format!(
                        "A value in {table} is too large for the server to write out (max_allowed_packet)"
                    ))
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        inserts.row(&values, out)?;
    }
    inserts.flush(out)
}

/// Grants on the database, on single columns and on single routines, leaving
/// out what a table's own statements already grant. Accounts that are not a
/// plain `'user'@'host'` are named instead of written.
async fn other_grants(pool: &MySqlPool, req: &ExportRequest) -> AppResult<String> {
    let schema = req.schema.as_str();
    let grant = |r: &MySqlRow| -> AppResult<Grant> {
        Ok(Grant {
            grantee: required(r, 0)?,
            privilege: required(r, 1)?,
            grantable: required(r, 2)? == "YES",
        })
    };
    let mut wanted: std::collections::BTreeMap<String, Vec<Grant>> = Default::default();
    // The server may hold the name with its wildcard characters escaped. It is
    // written back as held: unescaped, `_` and `%` would match other databases.
    let escaped = schema.replace('_', "\\_").replace('%', "\\%");
    let whole = sqlx::query("SELECT GRANTEE, PRIVILEGE_TYPE, IS_GRANTABLE, TABLE_SCHEMA FROM information_schema.SCHEMA_PRIVILEGES WHERE TABLE_SCHEMA IN (?, ?)")
        .bind(schema)
        .bind(&escaped)
        .fetch_all(pool)
        .await?;
    for r in &whole {
        wanted
            .entry(format!("{}.*", quote_ident(&required(r, 3)?)))
            .or_default()
            .push(grant(r)?);
    }
    if req.wants(ObjectKind::Tables) {
        let columns = "SELECT GRANTEE, PRIVILEGE_TYPE, IS_GRANTABLE, TABLE_NAME, COLUMN_NAME FROM information_schema.COLUMN_PRIVILEGES \
             WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME, COLUMN_NAME";
        for r in about(pool, columns, schema).await? {
            let mut g = grant(&r)?;
            g.privilege = format!("{} ({})", g.privilege, quote_ident(&required(&r, 4)?));
            wanted
                .entry(quote_ident(&required(&r, 3)?))
                .or_default()
                .push(g);
        }
    }
    let mut script = String::new();
    if req.wants(ObjectKind::Functions) {
        // Only the server's own table lists these, and reading it takes a right.
        let routines = "SELECT CONCAT(QUOTE(User), '@', QUOTE(Host)), CAST(Proc_priv AS CHAR), Routine_name, CAST(Routine_type AS CHAR) \
             FROM mysql.procs_priv WHERE Db = IF(@@lower_case_table_names = 0, ?, LOWER(?)) ORDER BY Routine_name, User, Host";
        match sqlx::query(routines)
            .bind(schema)
            .bind(schema)
            .fetch_all(pool)
            .await
        {
            Ok(rows) => {
                for r in rows {
                    let (grantee, held) = (required(&r, 0)?, required(&r, 1)?);
                    let kind = if required(&r, 3)? == "PROCEDURE" {
                        "PROCEDURE"
                    } else {
                        "FUNCTION"
                    };
                    let on = format!("{kind} {}", quote_ident(&required(&r, 2)?));
                    for privilege in held.split(',').filter(|p| !p.is_empty() && *p != "Grant") {
                        wanted.entry(on.clone()).or_default().push(Grant {
                            grantee: grantee.clone(),
                            privilege: privilege.to_ascii_uppercase(),
                            grantable: held.split(',').any(|p| p == "Grant"),
                        });
                    }
                }
            }
            Err(_) => script.push_str(
                "-- Not included: grants on single routines (this account may not list them)\n",
            ),
        }
    }
    for (on, grants) in wanted {
        let (plain, odd): (Vec<Grant>, Vec<Grant>) = grants
            .into_iter()
            .partition(|g| is_plain_grantee(&g.grantee));
        if !odd.is_empty() {
            script.push_str(&format!(
                "-- Not included: grants on {} to accounts with unusual names\n",
                on.replace(['\r', '\n'], " ")
            ));
        }
        for statement in grant_statements(&on, &plain) {
            script.push_str(&statement);
            script.push('\n');
        }
    }
    Ok(script)
}

async fn write(pool: &MySqlPool, req: &ExportRequest, out: &mut Output) -> AppResult<()> {
    let schema = req.schema.as_str();
    let create = create_database(pool, schema).await?;
    let grants = req.wants(ObjectKind::Grants);

    let (views, tables) = names(pool, schema).await?;
    let want_tables = req.wants(ObjectKind::Tables);

    out.write("-- RecordPro schema export (MySQL, built in). Load with: mysql --binary-mode < this-file\n")?;
    if req.structure() && !grants {
        out.write("-- Warning: triggers and events run as the account that loads this script; views and routines run as their caller.\n")?;
    }
    for what in unsupported(pool, schema).await? {
        out.write(&format!(
            "-- Not included: {}\n",
            what.replace(['\r', '\n'], " ")
        ))?;
    }
    if !req.structure() {
        out.write("-- Data only: triggers already in the target run as rows are added.\n")?;
    }
    out.write("\nSET NAMES utf8mb4;\nSET time_zone = '+00:00';\n")?;
    out.write(SCRIPT_MODE)?;
    out.write("SET FOREIGN_KEY_CHECKS = 0;\n")?;
    if req.structure() {
        out.write(&format!("{create};\n"))?;
    }
    out.write(&format!("USE {};\n", quote_ident(schema)))?;

    let options = DdlOptions {
        qualify: false,
        grants,
        ..DdlOptions::default()
    };
    if req.structure() && want_tables {
        for name in &tables {
            out.check_cancelled()?;
            out.object(name);
            let ddl = table_ddl(pool, schema, name, options).await?;
            out.write(&format!("\n{ddl}"))?;
        }
    }
    if req.data() && want_tables {
        for name in &tables {
            out.object(name);
            rows_of(pool, schema, name, out).await?;
        }
    }
    if req.structure() {
        // Routines first: views may call them.
        if req.wants(ObjectKind::Functions) {
            for (kind, name) in routines(pool, schema).await? {
                let kind = if kind == "PROCEDURE" {
                    "PROCEDURE"
                } else {
                    "FUNCTION"
                };
                out.object(&name);
                let found = stored(pool, kind, schema, &name, 1, 2).await?;
                out.write(&delimited(&found, grants)?)?;
                if !grants {
                    out.write(&format!(
                        "ALTER {kind} {} SQL SECURITY INVOKER;\n",
                        quote_ident(&name)
                    ))?;
                }
            }
        }
        if req.wants(ObjectKind::Views) {
            let mut made = Vec::new();
            for name in &views {
                let ddl = table_ddl(pool, schema, name, options).await?;
                // The clause comes before the view's query, so the first one is it.
                let ddl = if grants {
                    ddl
                } else {
                    strip_definer(&ddl).replacen("SQL SECURITY DEFINER", "SQL SECURITY INVOKER", 1)
                };
                made.push((name.clone(), ddl));
            }
            for (name, ddl) in in_dependency_order(made) {
                out.object(&name);
                out.write(&format!("\n{ddl}"))?;
            }
        }
        if req.wants(ObjectKind::Triggers) {
            let triggers = "SELECT TRIGGER_NAME, EVENT_OBJECT_TABLE FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = ? \
                 ORDER BY EVENT_OBJECT_TABLE, ACTION_TIMING, EVENT_MANIPULATION, ACTION_ORDER";
            for r in about(pool, triggers, schema).await? {
                // A trigger cannot be made without its table.
                if !want_tables {
                    break;
                }
                let found = stored(pool, "TRIGGER", schema, &required(&r, 0)?, 1, 2).await?;
                out.object(&found.name);
                out.write(&delimited(&found, grants)?)?;
            }
        }
        if req.wants(ObjectKind::Events) {
            let events = "SELECT EVENT_NAME FROM information_schema.EVENTS WHERE EVENT_SCHEMA = ? ORDER BY EVENT_NAME";
            for r in about(pool, events, schema).await? {
                let found = stored(pool, "EVENT", schema, &required(&r, 0)?, 1, 3).await?;
                out.object(&found.name);
                out.write(&delimited(&found, grants)?)?;
            }
        }
    }
    if req.structure() && grants {
        // Last: what they are on has to exist.
        out.write(&format!("\n{}", other_grants(pool, req).await?))?;
    }
    out.write("\nSET FOREIGN_KEY_CHECKS = 1;\n")
}

#[cfg(test)]
#[path = "../../../tests/unit/transfer/schema_export/mysql.rs"]
pub(crate) mod tests;
