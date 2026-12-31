//! Query history: what was run, where, when and how it went. Kept in a SQLite
//! file in the app data folder, 90 days unless the setting says otherwise. The
//! statements are stored as typed, so the file is private to the user (mode
//! 0600) like the connections file.

use std::path::{Path, PathBuf};

use serde::Serialize;
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

use crate::error::{AppError, AppResult};

/// The longest the "Keep history for" setting can ask for.
const MAX_RETENTION_DAYS: i64 = 365;
/// A longer statement (a pasted dump, say) is kept only up to here.
const MAX_SQL_BYTES: usize = 64 * 1024;
const MAX_MESSAGE_BYTES: usize = 4 * 1024;
const REDACTED: &str = "[not kept: this statement sets or contains a password]";

/// Cut `text` to at most `max` bytes on a character boundary.
fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{} … [{} more bytes not kept]",
        &text[..end],
        text.len() - end
    )
}

/// Does the text name a secret? Each word is read with its underscores
/// removed, so `api_key`, `access_token`, `client_secret` and `SOURCE_PASSWORD`
/// all count.
fn mentions_secret(sql: &str) -> bool {
    const NEEDLES: &[&str] = &[
        "PASSWORD",
        "PASSWD",
        "PWD",
        "SECRET",
        "TOKEN",
        "APIKEY",
        "CREDENTIAL",
        "PRIVATEKEY",
        "IDENTIFIED",
    ];
    sql.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map(|w| w.replace('_', "").to_ascii_uppercase())
        .any(|w| NEEDLES.iter().any(|n| w.contains(n)))
}

/// Is a password written into a value, as a connection string holds one:
/// `password=abc` or `scheme://user:abc@host`? A plain read can do that too
/// (`dblink_connect`). A comparison such as `password = 'x'` is not counted.
fn carries_secret(sql: &str) -> bool {
    let text = sql.to_ascii_lowercase();
    let assigned = ["password", "passwd", "pwd"].iter().any(|key| {
        text.match_indices(key).any(|(at, _)| {
            let Some(value) = text[at + key.len()..].trim_start().strip_prefix('=') else {
                return false;
            };
            let value = value.trim_start();
            // One quote opens an ordinary SQL string; two, or an escaped one,
            // are a quoted value inside a string.
            value.starts_with("''") || !(value.is_empty() || value.starts_with(['\'', '"']))
        })
    });
    let in_url = text.match_indices("://").any(|(at, _)| {
        let authority = text[at + 3..]
            .split(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '\'' | '"'))
            .next()
            .unwrap_or_default();
        authority
            .rsplit_once('@')
            .is_some_and(|(login, _)| login.contains(':'))
    });
    assigned || in_url
}

/// What to keep of a statement and of the error it produced. Anything that is
/// not provably a plain read and mentions a password or secret (`CREATE USER
/// ... IDENTIFIED BY`, `ALTER ROLE ... PASSWORD`, `UPDATE users SET password
/// = ...`) is not kept, and neither is its error text, which can echo the
/// value: the history file is a second plain-text copy of whatever was typed.
/// Plain reads are kept, since `SELECT password FROM users` holds no secret.
/// Words are read, not quotes, so a write that merely mentions the word is
/// also dropped.
fn kept(sql: &str, message: Option<&str>) -> (String, Option<String>) {
    let plain_read = crate::db::detail::read_only_violation(sql).is_none();
    if carries_secret(sql) || (mentions_secret(sql) && !plain_read) {
        return (REDACTED.to_string(), message.map(|_| REDACTED.to_string()));
    }
    (
        clip(sql, MAX_SQL_BYTES),
        message.map(|m| clip(m, MAX_MESSAGE_BYTES)),
    )
}

/// Whether SQLite says the file itself is broken (`SQLITE_CORRUPT` or
/// `SQLITE_NOTADB`), as opposed to busy, unreadable or on a full disk.
fn is_damaged(error: &AppError) -> bool {
    let AppError::Database(sqlx::Error::Database(e)) = error else {
        return false;
    };
    e.code()
        .and_then(|c| c.parse::<u32>().ok())
        .is_some_and(|c| matches!(c & 0xff, 11 | 26))
}

