//! SQLite: the stored definitions, and rows written by `quote()`.

use futures_util::StreamExt;
use sqlx::sqlite::{SqliteConnection, SqlitePool};
use sqlx::{AssertSqlSafe, Row};

use crate::db::drivers::sqlite::quote_ident;
use crate::error::{AppError, AppResult};
use crate::transfer::schema_export::data::Inserts;
use crate::transfer::schema_export::output::Output;
use crate::transfer::schema_export::{ExportRequest, ObjectKind};

struct Object {
    /// `table`, `index`, `view` or `trigger`.
    kind: String,
    name: String,
    table: String,
    sql: String,
}

/// Virtual tables and the shadow tables behind them, by name and type.
async fn special(conn: &mut SqliteConnection) -> AppResult<Vec<(String, String)>> {
    let rows = sqlx::query("SELECT name, type FROM pragma_table_list WHERE schema = 'main' AND type IN ('virtual', 'shadow')")
        .fetch_all(conn)
        .await?;
    rows.iter()
        .map(|r| Ok((r.try_get(0)?, r.try_get(1)?)))
        .collect()
}

fn left_out(special: &[(String, String)]) -> Vec<String> {
    special
        .iter()
        .filter(|(_, kind)| kind == "virtual")
        .map(|(name, _)| format!("virtual table {name} and its rows"))
        .collect()
}

/// What the database holds that the script will not rebuild.
pub async fn unsupported(pool: &SqlitePool) -> AppResult<Vec<String>> {
    let mut conn = pool.acquire().await?;
    Ok(left_out(&special(&mut conn).await?))
}

/// What uses what, when both are there.
pub const NEEDS: [(ObjectKind, ObjectKind); 2] = [
    (ObjectKind::Views, ObjectKind::Tables),
    (ObjectKind::Triggers, ObjectKind::Tables),
];

pub async fn counts(pool: &SqlitePool) -> AppResult<Vec<(ObjectKind, u64)>> {
    let mut found = Vec::new();
    for (kind, sqlite_type) in [
        (ObjectKind::Tables, "table"),
        (ObjectKind::Views, "view"),
        (ObjectKind::Triggers, "trigger"),
    ] {
        let count: i64 = sqlx::query(
            r"SELECT count(*) FROM sqlite_master WHERE type = ?1 AND name NOT LIKE 'sqlite\_%' ESCAPE '\'
              AND name NOT IN (SELECT name FROM pragma_table_list WHERE schema = 'main' AND type IN ('virtual', 'shadow'))",
        )
        .bind(sqlite_type)
        .fetch_one(pool)
        .await?
        .try_get(0)?;
        found.push((kind, count.unsigned_abs()));
    }
    Ok(found)
}

pub async fn export(pool: &SqlitePool, req: &ExportRequest, out: &mut Output) -> AppResult<()> {
    // One transaction, so every table is read as of the same moment. It is
    // rolled back when dropped: nothing is changed.
    let mut tx = pool.begin().await?;
    write(&mut tx, req, out).await
}

