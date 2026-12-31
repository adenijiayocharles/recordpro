//! Routines on MySQL and MariaDB.

use futures_util::StreamExt;
use sqlx::mysql::{MySqlConnection, MySqlPool};
use sqlx::{AssertSqlSafe, Connection, Either, Row};

use super::text::{check_routine, or_replace, with_name};
use super::{
    ParamMode, Parameter, RoutineDetail, RoutineInfo, RoutineKind, RoutineRun, SaveOutcome,
    SavePlan,
};
use crate::connection::config::Driver;
use crate::db::QueryResult;
use crate::db::detail::mysql::text;
use crate::db::drivers::mysql::{
    SHOWN, quote_ident, result_columns, row_values, run_on, to_query_error,
};
use crate::db::quote::literal;
use crate::error::{AppError, AppResult};

fn kind_of(word: &str) -> RoutineKind {
    if word.eq_ignore_ascii_case("FUNCTION") {
        RoutineKind::Function
    } else {
        RoutineKind::Procedure
    }
}

/// The routines of one database that this user may know about.
pub async fn list(pool: &MySqlPool, schema: &str) -> AppResult<Vec<RoutineInfo>> {
    let rows = sqlx::query(
        "SELECT CAST(ROUTINE_NAME AS CHAR), CAST(ROUTINE_TYPE AS CHAR) FROM information_schema.ROUTINES \
         WHERE ROUTINE_SCHEMA = ? ORDER BY ROUTINE_NAME, ROUTINE_TYPE",
    )
    .bind(schema)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(RoutineInfo {
                name: text(r, 0)?.unwrap_or_default(),
                kind: kind_of(&text(r, 1)?.unwrap_or_default()),
            })
        })
        .collect()
}

/// The name as the server has it, for a routine it lists.
pub(super) async fn listed(
    pool: &MySqlPool,
    schema: &str,
    name: &str,
    kind: RoutineKind,
) -> AppResult<Option<String>> {
    let row = sqlx::query(
        "SELECT CAST(ROUTINE_NAME AS CHAR) FROM information_schema.ROUTINES \
         WHERE ROUTINE_SCHEMA = ? AND ROUTINE_NAME = ? AND ROUTINE_TYPE = ?",
    )
    .bind(schema)
    .bind(name)
    .bind(kind.sql())
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        Some(r) => text(&r, 0)?,
        None => None,
    })
}

pub async fn detail(
    pool: &MySqlPool,
    schema: &str,
    name: &str,
    kind: RoutineKind,
) -> AppResult<RoutineDetail> {
    let name = listed(pool, schema, name, kind).await?.ok_or_else(|| {
        AppError::Invalid(format!(
            "There is no {} called {name} in {schema}",
            kind.sql().to_lowercase()
        ))
    })?;
    // Columns: name, sql_mode, the statement, client character set, collation, database collation.
    let show = sqlx::raw_sql(AssertSqlSafe(format!(
        "SHOW CREATE {} {}.{}",
        kind.sql(),
        quote_ident(schema),
        quote_ident(&name)
    )))
    .fetch_one(pool)
    .await?;
    let rows = sqlx::query(
        "SELECT ORDINAL_POSITION, CAST(PARAMETER_MODE AS CHAR), CAST(PARAMETER_NAME AS CHAR), \
         CAST(DATA_TYPE AS CHAR), CAST(DTD_IDENTIFIER AS CHAR) FROM information_schema.PARAMETERS \
         WHERE SPECIFIC_SCHEMA = ? AND SPECIFIC_NAME = ? AND ROUTINE_TYPE = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(schema)
    .bind(&name)
    .bind(kind.sql())
    .fetch_all(pool)
    .await?;
    let mut parameters = Vec::new();
    let mut returns = None;
    for r in &rows {
        let type_label = text(r, 4)?.unwrap_or_default();
        // Position 0 is what a function returns.
        if r.try_get_unchecked::<i64, _>(0)? == 0 {
            returns = Some(type_label);
            continue;
        }
        parameters.push(Parameter {
            mode: match text(r, 1)?.as_deref() {
                Some("OUT") => ParamMode::Out,
                Some("INOUT") => ParamMode::Inout,
                _ => ParamMode::In,
            },
            name: text(r, 2)?.unwrap_or_default(),
            data_type: text(r, 3)?.unwrap_or_default().to_lowercase(),
            type_label,
        });
    }
    Ok(RoutineDetail {
        name,
        kind,
        definition: text(&show, 2)?,
        sql_mode: text(&show, 1)?.unwrap_or_default(),
        charset: text(&show, 3)?.unwrap_or_default(),
        collation: text(&show, 4)?.unwrap_or_default(),
        parameters,
        returns,
        gone: false,
    })
}

// ---- saving and dropping ----

fn invalid(why: impl Into<String>) -> AppError {
    AppError::Invalid(why.into())
}

fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", quote_ident(schema), quote_ident(name))
}