/// Delete the damaged copies of `path`, and their journals, that were set aside
/// before `before`. They hold the statements the history did, so clearing and
/// the retention period apply to them too.
fn remove_set_aside(path: &Path, before: i64) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let prefix = format!("{name}.damaged-");
    let Some(dir) = path.parent() else {
        return Ok(());
    };
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file = entry.file_name();
        let at = file
            .to_string_lossy()
            .strip_prefix(&prefix)
            .and_then(|rest| rest.split('-').next()?.parse::<i64>().ok());
        if at.is_some_and(|at| at < before) {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// SQLite lets go of a file it failed to open a moment later, and Windows
/// refuses to rename it until then, so that refusal is tried again for a while.
fn rename_released(from: &Path, to: &Path) -> std::io::Result<()> {
    const SHARING_VIOLATION: i32 = 32;
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e)
                if cfg!(windows) && e.raw_os_error() == Some(SHARING_VIOLATION) && tries < 40 =>
            {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

/// Rename a damaged file, and the journals SQLite keeps beside it, which must
/// not be applied to a new one. Returns the file's new name.
fn set_aside(path: &Path) -> std::io::Result<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // One copy is enough to look into what went wrong.
    remove_set_aside(path, i64::MAX)?;
    let aside = format!("{name}.damaged-{}", now_ms());
    rename_released(path, &path.with_file_name(&aside))?;
    for journal in ["-wal", "-shm", "-journal"] {
        let from = path.with_file_name(format!("{name}{journal}"));
        if from.exists() {
            std::fs::rename(from, path.with_file_name(format!("{aside}{journal}")))?;
        }
    }
    Ok(aside)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct HistoryEntry {
    pub id: i64,
    /// Milliseconds since the Unix epoch.
    pub ts_ms: i64,
    pub connection: String,
    /// The assistant that ran it; none when the user did.
    pub client: Option<String>,
    /// The data source it ran on; none for entries from before this was recorded.
    pub connection_id: Option<String>,
    pub database: String,
    pub sql: String,
    /// `ok` or `error`.
    pub status: String,
    pub duration_ms: i64,
    /// Rows returned, or rows changed for a command.
    pub rows: Option<i64>,
    /// The error message, when there was one.
    pub message: Option<String>,
}

pub struct NewEntry<'a> {
    pub connection_id: &'a str,
    pub connection: &'a str,
    pub database: &'a str,
    pub sql: &'a str,
    pub ok: bool,
    pub duration_ms: u64,
    pub rows: Option<u64>,
    pub message: Option<&'a str>,
    /// The assistant that ran it; `None` when the user did.
    pub client: Option<&'a str>,
}

pub struct History {
    pool: SqlitePool,
    /// `None` in memory.
    path: Option<PathBuf>,
}

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts_ms INTEGER NOT NULL,
    connection TEXT NOT NULL,
    database TEXT NOT NULL,
    sql TEXT NOT NULL,
    status TEXT NOT NULL,
    duration_ms INTEGER NOT NULL,
    rows INTEGER,
    message TEXT
)";

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl History {
    pub async fn open(path: &Path) -> AppResult<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true),
            )
            .await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        let opened = Self::init(pool.clone(), Some(path.into())).await;
        // Windows cannot rename a file that is still open, as `open_or_replace` must.
        if opened.is_err() {
            pool.close().await;
        }
        opened
    }

    /// `open`, but a damaged file is renamed and a new one started, so that it
    /// cannot keep the app from starting. Also returns the old file's new name.
    pub async fn open_or_replace(path: &Path) -> AppResult<(Self, Option<String>)> {
        match Self::open(path).await {
            Ok(history) => Ok((history, None)),
            Err(e) if is_damaged(&e) => {
                let aside = set_aside(path)?;
                Ok((Self::open(path).await?, Some(aside)))
            }
            Err(e) => Err(e),
        }
    }

    #[cfg(test)]
    pub async fn open_memory() -> AppResult<Self> {
        Self::init(crate::db::drivers::sqlite::open_memory().await?, None).await
    }

    async fn init(pool: SqlitePool, path: Option<PathBuf>) -> AppResult<Self> {
        sqlx::query(SCHEMA).execute(&pool).await?;
        let has_id: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('history') WHERE name = 'connection_id'",
        )
        .fetch_one(&pool)
        .await?;
        if has_id == 0 {
            sqlx::query("ALTER TABLE history ADD COLUMN connection_id TEXT")
                .execute(&pool)
                .await?;
        }
        let has_client: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('history') WHERE name = 'client'",
        )
        .fetch_one(&pool)
        .await?;
        if has_client == 0 {
            sqlx::query("ALTER TABLE history ADD COLUMN client TEXT")
                .execute(&pool)
                .await?;
        }
        sqlx::query("CREATE INDEX IF NOT EXISTS history_ts ON history (ts_ms)")
            .execute(&pool)
            .await?;
        let history = Self { pool, path };
        // The "Keep history for" setting only arrives once the window is up, so
        // nothing a longer choice would keep is deleted here.
        history.purge_days(now_ms(), MAX_RETENTION_DAYS).await?;
        Ok(history)
    }

    /// Delete entries older than `days` as of `now` (1 to 365, so a bad value can never wipe everything).
    pub async fn purge_days(&self, now: i64, days: i64) -> AppResult<u64> {
        let cutoff = now - days.clamp(1, MAX_RETENTION_DAYS) * 24 * 60 * 60 * 1000;
        if let Some(path) = &self.path {
            // Tried again at the next start; it must not stop the app opening.
            let _ = remove_set_aside(path, cutoff);
        }
        Ok(sqlx::query("DELETE FROM history WHERE ts_ms < ?1")
            .bind(cutoff)
            .execute(&self.pool)
            .await?
            .rows_affected())
    }

    pub async fn add(&self, e: NewEntry<'_>) -> AppResult<()> {
        self.add_at(e, now_ms()).await
    }

    pub async fn add_at(&self, e: NewEntry<'_>, ts_ms: i64) -> AppResult<()> {
        let (sql, message) = kept(e.sql, e.message);
        sqlx::query(
            "INSERT INTO history (ts_ms, connection, database, sql, status, duration_ms, rows, message, connection_id, client) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )
        .bind(ts_ms)
        .bind(e.connection)
        .bind(e.database)
        .bind(sql)
        .bind(if e.ok { "ok" } else { "error" })
        .bind(e.duration_ms as i64)
        .bind(e.rows.map(|r| r as i64))
        .bind(message)
        .bind(e.connection_id)
        .bind(e.client)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Newest first. `search` matches anywhere in the statement, ignoring case.
    pub async fn list(&self, search: Option<&str>, limit: i64) -> AppResult<Vec<HistoryEntry>> {
        let pattern = search.map(str::trim).filter(|s| !s.is_empty()).map(|s| {
            format!(
                "%{}%",
                s.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
        let rows = sqlx::query(
            "SELECT id, ts_ms, connection, database, sql, status, duration_ms, rows, message, connection_id, client FROM history \
             WHERE (?1 IS NULL OR sql LIKE ?1 ESCAPE '\\') ORDER BY ts_ms DESC, id DESC LIMIT ?2",
        )
        .bind(pattern)
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(HistoryEntry {
                    id: r.try_get("id")?,
                    ts_ms: r.try_get("ts_ms")?,
                    connection: r.try_get("connection")?,
                    database: r.try_get("database")?,
                    sql: r.try_get("sql")?,
                    status: r.try_get("status")?,
                    duration_ms: r.try_get("duration_ms")?,
                    rows: r.try_get("rows")?,
                    message: r.try_get("message")?,
                    connection_id: r.try_get("connection_id")?,
                    client: r.try_get("client")?,
                })
            })
            .collect()
    }

    pub async fn clear(&self) -> AppResult<()> {
        sqlx::query("DELETE FROM history")
            .execute(&self.pool)
            .await?;
        if let Some(path) = &self.path {
            remove_set_aside(path, i64::MAX)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/storage/history.rs"]
mod tests;