async fn write(
    conn: &mut SqliteConnection,
    req: &ExportRequest,
    out: &mut Output,
) -> AppResult<()> {
    let special = special(&mut *conn).await?;
    let rows = sqlx::query(
        r"SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite\_%' ESCAPE '\' ORDER BY name",
    )
    .fetch_all(&mut *conn)
    .await?;
    let objects: Vec<Object> = rows
        .iter()
        .map(|r| {
            Ok(Object {
                kind: r.try_get(0)?,
                name: r.try_get(1)?,
                table: r.try_get(2)?,
                sql: r.try_get(3)?,
            })
        })
        .collect::<AppResult<_>>()?;
    if req.structure() {
        objects.iter().try_for_each(check_definition)?;
    }
    let skipped = |name: &str| special.iter().any(|(n, _)| n == name);
    let of = |kind: &'static str| {
        objects
            .iter()
            .filter(move |o| o.kind == kind)
            .filter(move |o| !skipped(&o.table))
    };

    out.write("-- RecordPro schema export (SQLite, built in)\n")?;
    for what in left_out(&special) {
        out.write(&format!(
            "-- Not included: {}\n",
            what.replace(['\r', '\n'], " ")
        ))?;
    }
    if !req.structure() {
        out.write("-- Data only: triggers already in the target run as rows are added.\n")?;
    }
    out.write("\nPRAGMA foreign_keys=OFF;\nBEGIN;\n")?;

    let tables = req.wants(ObjectKind::Tables);
    if tables && req.structure() {
        for t in of("table") {
            out.object(&t.name);
            out.write(&statement(&t.sql))?;
        }
    }
    if tables && req.data() {
        for t in of("table") {
            out.object(&t.name);
            rows_of(&mut *conn, &t.name, out).await?;
        }
        sequences(&mut *conn, of("table").map(|t| t.name.as_str()), out).await?;
    }
    if req.structure() {
        if tables {
            for i in of("index") {
                out.write(&statement(&i.sql))?;
            }
        }
        if req.wants(ObjectKind::Views) {
            let views = of("view")
                .map(|v| (v.name.clone(), statement(&v.sql)))
                .collect();
            for (name, sql) in in_dependency_order(views) {
                out.object(&name);
                out.write(&sql)?;
            }
        }
        if req.wants(ObjectKind::Triggers) {
            for t in of("trigger") {
                // A trigger on a view cannot be made without the view.
                let on_view = objects
                    .iter()
                    .any(|o| o.kind == "view" && o.name == t.table);
                if !on_view || req.wants(ObjectKind::Views) {
                    out.write(&statement(&t.sql))?;
                }
            }
        }
    }
    out.write("COMMIT;\n")
}

fn statement(sql: &str) -> String {
    // On its own line, so a trailing `--` comment cannot swallow the `;`.
    format!("{}\n;\n", sql.trim_end().trim_end_matches(';'))
}

/// Whether SQLite would call `sql` a finished statement. It knows strings,
/// comments and trigger bodies.
fn is_complete(sql: &str) -> bool {
    let Ok(text) = std::ffi::CString::new(sql) else {
        return false;
    };
    // SAFETY: the string is NUL terminated and only read during the call.
    unsafe { libsqlite3_sys::sqlite3_complete(text.as_ptr()) != 0 }
}

/// Whether the sqlite3 tool might take this line as the end of a statement:
/// `/` or `go`, alone or followed by a comment. Wider than the tool's own rule
/// on purpose.
fn is_shell_terminator(line: &str) -> bool {
    let line = line.trim_start();
    let rest = line.strip_prefix('/').or_else(|| {
        line.get(..2)
            .filter(|w| w.eq_ignore_ascii_case("go"))
            .map(|_| &line[2..])
    });
    rest.is_some_and(|r| {
        r.is_empty()
            || r.starts_with(char::is_whitespace)
            || r.starts_with("/*")
            || r.starts_with("--")
    })
}

/// A file's stored definitions can be edited by hand, and the script runs them
/// on another server, so each must be exactly one statement of its own kind.
fn check_definition(o: &Object) -> AppResult<()> {
    let start = o.sql.trim_start().to_ascii_uppercase();
    let expected: &[&str] = match o.kind.as_str() {
        "table" => &["CREATE TABLE", "CREATE VIRTUAL TABLE"],
        "index" => &["CREATE INDEX", "CREATE UNIQUE INDEX"],
        "view" => &["CREATE VIEW"],
        _ => &["CREATE TRIGGER"],
    };
    let body = o.sql.trim_end().trim_end_matches(';');
    let ends_early = body
        .match_indices(';')
        .any(|(i, _)| is_complete(&body[..=i]));
    // The sqlite3 tool also ends a statement at a line holding only `/` or `go`,
    // and would read the lines after it as its own commands.
    let mut before = 0;
    let shell_ends_early = body.split_inclusive('\n').any(|line| {
        let ends = is_shell_terminator(line) && is_complete(&format!("{}\n;", &body[..before]));
        before += line.len();
        ends
    });
    if !expected.iter().any(|e| start.starts_with(e))
        || ends_early
        || shell_ends_early
        || !is_complete(&format!("{body}\n;"))
    {
        return Err(AppError::Invalid(format!(
            "The stored definition of {} {} is not a single CREATE statement, so it was not exported. The database file may have been altered.",
            o.kind, o.name
        )));
    }
    Ok(())
}