/// Why a statement failed, and whether the server said so or the answer was lost.
struct Failed {
    why: String,
    answered: bool,
}

/// One statement, sent as written.
async fn send(conn: &mut MySqlConnection, sql: &str) -> Result<(), Failed> {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .execute(conn)
        .await
        .map(|_| ())
        .map_err(|e| Failed {
            answered: matches!(e, sqlx::Error::Database(_)),
            why: e.to_string(),
        })
}

async fn single(conn: &mut MySqlConnection, sql: &'static str) -> AppResult<String> {
    let row = sqlx::raw_sql(sql).fetch_one(conn).await?;
    Ok(text(&row, 0)?.unwrap_or_default())
}

/// The account's name as it is. MySQL 8 keeps a non-ASCII one in `procs_priv`
/// with its UTF-8 bytes read as latin1, and a `GRANT` to that names nobody. When
/// accounts exist under both readings, neither is guessed.
async fn account_name(pool: &MySqlPool, stored: String, host: &str) -> AppResult<String> {
    if stored.is_ascii() {
        return Ok(stored);
    }
    let rows = sqlx::query(
        "SELECT CAST(User AS CHAR) FROM mysql.user WHERE Host = ? AND \
         (CAST(User AS BINARY) = CAST(? AS BINARY) OR \
         CAST(CONVERT(CONVERT(CAST(User AS BINARY) USING latin1) USING utf8mb4) AS BINARY) = CAST(? AS BINARY))",
    )
    .bind(host)
    .bind(&stored)
    .bind(&stored)
    .fetch_all(pool)
    .await
    // The name as stored may be another account's, so without them it is unknown.
    .map_err(|_| {
        invalid(format!(
            "A permission is held by {stored}, and this user cannot check which account that is"
        ))
    })?;
    match rows.as_slice() {
        [] => Ok(stored),
        [row] => Ok(text(row, 0)?.unwrap_or(stored)),
        _ => Err(invalid(format!(
            "A permission is held by {stored}, which could be either of two accounts"
        ))),
    }
}

/// The account of one permission, as a `GRANT` names it. MariaDB keeps a role
/// with no host, and is granted by name alone.
fn grantee(user: &str, host: &str, mariadb: bool) -> String {
    let user = literal(Driver::Mysql, user);
    if mariadb && host.is_empty() {
        user
    } else {
        format!("{user}@{}", literal(Driver::Mysql, host))
    }
}

