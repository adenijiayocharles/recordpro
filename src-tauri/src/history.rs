//! Query history: what was run, where, when and how it went. Kept 90 days in a
//! SQLite file in the app data folder. The statements are stored as typed, so
//! the file is private to the user (mode 0600) like the connections file.

use std::path::Path;

use serde::Serialize;
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

use crate::error::AppResult;

pub const RETENTION_DAYS: i64 = 90;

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

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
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
        Self::init(crate::db::sqlite::open_memory().await?).await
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
        let cutoff = now - RETENTION_DAYS * 24 * 60 * 60 * 1000;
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
        sqlx::query(
            "INSERT INTO history (ts_ms, connection, database, sql, status, duration_ms, rows, message) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .bind(ts_ms)
        .bind(e.connection)
        .bind(e.database)
        .bind(e.sql)
        .bind(if e.ok { "ok" } else { "error" })
        .bind(e.duration_ms as i64)
        .bind(e.rows.map(|r| r as i64))
        .bind(e.message)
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