async fn rows_of(conn: &mut SqliteConnection, table: &str, out: &mut Output) -> AppResult<()> {
    // Generated columns (hidden 2 and 3) are worked out again on load.
    let columns: Vec<String> =
        sqlx::query("SELECT name FROM pragma_table_xinfo(?1) WHERE hidden = 0 ORDER BY cid")
            .bind(table)
            .fetch_all(&mut *conn)
            .await?
            .iter()
            .map(|r| Ok(quote_ident(&r.try_get::<String, _>(0)?)))
            .collect::<AppResult<_>>()?;
    // `quote` stops text at a NUL character, so such a value is written as bytes.
    let literals: Vec<String> = columns
        .iter()
        .map(|c| {
            format!("CASE WHEN typeof({c}) = 'text' AND instr(CAST({c} AS BLOB), x'00') > 0 THEN 'CAST(X''' || hex({c}) || ''' AS TEXT)' ELSE quote({c}) END")
        })
        .collect();
    let mut inserts = Inserts::new(format!(
        "INSERT INTO {} ({}) VALUES ",
        quote_ident(table),
        columns.join(", ")
    ));
    let sql = format!("SELECT {} FROM {}", literals.join(", "), quote_ident(table));
    let mut stream = sqlx::query(AssertSqlSafe(sql)).fetch(&mut *conn);
    while let Some(row) = stream.next().await {
        let row = row?;
        let values: Vec<String> = (0..columns.len())
            .map(|i| row.try_get(i))
            .collect::<Result<_, _>>()?;
        inserts.row(&values, out)?;
    }
    inserts.flush(out)
}

/// Where each AUTOINCREMENT counter had got to, so old ids are not used again.
async fn sequences<'a>(
    conn: &mut SqliteConnection,
    tables: impl Iterator<Item = &'a str>,
    out: &mut Output,
) -> AppResult<()> {
    let has: i64 = sqlx::query("SELECT count(*) FROM sqlite_master WHERE name = 'sqlite_sequence'")
        .fetch_one(&mut *conn)
        .await?
        .try_get(0)?;
    if has == 0 {
        return Ok(());
    }
    for table in tables {
        let line: Option<String> = sqlx::query(
            "SELECT 'DELETE FROM sqlite_sequence WHERE name = ' || quote(name) || ';' || char(10) || \
             'INSERT INTO sqlite_sequence (name, seq) VALUES (' || quote(name) || ', ' || quote(seq) || ');' || char(10) \
             FROM sqlite_sequence WHERE name = ?1",
        )
        .bind(table)
        .fetch_optional(&mut *conn)
        .await?
        .map(|r| r.try_get(0))
        .transpose()?;
        if let Some(line) = line {
            out.write(&line)?;
        }
    }
    Ok(())
}

/// Whether `word` appears in `text` as a whole name, not inside a longer one.
fn mentions(text: &str, word: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    text.match_indices(word).any(|(i, _)| {
        !text[..i].chars().next_back().is_some_and(part)
            && !text[i + word.len()..].chars().next().is_some_and(part)
    })
}

/// Views so that each comes after the views its definition mentions. A false
/// mention only changes the order; views that seem to read each other keep theirs.
pub(crate) fn in_dependency_order(mut left: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut done = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let ready = left.iter().position(|(name, text)| {
            !left
                .iter()
                .any(|(other, _)| other != name && mentions(text, other))
        });
        done.push(left.remove(ready.unwrap_or(0)));
    }
    done
}

#[cfg(test)]
#[path = "../../../tests/unit/transfer/schema_export/sqlite.rs"]
mod tests;
