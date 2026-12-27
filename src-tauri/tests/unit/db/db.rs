use super::*;

fn cols(names: &[&str]) -> Vec<ColumnInfo> {
    names
        .iter()
        .map(|n| ColumnInfo::result((*n).into(), String::new()))
        .collect()
}

#[test]
fn order_clause_only_accepts_real_columns() {
    let q = |s: &str| format!("\"{s}\"");
    let sort = |c: &str| Sort {
        column: c.into(),
        dir: SortDir::Desc,
    };
    assert_eq!(order_clause(&cols(&["a"]), None, q, &[]).unwrap(), "");
    assert_eq!(
        order_clause(&cols(&["a"]), Some(&sort("a")), q, &[]).unwrap(),
        " ORDER BY \"a\" DESC"
    );
    assert!(matches!(
        order_clause(&cols(&["a"]), Some(&sort("a\"; DROP TABLE t; --")), q, &[]),
        Err(AppError::UnknownColumn(_))
    ));
}

#[test]
fn every_page_has_a_fixed_order() {
    let q = |s: &str| format!("\"{s}\"");
    let key = vec!["\"id\"".to_string()];
    // No sort: the key alone decides the order.
    assert_eq!(
        order_clause(&cols(&["id", "a"]), None, q, &key).unwrap(),
        " ORDER BY \"id\""
    );
    // A sort on another column falls back to the key for ties.
    let by_a = Sort {
        column: "a".into(),
        dir: SortDir::Desc,
    };
    assert_eq!(
        order_clause(&cols(&["id", "a"]), Some(&by_a), q, &key).unwrap(),
        " ORDER BY \"a\" DESC, \"id\""
    );
    // Sorting on the key itself does not repeat it.
    let by_id = Sort {
        column: "id".into(),
        dir: SortDir::Asc,
    };
    assert_eq!(
        order_clause(&cols(&["id", "a"]), Some(&by_id), q, &key).unwrap(),
        " ORDER BY \"id\" ASC"
    );
}

#[test]
fn paging_is_clamped() {
    assert_eq!(clamp_paging(-5, 0), (0, 1));
    assert_eq!(clamp_paging(10, 5000), (10, MAX_PAGE_SIZE));
}

#[test]
fn query_run_serialises_with_a_status_tag() {
    let run = QueryRun::Error {
        error: QueryError::plain("boom"),
    };
    let json = serde_json::to_value(&run).unwrap();
    assert_eq!(json["status"], "error");
    assert_eq!(json["error"]["message"], "boom");
    let ok = QueryRun::Ok {
        result: QueryResult {
            columns: vec![],
            rows: vec![],
            truncated: false,
            pageable: false,
            affected: Some(2),
            elapsed_ms: 3,
        },
    };
    assert_eq!(serde_json::to_value(&ok).unwrap()["status"], "ok");
}

#[tokio::test]
async fn a_stop_pressed_as_a_sqlite_statement_starts_is_not_lost() {
    let db = Db::Sqlite(drivers::sqlite::open_memory().await.unwrap());
    let mut session = db.open_session().await.unwrap();
    let stop = session.stopper().unwrap();
    // Long enough for the progress handler to be asked, and it ends by itself.
    let slow = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200000) \
                SELECT count(*) FROM n";
    let mut run = Box::pin(session.run_from(slow, 0, 10));
    // Started, and waiting for the connection: now the user presses Stop.
    assert!(futures_util::poll!(run.as_mut()).is_pending());
    stop.request();
    assert!(matches!(run.as_mut().await, QueryRun::Error { .. }));
    drop(run);
    // It stops that statement only.
    assert!(matches!(
        session.run_from("SELECT 1", 0, 10).await,
        QueryRun::Ok { .. }
    ));
}