/// The `GRANT`s that give back the permissions held on one routine.
pub(super) async fn grants(
    pool: &MySqlPool,
    schema: &str,
    name: &str,
    kind: RoutineKind,
) -> AppResult<Vec<String>> {
    let rows = sqlx::query(
        "SELECT CAST(User AS CHAR), CAST(Host AS CHAR), CAST(Proc_priv AS CHAR) FROM mysql.procs_priv \
         WHERE Db = ? AND Routine_name = ? AND Routine_type = ? ORDER BY User, Host",
    )
    .bind(schema)
    .bind(name)
    .bind(kind.sql())
    .fetch_all(pool)
    .await?;
    let version = sqlx::raw_sql("SELECT VERSION()").fetch_one(pool).await?;
    let mariadb = text(&version, 0)?.unwrap_or_default().contains("MariaDB");
    let mut out = Vec::new();
    for r in &rows {
        let held = text(r, 2)?.unwrap_or_default().to_uppercase();
        let has = |p: &str| held.split(',').any(|h| h == p);
        let privileges: Vec<&str> = ["EXECUTE", "ALTER ROUTINE"]
            .into_iter()
            .filter(|p| has(p))
            .collect();
        let option = has("GRANT");
        if privileges.is_empty() && !option {
            continue;
        }
        let host = text(r, 1)?.unwrap_or_default();
        let user = account_name(pool, text(r, 0)?.unwrap_or_default(), &host).await?;
        out.push(format!(
            "GRANT {} ON {} {} TO {}{}",
            if privileges.is_empty() {
                "USAGE".to_string()
            } else {
                privileges.join(", ")
            },
            kind.sql(),
            qualified(schema, name),
            grantee(&user, &host, mariadb),
            if option { " WITH GRANT OPTION" } else { "" },
        ));
    }
    Ok(out)
}

/// What a save works out before it changes anything.
struct Prepared {
    /// The routine as the server has it now, for an edit.
    current: Option<RoutineDetail>,
    /// The name as the server has it, or as written for a new routine.
    name: String,
    kind: RoutineKind,
    mariadb: bool,
    grants: Vec<String>,
    grants_unknown: bool,
    header: super::text::Header,
}

async fn prepare(
    conn: &mut MySqlConnection,
    pool: &MySqlPool,
    schema: &str,
    sql: &str,
    original: Option<&RoutineDetail>,
) -> AppResult<Prepared> {
    let current = match original {
        Some(o) if !o.gone => Some(detail(pool, schema, &o.name, o.kind).await?),
        _ => None,
    };
    // What the routine was, or is, written under.
    let settings = current.as_ref().or(original);
    let sql_mode = match settings {
        Some(c) => c.sql_mode.clone(),
        None => single(conn, "SELECT @@sql_mode").await?,
    };
    let header = check_routine(sql, &sql_mode)?;
    if header.schema.as_deref().is_some_and(|s| s != schema) {
        return Err(invalid(format!("The routine has to be in {schema}")));
    }
    let name = match (&current, original) {
        (Some(current), Some(original)) => {
            if header.kind != current.kind || !header.name.eq_ignore_ascii_case(&current.name) {
                return Err(invalid(
                    "A save cannot rename a routine or change its kind. Make a new one instead",
                ));
            }
            if current.definition.is_none() {
                return Err(invalid(
                    "The server does not let this user see the code, so it could not be put back if the save failed",
                ));
            }
            if current.definition != original.definition {
                return Err(invalid(
                    "The routine was changed on the server after you opened it. Close this tab and open it again",
                ));
            }
            current.name.clone()
        }
        _ => {
            if listed(pool, schema, &header.name, header.kind)
                .await?
                .is_some()
            {
                return Err(invalid(format!("{} already exists", header.name)));
            }
            header.name.clone()
        }
    };
    let kind = header.kind;
    let mariadb = single(conn, "SELECT VERSION()").await?.contains("MariaDB");
    let (grants, grants_unknown) = match &current {
        Some(_) => match grants(pool, schema, &name, kind).await {
            Ok(grants) => (grants, false),
            Err(_) => (Vec::new(), true),
        },
        None => (Vec::new(), false),
    };
    Ok(Prepared {
        current,
        name,
        kind,
        mariadb,
        grants,
        grants_unknown,
        header,
    })
}

impl Prepared {
    /// What replaces the routine, in order.
    fn statements(&self, schema: &str, sql: &str) -> Vec<String> {
        match &self.current {
            Some(_) if self.mariadb => vec![or_replace(sql, &self.header)],
            Some(_) => vec![
                format!("DROP {} {}", self.kind.sql(), qualified(schema, &self.name)),
                sql.to_string(),
            ],
            None => vec![sql.to_string()],
        }
    }
}

/// A character set or collation name, safe to write into SQL.
fn plain(name: &str) -> AppResult<&str> {
    if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        Ok(name)
    } else {
        Err(invalid(format!(
            "The server named an odd character set: {name}"
        )))
    }
}

