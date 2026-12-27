use super::*;
use crate::db::{SortDir, sample};

async fn fixture() -> SqlitePool {
    let pool = open_memory().await.unwrap();
    for sql in [
        "CREATE TABLE parent (id INTEGER PRIMARY KEY, label TEXT NOT NULL)",
        "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent(id), \
             note TEXT, score REAL, big INTEGER, raw BLOB)",
        "CREATE VIEW labels AS SELECT label FROM parent",
        r#"CREATE TABLE "odd ""name""" (x)"#,
        "INSERT INTO parent (id, label) VALUES (1, 'b'), (2, 'a'), (3, 'c')",
        "INSERT INTO child VALUES (1, 1, 'hello', 1.5, 9007199254740993, x'0102'), \
             (2, 2, NULL, NULL, 7, NULL)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool
}

fn tables(s: &Schema) -> &Vec<TableInfo> {
    &s.schemas[0].tables
}

#[test]
fn quoting_doubles_inner_quotes() {
    assert_eq!(quote_ident("a"), "\"a\"");
    assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
    assert_eq!(
        quote_ident("x\"; DROP TABLE t; --"),
        "\"x\"\"; DROP TABLE t; --\""
    );
}

#[tokio::test]
async fn lists_tables_views_and_hides_internal_tables() {
    let pool = fixture().await;
    let s = schema(&pool).await.unwrap();
    let names: Vec<_> = tables(&s).iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["child", "odd \"name\"", "parent", "labels"]);
    assert_eq!(tables(&s)[3].kind, TableKind::View);
    assert_eq!(
        (s.database.as_str(), s.schemas[0].name.as_str()),
        ("main", "main")
    );
    assert!(!s.version.is_empty());
}

#[tokio::test]
async fn reports_column_details() {
    let pool = fixture().await;
    let s = schema(&pool).await.unwrap();
    let child = tables(&s).iter().find(|t| t.name == "child").unwrap();
    let parent_id = child
        .columns
        .iter()
        .find(|c| c.name == "parent_id")
        .unwrap();
    assert!(parent_id.foreign_key);
    assert_eq!(parent_id.data_type, "INTEGER");
    let id = &child.columns[0];
    assert!(id.primary_key && !id.foreign_key);
    let parent = tables(&s).iter().find(|t| t.name == "parent").unwrap();
    assert!(parent.columns[1].not_null);
    let odd = tables(&s)
        .iter()
        .find(|t| t.name == "odd \"name\"")
        .unwrap();
    assert_eq!(odd.columns[0].data_type, "");
}

#[tokio::test]
async fn pages_and_counts() {
    let pool = fixture().await;
    let p = page(&pool, "main", "parent", None, 1, 1, None, None)
        .await
        .unwrap();
    assert_eq!(p.total, 3);
    assert_eq!(p.rows, vec![vec![json!(2), json!("a")]]);
    // A known count is trusted, so page turns skip the count; a missing or negative one counts again.
    let known = page(&pool, "main", "parent", None, 1, 1, Some(42), None)
        .await
        .unwrap();
    assert_eq!(known.total, 42);
    assert_eq!(known.rows, p.rows);
    assert_eq!(
        page(&pool, "main", "parent", None, 1, 1, Some(-1), None)
            .await
            .unwrap()
            .total,
        3
    );
}

