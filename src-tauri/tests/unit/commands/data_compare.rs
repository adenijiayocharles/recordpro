use super::*;
use crate::connection::config::ConnectionConfig;
use crate::db::drivers::sqlite;

async fn conn_with(sql: &[&'static str]) -> OpenConn {
    let pool = sqlite::open_memory().await.unwrap();
    for s in sql {
        sqlx::query(*s).execute(&pool).await.unwrap();
    }
    OpenConn::new(
        Db::Sqlite(pool),
        ConnectionConfig::sqlite("c".into(), "c".into(), String::new()),
    )
}

#[tokio::test]
async fn compared_tables_are_read_whole_binary_included() {
    let conn = conn_with(&[
        "CREATE TABLE t (id INTEGER PRIMARY KEY, b BLOB)",
        "INSERT INTO t VALUES (2, zeroblob(20000)), (1, x'00')",
    ])
    .await;
    let (columns, rows) = load_rows(&conn, "main", "t", 10).await.unwrap();
    assert_eq!(columns, ["id", "b"]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1][1]["$hex"].as_str().map(str::len), Some(40_000));
}

#[tokio::test]
async fn a_table_with_too_many_rows_is_refused() {
    let conn = conn_with(&[
        "CREATE TABLE t (id INTEGER PRIMARY KEY)",
        "INSERT INTO t VALUES (1), (2), (3)",
    ])
    .await;
    assert!(load_rows(&conn, "main", "t", 3).await.is_ok());
    let refused = load_rows(&conn, "main", "t", 2).await.unwrap_err();
    assert!(refused.to_string().contains("too many to compare"));
}