/// Puts `conn` on the database and under the settings the routine was written in.
async fn settle(
    conn: &mut MySqlConnection,
    schema: &str,
    sql: &str,
    current: Option<&RoutineDetail>,
) -> AppResult<()> {
    let mut script = vec![
        format!("USE {}", quote_ident(schema)),
        // A running routine holds its own lock, which should not be waited on for long.
        "SET SESSION lock_wait_timeout = 10".to_string(),
    ];
    if let Some(c) = current {
        script.push(format!(
            "SET SESSION sql_mode = {}",
            literal(Driver::Mysql, &c.sql_mode)
        ));
        let charset = plain(&c.charset)?;
        // The text goes out as UTF-8, which another character set would misread.
        let old = c.definition.as_deref().unwrap_or_default();
        // The database's name is written into the statements too.
        if !charset.starts_with("utf8") && !(sql.is_ascii() && old.is_ascii() && schema.is_ascii())
        {
            return Err(invalid(format!(
                "This routine was written in {charset}, so it can only be saved while it and its database name are plain ASCII"
            )));
        }
        script.push(format!(
            "SET NAMES {charset} COLLATE {}",
            plain(&c.collation)?
        ));
    }
    for statement in script {
        send(conn, &statement).await.map_err(|e| invalid(e.why))?;
    }
    Ok(())
}

/// The `sql_mode` that permissions are given back under. Where a `GRANT` to a
/// missing account would create it, the mode that stops that is kept. MySQL 8
/// never does, and no longer has the mode.
fn grant_mode(version: &str) -> &'static str {
    let major = version
        .split('.')
        .next()
        .and_then(|n| n.parse::<u32>().ok());
    if version.contains("MariaDB") || major.is_some_and(|n| n < 8) {
        "NO_AUTO_CREATE_USER"
    } else {
        ""
    }
}

/// Gives back the permissions, and says which could not be. The routine's own
/// character set and `sql_mode` are left first: under them an account name in a
/// `GRANT` can be read as another one, or past its closing quote.
async fn regrant(conn: &mut MySqlConnection, grants: &[String]) -> Vec<String> {
    let mut warnings = Vec::new();
    if grants.is_empty() {
        return warnings;
    }
    let unset = |why: &str| grants.iter().map(|g| format!("{g}: {why}")).collect();
    let version = match single(conn, "SELECT VERSION()").await {
        Ok(version) => version,
        Err(e) => return unset(&e.to_string()),
    };
    let mode = format!("SET SESSION sql_mode = '{}'", grant_mode(&version));
    for setting in ["SET NAMES utf8mb4", mode.as_str()] {
        if let Err(e) = send(conn, setting).await {
            return unset(&e.why);
        }
    }
    for grant in grants {
        if let Err(e) = send(conn, grant).await {
            warnings.push(format!("{grant}: {}", e.why));
        }
    }
    warnings
}

/// Creates the routine under another name and drops it again, so that a mistake
/// or a missing permission shows before the real one is touched.
async fn trial(
    conn: &mut MySqlConnection,
    pool: &MySqlPool,
    schema: &str,
    sql: &str,
    prepared: &Prepared,
) -> AppResult<()> {
    let name = format!(
        "rp_try_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..16]
    );
    let drop = format!("DROP {} {}", prepared.kind.sql(), qualified(schema, &name));
    let failed = match send(conn, &with_name(sql, &prepared.header, &name)).await {
        // The server refused the new code.
        Err(e) if e.answered => return Err(invalid(e.why)),
        Err(e) => e,
        Ok(()) => match send(conn, &drop).await {
            Ok(()) => return Ok(()),
            Err(e) => e,
        },
    };
    // The copy may be there. A new connection removes it if it is.
    let own = match failed.answered {
        true => None,
        false => fresh(pool, schema, sql, prepared.current.as_ref()).await,
    };
    if let Some(mut own) = own {
        let gone = format!(
            "DROP {} IF EXISTS {}",
            prepared.kind.sql(),
            qualified(schema, &name)
        );
        if send(&mut own, &gone).await.is_ok() {
            return Err(invalid(format!("Nothing was changed: {}", failed.why)));
        }
    }
    Err(invalid(format!(
        "Nothing was changed, but the test copy {name} could not be removed: {}",
        failed.why
    )))
}