#[tokio::test]
async fn a_filter_narrows_the_rows_and_the_count_and_cannot_break_out() {
    let pool = fixture().await;
    let all = page(&pool, "main", "parent", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(all.total, 3);
    let one = page(&pool, "main", "parent", None, 0, 10, None, Some("id = 2"))
        .await
        .unwrap();
    assert_eq!(one.total, 1);
    assert_eq!(one.rows.len(), 1);
    // Blank means no filter; a bad one is refused before it reaches the database.
    let blank = page(&pool, "main", "parent", None, 0, 10, None, Some("  "))
        .await
        .unwrap();
    assert_eq!(blank.total, 3);
    for bad in [
        "id = 1; DROP TABLE parent",
        "id = 1 -- x",
        "id = 1) OR (1=1",
        "name = 'x",
    ] {
        assert!(
            page(&pool, "main", "parent", None, 0, 10, None, Some(bad))
                .await
                .is_err(),
            "{bad}"
        );
    }
    let still = page(&pool, "main", "parent", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(still.total, 3);
    // A mistake in the condition comes back as an error, not a panic.
    assert!(
        page(&pool, "main", "parent", None, 0, 10, None, Some("nope = 1"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn unsorted_pages_follow_the_primary_key_not_storage_order() {
    let pool = fixture().await;
    for sql in [
        "CREATE TABLE keyed (k TEXT PRIMARY KEY, v INTEGER)",
        "INSERT INTO keyed VALUES ('c', 1), ('a', 2), ('b', 3)",
        "CREATE TABLE pair (a INTEGER, b INTEGER, PRIMARY KEY (b, a))",
        "INSERT INTO pair VALUES (1, 2), (2, 1), (1, 1)",
        "CREATE TABLE loose (v TEXT)",
        "INSERT INTO loose VALUES ('x'), ('y'), ('z')",
        "CREATE VIEW loose_view AS SELECT v FROM loose",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let keys = |p: &Page| p.rows.iter().map(|r| r[0].clone()).collect::<Vec<_>>();
    let p = page(&pool, "main", "keyed", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(keys(&p), [json!("a"), json!("b"), json!("c")]);
    // Page by page, every row shows up exactly once.
    let mut seen = Vec::new();
    for off in 0..3 {
        seen.extend(keys(
            &page(&pool, "main", "keyed", None, off, 1, None, None)
                .await
                .unwrap(),
        ));
    }
    assert_eq!(seen, [json!("a"), json!("b"), json!("c")]);
    // A composite key orders by its parts in key order (b, then a).
    let p = page(&pool, "main", "pair", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(
        p.rows,
        vec![
            vec![json!(1), json!(1)],
            vec![json!(2), json!(1)],
            vec![json!(1), json!(2)]
        ]
    );
    // No key: row id order. A view: every column.
    let p = page(&pool, "main", "loose", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(keys(&p), [json!("x"), json!("y"), json!("z")]);
    let p = page(&pool, "main", "loose_view", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(keys(&p), [json!("x"), json!("y"), json!("z")]);
    // A sort on another column ties back to the key.
    let by_v = Sort {
        column: "v".into(),
        dir: SortDir::Asc,
    };
    let p = page(&pool, "main", "keyed", Some(&by_v), 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(keys(&p), [json!("c"), json!("a"), json!("b")]);
}

#[tokio::test]
async fn streams_every_row_once_in_key_order_in_chunks() {
    let pool = fixture().await;
    sqlx::query("CREATE TABLE many (k INTEGER PRIMARY KEY, s TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2500) \
             INSERT INTO many SELECT 2501 - i, 'v' || i FROM n",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut sizes = Vec::new();
    let mut keys = Vec::new();
    let total = stream_table(&pool, "main", "many", 1000, &mut |rows| {
        sizes.push(rows.len());
        keys.extend(rows.iter().map(|r| r[0].as_i64().unwrap()));
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(total, 2500);
    assert_eq!(sizes, [1000, 1000, 500]);
    assert_eq!(keys, (1..=2500).collect::<Vec<_>>());
    // A sink that fails stops the read and reports why.
    let err = stream_table(&pool, "main", "many", 10, &mut |_| {
        Err(AppError::Invalid("stop".into()))
    })
    .await;
    assert!(matches!(err, Err(AppError::Invalid(m)) if m == "stop"));
    assert!(matches!(
        stream_table(&pool, "main", "nope", 10, &mut |_| Ok(())).await,
        Err(AppError::UnknownTable(_))
    ));
}

#[tokio::test]
async fn a_result_stops_at_the_byte_cap_even_under_the_row_cap() {
    let pool = fixture().await;
    sqlx::query("CREATE TABLE fat (s TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    // 40 rows of 1 MB: well under 500 rows, well over 16 MB.
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40) \
             INSERT INTO fat SELECT hex(zeroblob(524288)) FROM n",
    )
    .execute(&pool)
    .await
    .unwrap();
    let r = run(&pool, "SELECT s FROM fat", 500).await.unwrap();
    assert!(r.truncated);
    assert!((15..=17).contains(&r.rows.len()), "{}", r.rows.len());
    // One row bigger than the cap is still returned, never an empty result.
    let one = run(&pool, "SELECT s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s || s FROM fat LIMIT 3", 500).await.unwrap();
    assert!(!one.rows.is_empty());
}

#[tokio::test]
async fn sorts_both_ways() {
    let pool = fixture().await;
    let sort = |dir| Sort {
        column: "label".into(),
        dir,
    };
    let asc = page(
        &pool,
        "main",
        "parent",
        Some(&sort(SortDir::Asc)),
        0,
        10,
        None,
        None,
    )
    .await
    .unwrap();
    let desc = page(
        &pool,
        "main",
        "parent",
        Some(&sort(SortDir::Desc)),
        0,
        10,
        None,
        None,
    )
    .await
    .unwrap();
    let labels = |p: &Page| p.rows.iter().map(|r| r[1].clone()).collect::<Vec<_>>();
    assert_eq!(labels(&asc), [json!("a"), json!("b"), json!("c")]);
    assert_eq!(labels(&desc), [json!("c"), json!("b"), json!("a")]);
}

#[tokio::test]
async fn decodes_each_storage_class() {
    let pool = fixture().await;
    let p = page(&pool, "main", "child", None, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(p.rows[0][2], json!("hello"));
    assert_eq!(p.rows[0][3], json!(1.5));
    assert_eq!(p.rows[0][4], json!("9007199254740993")); // too big for a JS number
    assert_eq!(p.rows[0][5], json!(json!({"$binary": 2, "$hex": "0102"})));
    assert_eq!(p.rows[1][2], Value::Null);
    assert_eq!(p.rows[1][4], json!(7));
}

#[tokio::test]
async fn rejects_unknown_table_and_column() {
    let pool = fixture().await;
    assert!(matches!(
        page(&pool, "main", "nope", None, 0, 10, None, None).await,
        Err(AppError::UnknownTable(_))
    ));
    let bad = Sort {
        column: "id\"; DROP TABLE parent; --".into(),
        dir: SortDir::Asc,
    };
    assert!(matches!(
        page(&pool, "main", "parent", Some(&bad), 0, 10, None, None).await,
        Err(AppError::UnknownColumn(_))
    ));
    assert_eq!(
        page(&pool, "main", "parent", None, 0, 10, None, None)
            .await
            .unwrap()
            .total,
        3
    );
}

#[tokio::test]
async fn quoted_table_names_work() {
    let pool = fixture().await;
    assert_eq!(
        page(&pool, "main", "odd \"name\"", None, 0, 10, None, None)
            .await
            .unwrap()
            .total,
        0
    );
}

#[tokio::test]
async fn clamps_page_size_and_negative_offset() {
    let pool = fixture().await;
    let p = page(&pool, "main", "parent", None, -5, 0, None, None)
        .await
        .unwrap();
    assert_eq!(p.rows.len(), 1);
}

#[tokio::test]
async fn open_file_does_not_create_missing_files() {
    let path = std::env::temp_dir().join("recordpro-test-missing.sqlite");
    let _ = std::fs::remove_file(&path);
    assert!(
        open_file(&path, false, Duration::from_secs(2), true)
            .await
            .is_err()
    );
    assert!(!path.exists());
}

#[tokio::test]
async fn open_file_rejects_non_database_files() {
    let path = std::env::temp_dir().join("recordpro-test-not-a-db.txt");
    std::fs::write(
        &path,
        "this is not a database, just some text padding it out",
    )
    .unwrap();
    let result = open_file(&path, false, Duration::from_secs(2), true).await;
    let _ = std::fs::remove_file(&path);
    assert!(result.is_err());
}

#[tokio::test]
async fn read_only_files_refuse_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ro.sqlite");
    let rw = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::query("CREATE TABLE t (x)")
        .execute(&rw)
        .await
        .unwrap();
    rw.close().await;

    let ro = open_file(&path, true, Duration::from_secs(2), true)
        .await
        .unwrap();
    let err = run(&ro, "INSERT INTO t VALUES (1)", 10).await.unwrap_err();
    assert!(
        err.message.to_lowercase().contains("readonly"),
        "{}",
        err.message
    );
}

#[tokio::test]
async fn sample_database_has_the_shop_tables() {
    let pool = sample::open().await.unwrap();
    let s = schema(&pool).await.unwrap();
    let names: Vec<_> = tables(&s).iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        ["customers", "order_items", "orders", "payments", "products"]
    );
    assert_eq!(
        page(&pool, "main", "customers", None, 0, 1, None, None)
            .await
            .unwrap()
            .total,
        2418
    );
}

// --- running typed SQL ---

#[tokio::test]
async fn select_returns_columns_and_rows() {
    let pool = fixture().await;
    let r = run(&pool, "SELECT id, label FROM parent ORDER BY id", 100)
        .await
        .unwrap();
    assert_eq!(
        r.columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["id", "label"]
    );
    assert_eq!(r.rows.len(), 3);
    assert_eq!(r.rows[0], vec![json!(1), json!("b")]);
    assert_eq!(r.affected, None);
    assert!(!r.truncated);
}

#[tokio::test]
async fn a_select_with_no_rows_still_has_columns() {
    let pool = fixture().await;
    let r = run(&pool, "SELECT id, label FROM parent WHERE id > 100", 100)
        .await
        .unwrap();
    assert!(r.rows.is_empty());
    assert_eq!(
        r.columns.len(),
        2,
        "columns come from describing the statement"
    );
    assert_eq!(r.affected, None);
}

#[tokio::test]
async fn fetch_size_truncates_and_says_so() {
    let pool = sample::open().await.unwrap();
    let r = run(&pool, "SELECT * FROM customers", 50).await.unwrap();
    assert_eq!(r.rows.len(), 50);
    assert!(r.truncated);
    // The connection is usable straight afterwards.
    let again = run(&pool, "SELECT count(*) FROM customers", 5)
        .await
        .unwrap();
    assert_eq!(again.rows[0][0], json!(2418));
}

#[tokio::test]
async fn commands_report_rows_affected() {
    let pool = fixture().await;
    let r = run(&pool, "UPDATE parent SET label = 'z' WHERE id < 3", 10)
        .await
        .unwrap();
    assert!(r.columns.is_empty());
    assert_eq!(r.affected, Some(2));
    let r = run(&pool, "CREATE TABLE made (x)", 10).await.unwrap();
    assert_eq!(r.affected, Some(0));
}

#[tokio::test]
async fn errors_carry_a_position_in_the_statement() {
    let pool = fixture().await;
    let sql = "SELECT *\nFROM parent\nWHERE id IS NUL";
    let e = run(&pool, sql, 10).await.unwrap_err();
    assert_eq!(e.position, Some(sql.rfind("NUL").unwrap()), "{e:?}");
    assert!(!e.message.is_empty());

    let e = run(&pool, "SELECT nope FROM parent", 10).await.unwrap_err();
    assert_eq!(e.position, Some(7), "{e:?}");
}

#[tokio::test]
async fn the_pool_survives_an_error() {
    let pool = fixture().await;
    assert!(run(&pool, "SELEC 1", 10).await.is_err());
    assert_eq!(run(&pool, "SELECT 1", 10).await.unwrap().rows.len(), 1);
}

#[tokio::test]
async fn later_pages_skip_the_rows_already_shown() {
    let pool = open_memory().await.unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let sql = "SELECT * FROM (VALUES (1), (2), (3), (4), (5)) ORDER BY 1 DESC";
    let mut seen = Vec::new();
    for (skip, more) in [(0, true), (2, true), (4, false)] {
        let page = run_from(&mut conn, sql, skip, 2).await.unwrap();
        assert_eq!(page.truncated, more, "skip {skip}");
        seen.extend(page.rows.into_iter().map(|mut r| r.remove(0).to_string()));
    }
    assert_eq!(seen.join(","), "5,4,3,2,1");
}

#[tokio::test]
async fn check_reports_a_syntax_error_where_it_is_and_runs_nothing() {
    let pool = fixture().await;
    let bad = "SELECT id FORM parent";
    let e = check(&pool, bad).await.expect("a syntax error");
    assert!(e.message.contains("syntax error"), "{}", e.message);
    assert_eq!(e.position, Some(bad.find("parent").unwrap()));
    // Good statements pass, and a write is only parsed, never run.
    assert!(check(&pool, "SELECT * FROM parent;").await.is_none());
    assert!(check(&pool, "DELETE FROM parent").await.is_none());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM parent")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 3);
    // Text that smuggles in a second statement is compiled, never run.
    let _ = check(&pool, "SELECT 1; DELETE FROM parent").await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM parent")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 3);
    // A missing table is not a syntax error: it may be made by the console's own session.
    assert!(check(&pool, "SELECT * FROM nope").await.is_none());
}
