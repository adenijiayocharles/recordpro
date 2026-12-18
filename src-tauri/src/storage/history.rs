//! Query history: what was run, where, when and how it went. Kept 90 days in a
//! SQLite file in the app data folder. The statements are stored as typed, so
//! the file is private to the user (mode 0600) like the connections file.

use std::path::Path;

use serde::Serialize;
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

use crate::error::AppResult;

pub const RETENTION_DAYS: i64 = 90;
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
    if mentions_secret(sql) && !plain_read {
        return (REDACTED.to_string(), message.map(|_| REDACTED.to_string()));
    }
    (
        clip(sql, MAX_SQL_BYTES),
        message.map(|m| clip(m, MAX_MESSAGE_BYTES)),
    )
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct HistoryEntry {
    pub id: i64,
    /// Milliseconds since the Unix epoch.
    pub ts_ms: i64,
    pub connection: String,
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
    pub connection: &'a str,
    pub database: &'a str,
    pub sql: &'a str,
    pub ok: bool,
    pub duration_ms: u64,
    pub rows: Option<u64>,
    pub message: Option<&'a str>,
}

pub struct History {
    pool: SqlitePool,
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
        Self::init(pool).await
    }

    #[cfg(test)]
    pub async fn open_memory() -> AppResult<Self> {
        Self::init(crate::db::drivers::sqlite::open_memory().await?).await
    }

    async fn init(pool: SqlitePool) -> AppResult<Self> {
        sqlx::query(SCHEMA).execute(&pool).await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS history_ts ON history (ts_ms)")
            .execute(&pool)
            .await?;
        let history = Self { pool };
        history.purge(now_ms()).await?;
        Ok(history)
    }

    /// Delete entries older than the retention period, as of `now`.
    pub async fn purge(&self, now: i64) -> AppResult<u64> {
        self.purge_days(now, RETENTION_DAYS).await
    }

    /// Delete entries older than `days` (1 to 365, so a bad value can never wipe everything).
    pub async fn purge_days(&self, now: i64, days: i64) -> AppResult<u64> {
        let cutoff = now - days.clamp(1, 365) * 24 * 60 * 60 * 1000;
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
            "INSERT INTO history (ts_ms, connection, database, sql, status, duration_ms, rows, message) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .bind(ts_ms)
        .bind(e.connection)
        .bind(e.database)
        .bind(sql)
        .bind(if e.ok { "ok" } else { "error" })
        .bind(e.duration_ms as i64)
        .bind(e.rows.map(|r| r as i64))
        .bind(message)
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
            "SELECT id, ts_ms, connection, database, sql, status, duration_ms, rows, message FROM history \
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
                })
            })
            .collect()
    }

    pub async fn clear(&self) -> AppResult<()> {
        sqlx::query("DELETE FROM history")
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_with_passwords_are_not_kept_but_reads_are() {
        for secret in [
            "CREATE USER bob IDENTIFIED BY 'hunter2'",
            "ALTER ROLE bob WITH PASSWORD 'hunter2'",
            "SET PASSWORD FOR bob = 'x'",
            "UPDATE users SET password = 'x' WHERE id = 1",
            "INSERT INTO api (token) VALUES ('abc')",
            "create user bob with encrypted password 'x'",
            // Secret words inside longer names, and writes dressed as reads.
            "INSERT INTO t (api_key) VALUES ('k')",
            "UPDATE t SET access_token = 'k'",
            "UPDATE t SET client_secret = 'k'",
            "UPDATE t SET SOURCE_PASSWORD = 'k'",
            "SELECT 1; CREATE USER bob IDENTIFIED BY 'x'",
            "WITH d AS (UPDATE u SET password = 'x' RETURNING 1) SELECT * FROM d",
            "EXPLAIN ANALYZE UPDATE u SET password = 'x'",
        ] {
            assert_eq!(kept(secret, None).0, REDACTED, "{secret}");
        }
        for fine in [
            "SELECT password FROM users",
            "UPDATE orders SET status = 'done'",
            "-- note\nSELECT token FROM t",
        ] {
            assert_eq!(kept(fine, None).0, fine);
        }
    }

    #[tokio::test]
    async fn the_file_never_holds_a_password_statement() {
        let h = History::open_memory().await.unwrap();
        let entry = |sql| NewEntry {
            connection: "c",
            database: "d",
            sql,
            ok: true,
            duration_ms: 1,
            rows: None,
            message: None,
        };
        h.add(entry("CREATE USER bob IDENTIFIED BY 'hunter2'"))
            .await
            .unwrap();
        h.add(entry("SELECT 1")).await.unwrap();
        // A failed password statement: the error echoes the value.
        h.add(NewEntry {
            ok: false,
            message: Some("syntax error near 'hunter2'"),
            ..entry("ALTER USER bob PASSWORD 'hunter2' oops")
        })
        .await
        .unwrap();
        let all = h.list(None, 10).await.unwrap();
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|e| !e.sql.contains("hunter2")));
        assert!(
            all.iter()
                .all(|e| !e.message.as_deref().unwrap_or("").contains("hunter2"))
        );
        assert!(h.list(Some("hunter2"), 10).await.unwrap().is_empty());
        // A huge limit is held to the cap, a zero or negative one to one row.
        assert_eq!(h.list(None, i64::MAX).await.unwrap().len(), 3);
        assert_eq!(h.list(None, -5).await.unwrap().len(), 1);
    }

    #[test]
    fn long_statements_and_messages_are_clipped_on_a_character_boundary() {
        let long = format!("SELECT '{}'", "é".repeat(MAX_SQL_BYTES));
        let kept = kept(&long, None).0;
        assert!(kept.len() < MAX_SQL_BYTES + 100);
        assert!(kept.contains("more bytes not kept"));
        assert_eq!(clip("short", 10), "short");
    }

    fn entry<'a>(sql: &'a str, ok: bool) -> NewEntry<'a> {
        NewEntry {
            connection: "local",
            database: "main",
            sql,
            ok,
            duration_ms: 12,
            rows: if ok { Some(3) } else { None },
            message: if ok { None } else { Some("boom") },
        }
    }

    #[tokio::test]
    async fn entries_come_back_newest_first_with_their_details() {
        let h = History::open_memory().await.unwrap();
        let t = now_ms();
        h.add_at(entry("SELECT 1", true), t - 2000).await.unwrap();
        h.add_at(entry("SELEC 2", false), t - 1000).await.unwrap();
        let all = h.list(None, 50).await.unwrap();
        assert_eq!(
            all.iter().map(|e| e.sql.as_str()).collect::<Vec<_>>(),
            ["SELEC 2", "SELECT 1"]
        );
        assert_eq!(all[0].status, "error");
        assert_eq!(all[0].message.as_deref(), Some("boom"));
        assert_eq!(all[0].rows, None);
        assert_eq!(
            (all[1].status.as_str(), all[1].rows, all[1].duration_ms),
            ("ok", Some(3), 12)
        );
    }

    #[tokio::test]
    async fn search_ignores_case_and_treats_wildcards_literally() {
        let h = History::open_memory().await.unwrap();
        h.add(entry("SELECT * FROM Orders", true)).await.unwrap();
        h.add(entry("SELECT 100% FROM t", true)).await.unwrap();
        h.add(entry("SELECT a_b FROM t", true)).await.unwrap();
        assert_eq!(h.list(Some("orders"), 50).await.unwrap().len(), 1);
        assert_eq!(
            h.list(Some("%"), 50).await.unwrap().len(),
            1,
            "a percent sign is not a wildcard"
        );
        assert_eq!(
            h.list(Some("a_b"), 50).await.unwrap().len(),
            1,
            "nor is an underscore"
        );
        assert_eq!(
            h.list(Some("  "), 50).await.unwrap().len(),
            3,
            "blank search lists everything"
        );
        assert_eq!(h.list(None, 2).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn entries_older_than_ninety_days_are_purged() {
        let h = History::open_memory().await.unwrap();
        let now = now_ms();
        let day = 24 * 60 * 60 * 1000;
        h.add_at(entry("old", true), now - 91 * day).await.unwrap();
        h.add_at(entry("edge", true), now - 89 * day).await.unwrap();
        h.add_at(entry("new", true), now).await.unwrap();
        assert_eq!(h.purge(now).await.unwrap(), 1);
        let kept: Vec<_> = h
            .list(None, 50)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.sql)
            .collect();
        assert_eq!(kept, ["new", "edge"]);
    }

    #[tokio::test]
    async fn a_shorter_period_purges_more_and_zero_is_one_day() {
        let h = History::open_memory().await.unwrap();
        let now = now_ms();
        let day = 24 * 60 * 60 * 1000;
        h.add_at(entry("a", true), now - 10 * day).await.unwrap();
        h.add_at(entry("b", true), now - 2 * day).await.unwrap();
        h.add_at(entry("c", true), now - day / 2).await.unwrap();
        assert_eq!(h.purge_days(now, 7).await.unwrap(), 1);
        assert_eq!(h.purge_days(now, 0).await.unwrap(), 1);
        assert_eq!(h.list(None, 50).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn clear_removes_everything() {
        let h = History::open_memory().await.unwrap();
        h.add(entry("SELECT 1", true)).await.unwrap();
        h.clear().await.unwrap();
        assert!(h.list(None, 50).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_file_persists_across_opens_and_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/history.sqlite");
        let h = History::open(&path).await.unwrap();
        h.add(entry("SELECT 'kept'", true)).await.unwrap();
        h.pool.close().await;

        let again = History::open(&path).await.unwrap();
        assert_eq!(again.list(None, 10).await.unwrap()[0].sql, "SELECT 'kept'");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