pub(super) fn outcome(
    saved: (String, RoutineKind),
    create: Result<(), String>,
    restore: Option<Result<(), String>>,
    definition: String,
    (grants, warnings): (Vec<String>, Vec<String>),
) -> SaveOutcome {
    match (create, restore) {
        (Ok(()), _) => SaveOutcome::Saved {
            name: saved.0,
            kind: saved.1,
            warnings,
        },
        (Err(error), Some(Ok(()))) => SaveOutcome::Restored { error, warnings },
        (Err(error), _) => SaveOutcome::Lost {
            error,
            definition,
            grants,
        },
    }
}

/// A new connection set up for this save, for when the old one may be gone.
async fn fresh(
    pool: &MySqlPool,
    schema: &str,
    sql: &str,
    settings: Option<&RoutineDetail>,
) -> Option<MySqlConnection> {
    // The pool may still hold connections that the same trouble has broken.
    for _ in 0..3 {
        let Ok(conn) = pool.acquire().await else {
            continue;
        };
        let mut conn = conn.detach();
        if conn.ping().await.is_ok() && settle(&mut conn, schema, sql, settings).await.is_ok() {
            return Some(conn);
        }
    }
    None
}

/// Puts the new code in place of a routine that exists. After any failure the
/// server is asked what it has now, because a lost answer says nothing about
/// whether the statement ran.
async fn replace(
    conn: &mut MySqlConnection,
    pool: &MySqlPool,
    schema: &str,
    sql: &str,
    prepared: &Prepared,
    current: &RoutineDetail,
) -> AppResult<SaveOutcome> {
    let definition = current.definition.clone().unwrap_or_default();
    let statements = prepared.statements(schema, sql);
    // Where the old one has to be dropped first, and was.
    let failed = match statements.as_slice() {
        [drop, create] => match send(conn, drop).await {
            Ok(()) => send(conn, create).await.err(),
            // The server refused, so nothing has changed.
            Err(e) if e.answered => return Err(invalid(e.why)),
            Err(e) => Some(e),
        },
        _ => send(conn, &statements[0]).await.err(),
    };
    let saved = (prepared.name.clone(), prepared.kind);
    let mut own = None;
    let (create, restore) = match failed {
        None => (Ok(()), None),
        Some(failed) => {
            own = fresh(pool, schema, sql, Some(current)).await;
            // Outer: whether the server could be asked. Inner: what it has.
            let there = match &own {
                Some(_) => Some(
                    detail(pool, schema, &prepared.name, prepared.kind)
                        .await
                        .ok(),
                ),
                None => None,
            };
            match there {
                // Still, or again, the old one.
                Some(Some(now)) if now.definition == current.definition => {
                    (Err(failed.why), Some(Ok(())))
                }
                // Something else is there: the new one, if only the answer was lost.
                Some(Some(_)) if !failed.answered => (Ok(()), None),
                Some(Some(_)) => (
                    Err(failed.why),
                    Some(Err("another routine took its place".into())),
                ),
                _ => {
                    let restore = match &mut own {
                        Some(own) => send(own, &definition).await.map_err(|e| e.why),
                        None => Err("the server could not be reached".into()),
                    };
                    (Err(failed.why), Some(restore))
                }
            }
        }
    };
    let warnings = if create.is_ok() || matches!(restore, Some(Ok(()))) {
        regrant(own.as_mut().unwrap_or(conn), &prepared.grants).await
    } else {
        Vec::new()
    };
    let grants = (prepared.grants.clone(), warnings);
    Ok(outcome(saved, create, restore, definition, grants))
}

