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
        client: None,
        connection_id: "s",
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
        client: None,
        connection_id: "s",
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
        client: None,
        connection_id: "s",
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
    assert_eq!(h.purge_days(now, 90).await.unwrap(), 1);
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
async fn opening_keeps_what_the_longest_setting_would_keep() {
    // The "Keep history for" setting arrives after the file is open, so opening
    // must not delete anything a longer choice would have kept.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let now = now_ms();
    let day = 24 * 60 * 60 * 1000;
    let h = History::open(&path).await.unwrap();
    h.add_at(entry("within a year", true), now - 200 * day)
        .await
        .unwrap();
    h.add_at(entry("older", true), now - 366 * day)
        .await
        .unwrap();
    drop(h);
    let h = History::open(&path).await.unwrap();
    let kept: Vec<_> = h
        .list(None, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.sql)
        .collect();
    assert_eq!(kept, ["within a year"]);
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

#[test]
fn a_password_inside_a_connection_string_is_not_kept_even_in_a_read() {
    for sql in [
        "SELECT dblink_connect('host=db user=a password=hunter2')",
        "SELECT * FROM dblink('dbname=x PassWord = hunter2', 'SELECT 1') t(a int)",
        "SELECT dblink_connect('password=''hunter 2''')",
        r"SELECT dblink_connect('password=\'hunter 2\'')",
        "SELECT dblink_connect('postgresql://app:hunter2@db/shop')",
        "SELECT * FROM remote WHERE dsn = 'Server=x;Pwd=hunter2'",
    ] {
        let (kept_sql, message) = kept(sql, Some("could not connect: hunter2"));
        assert_eq!(kept_sql, REDACTED, "{sql}");
        assert_eq!(message.as_deref(), Some(REDACTED), "{sql}");
    }
    // Reads that only mention a password, or hold an ordinary address, are kept.
    for sql in [
        "SELECT password FROM users",
        "SELECT * FROM users WHERE password = 'x'",
        "SELECT * FROM users WHERE password IS NULL",
        "SELECT 'https://example.com:8080/a@b'",
        "SELECT 'mailto:a@example.com'",
    ] {
        assert_eq!(kept(sql, None).0, sql);
    }
}

/// A file written before entries named their data source is still read and added to.
#[tokio::test]
async fn a_history_file_from_an_older_version_keeps_its_entries_and_gains_the_source_id() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let old = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::query(SCHEMA).execute(&old).await.unwrap();
    sqlx::query(
        "INSERT INTO history (ts_ms, connection, database, sql, status, duration_ms) VALUES (?1, 'shop', 'main', 'SELECT 1', 'ok', 1)",
    )
    .bind(now_ms() - 1000)
    .execute(&old)
    .await
    .unwrap();
    old.close().await;
    // Twice: the column is added once.
    drop(History::open(&path).await.unwrap());
    let history = History::open(&path).await.unwrap();
    history.add(entry("SELECT 2", true)).await.unwrap();
    let ids: Vec<Option<String>> = history
        .list(None, 10)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.connection_id)
        .collect();
    assert_eq!(ids, [Some("s".into()), None]);
}

#[tokio::test]
async fn a_damaged_file_is_set_aside_and_history_starts_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let damaged = vec![b'x'; 4096];
    std::fs::write(&path, &damaged).unwrap();

    let (history, aside) = History::open_or_replace(&path).await.unwrap();

    let aside = aside.expect("the damaged file was kept");
    assert_eq!(std::fs::read(dir.path().join(&aside)).unwrap(), damaged);
    assert!(history.list(None, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_file_that_only_cannot_be_opened_is_left_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("inside"), "x").unwrap();

    assert!(History::open_or_replace(&path).await.is_err());
    assert!(path.join("inside").exists());
}

/// The names in `dir` of the damaged copies and their journals.
fn set_aside_files(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".damaged-"))
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn clearing_history_also_removes_the_damaged_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    std::fs::write(&path, vec![b'x'; 4096]).unwrap();
    let (history, _) = History::open_or_replace(&path).await.unwrap();
    let journal = dir
        .path()
        .join(format!("{}-wal", set_aside_files(dir.path())[0]));
    std::fs::write(&journal, "old statements").unwrap();

    history.clear().await.unwrap();

    assert_eq!(set_aside_files(dir.path()), Vec::<String>::new());
    assert!(path.exists(), "the file in use stays");
}

#[tokio::test]
async fn a_damaged_copy_is_kept_no_longer_than_history_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let day = 24 * 60 * 60 * 1000;
    let named = |age: i64| format!("history.sqlite.damaged-{}", now_ms() - age * day);
    let (old, recent) = (named(40), named(2));
    std::fs::write(dir.path().join(&old), "x").unwrap();
    std::fs::write(dir.path().join(&recent), "x").unwrap();
    let history = History::open(&path).await.unwrap();

    history.purge_days(now_ms(), 30).await.unwrap();

    assert_eq!(set_aside_files(dir.path()), vec![recent]);
}

#[tokio::test]
async fn only_the_latest_damaged_copy_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let earlier = format!("history.sqlite.damaged-{}", now_ms() - 1000);
    std::fs::write(dir.path().join(&earlier), "x").unwrap();
    std::fs::write(&path, vec![b'x'; 4096]).unwrap();

    let (_, aside) = History::open_or_replace(&path).await.unwrap();

    assert_eq!(set_aside_files(dir.path()), vec![aside.unwrap()]);
}

#[tokio::test]
async fn a_history_file_from_before_assistants_gains_the_column() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let h = History::open(&path).await.unwrap();
    h.add(entry("SELECT 1", true)).await.unwrap();
    sqlx::query("ALTER TABLE history DROP COLUMN client")
        .execute(&h.pool)
        .await
        .unwrap();
    h.pool.close().await;
    let h = History::open(&path).await.unwrap();
    h.add(NewEntry {
        client: Some("claude-code"),
        ..entry("SELECT 2", true)
    })
    .await
    .unwrap();
    let all = h.list(None, 10).await.unwrap();
    assert_eq!(
        all.iter().map(|e| e.client.as_deref()).collect::<Vec<_>>(),
        [Some("claude-code"), None]
    );
}