/// What saving would do, without doing it.
pub async fn save_plan(
    pool: &MySqlPool,
    schema: &str,
    sql: &str,
    original: Option<&RoutineDetail>,
) -> AppResult<SavePlan> {
    let mut conn = pool.acquire().await?;
    let prepared = prepare(&mut conn, pool, schema, sql, original).await?;
    Ok(SavePlan {
        statements: prepared.statements(schema, sql),
        grants: prepared.grants,
        grants_unknown: prepared.grants_unknown,
    })
}

/// Replaces a routine, or creates it when `original` is `None`. MySQL cannot
/// replace one in place, so the old one is dropped first and put back if the new
/// one fails. `conn` is changed by this and should be closed afterwards.
pub async fn save(
    conn: &mut MySqlConnection,
    pool: &MySqlPool,
    schema: &str,
    sql: &str,
    original: Option<&RoutineDetail>,
    accept_grant_loss: bool,
) -> AppResult<SaveOutcome> {
    let prepared = prepare(conn, pool, schema, sql, original).await?;
    if prepared.grants_unknown && !accept_grant_loss {
        return Err(invalid(
            "The permissions granted on the routine cannot be read, so saving may remove them. Accept that to save",
        ));
    }
    let settings = prepared.current.as_ref().or(original);
    settle(conn, schema, sql, settings).await?;
    let Some(current) = &prepared.current else {
        send(conn, sql).await.map_err(|e| invalid(e.why))?;
        return Ok(SaveOutcome::Saved {
            name: prepared.name,
            kind: prepared.kind,
            warnings: Vec::new(),
        });
    };
    trial(conn, pool, schema, sql, &prepared).await?;
    replace(conn, pool, schema, sql, &prepared, current).await
}

pub async fn drop_routine(
    pool: &MySqlPool,
    schema: &str,
    name: &str,
    kind: RoutineKind,
) -> AppResult<()> {
    let name = listed(pool, schema, name, kind)
        .await?
        .ok_or_else(|| invalid(format!("{name} is no longer there")))?;
    let mut conn = pool.acquire().await?.detach();
    send(&mut conn, "SET SESSION lock_wait_timeout = 10")
        .await
        .map_err(|e| invalid(e.why))?;
    let sql = format!("DROP {} {}", kind.sql(), qualified(schema, &name));
    send(&mut conn, &sql).await.map_err(|e| invalid(e.why))
}

// ---- running ----

/// The statements that run a routine.
#[derive(Debug)]
pub struct Call {
    /// Gives `INOUT` variables their values.
    pub setup: Vec<String>,
    pub call: String,
    /// The call as History keeps it: a value typed into the form can be a secret.
    pub recorded: String,
    /// Reads the `OUT` and `INOUT` values back.
    pub outputs: Option<String>,
}

/// `value` written as SQL for a parameter of this type.
fn argument(p: &Parameter, value: Option<&str>) -> AppResult<String> {
    let Some(value) = value else {
        return Ok("NULL".into());
    };
    let wrong = |what: &str| Err(invalid(format!("{} takes {what}", p.name)));
    match p.data_type.as_str() {
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" | "decimal"
        | "numeric" | "float" | "double" | "real" | "year" | "bit" => {
            let number = value.trim();
            // Only the characters of a number, and one that reads as one.
            let plain = number
                .bytes()
                .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b));
            if plain && number.parse::<f64>().is_ok() {
                Ok(number.to_string())
            } else {
                wrong("a number")
            }
        }
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" => {
            match value.trim().strip_prefix("0x") {
                Some(hex) if hex.len() % 2 == 0 && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                    Ok(format!("X'{hex}'"))
                }
                _ => wrong("bytes written as 0x…"),
            }
        }
        _ => Ok(literal(Driver::Mysql, value)),
    }
}

/// `args` holds a value, or `None` for NULL, for each `IN` and `INOUT`
/// parameter in order.
pub fn run_statements(
    schema: &str,
    name: &str,
    kind: RoutineKind,
    params: &[Parameter],
    args: &[Option<String>],
) -> AppResult<Call> {
    let taken = params.iter().filter(|p| p.mode != ParamMode::Out).count();
    if args.len() != taken {
        return Err(invalid(
            "The routine's parameters have changed. Open it again",
        ));
    }
    let mut args = args.iter();
    let (mut setup, mut given, mut outputs) = (Vec::new(), Vec::new(), Vec::new());
    for (i, p) in params.iter().enumerate() {
        let value = match p.mode {
            ParamMode::Out => None,
            _ => Some(argument(p, args.next().and_then(|a| a.as_deref()))?),
        };
        match (p.mode, value) {
            (ParamMode::In, Some(value)) => given.push(value),
            (_, value) => {
                let variable = format!("@rp_p{i}");
                if let Some(value) = value {
                    setup.push(format!("SET {variable} = {value}"));
                }
                outputs.push(format!("{variable} AS {}", quote_ident(&p.name)));
                given.push(variable);
            }
        }
    }
    let routine = format!("{}({})", qualified(schema, name), given.join(", "));
    let places = vec!["?"; params.len()].join(", ");
    let recorded = format!("{}({places})", qualified(schema, name));
    Ok(Call {
        setup,
        recorded: match kind {
            RoutineKind::Procedure => format!("CALL {recorded}"),
            RoutineKind::Function => format!("SELECT {recorded}"),
        },
        call: match kind {
            RoutineKind::Procedure => format!("CALL {routine}"),
            RoutineKind::Function => format!("SELECT {routine} AS {}", quote_ident(name)),
        },
        outputs: (!outputs.is_empty()).then(|| format!("SELECT {}", outputs.join(", "))),
    })
}

const MAX_RESULTS: usize = 20;

fn empty_result() -> QueryResult {
    QueryResult {
        columns: Vec::new(),
        rows: Vec::new(),
        truncated: false,
        pageable: false,
        affected: None,
        elapsed_ms: 0,
    }
}

/// Runs a routine and reads all it sends. Rows past a limit are thrown away
/// rather than left unread, which would stop the routine part way.
pub async fn execute(conn: &mut MySqlConnection, call: &Call, fetch_size: usize) -> RoutineRun {
    let started = std::time::Instant::now();
    let mut run = RoutineRun {
        results: Vec::new(),
        output: None,
        more_results: false,
        error: None,
    };
    for statement in &call.setup {
        if let Err(error) = run_on(conn, statement, 1).await {
            run.error = Some(error);
            return run;
        }
    }
    let mut current = empty_result();
    let mut bytes = 0usize;
    {
        let mut stream = sqlx::raw_sql(AssertSqlSafe(call.call.clone())).fetch_many(&mut *conn);
        while let Some(item) = stream.next().await {
            match item {
                // The end of a result, or of the whole call, which holds no rows.
                Ok(Either::Left(_)) => {
                    if current.columns.is_empty() {
                        continue;
                    }
                    current.elapsed_ms = started.elapsed().as_millis() as u64;
                    let done = std::mem::replace(&mut current, empty_result());
                    if run.results.len() < MAX_RESULTS {
                        run.results.push(done);
                    } else {
                        run.more_results = true;
                    }
                }
                Ok(Either::Right(row)) => {
                    if current.columns.is_empty() {
                        current.columns = result_columns(&row);
                    }
                    if run.results.len() >= MAX_RESULTS
                        || current.rows.len() >= fetch_size
                        || bytes > crate::db::MAX_RESULT_BYTES
                    {
                        current.truncated = true;
                        continue;
                    }
                    let values = row_values(&row, SHOWN);
                    bytes += crate::db::row_bytes(&values);
                    current.rows.push(values);
                }
                Err(e) => {
                    let mut error = to_query_error(e, &call.call);
                    // The position is in a statement the user did not write.
                    error.position = None;
                    run.error = Some(error);
                    break;
                }
            }
        }
    }
    // Rows cut off by an error still count.
    if !current.columns.is_empty() && run.results.len() < MAX_RESULTS {
        run.results.push(current);
    }
    if run.error.is_none()
        && let Some(outputs) = &call.outputs
    {
        match run_on(conn, outputs, 1).await {
            Ok(result) => run.output = Some(result),
            Err(error) => run.error = Some(error),
        }
    }
    run
}

#[cfg(test)]
#[path = "../../../tests/unit/db/routines/mysql.rs"]
mod tests;
