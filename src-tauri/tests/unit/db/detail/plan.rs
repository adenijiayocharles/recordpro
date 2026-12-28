use super::*;

const PG: &str = r#"[{"Plan":{"Node Type":"Limit","Plan Rows":12,"Actual Rows":12,"Actual Loops":1,"Actual Total Time":10.0,"Shared Hit Blocks":500,
      "Plans":[{"Node Type":"Hash Join","Hash Cond":"(oi.order_id = o.id)","Plan Rows":9410,"Actual Rows":8962,"Actual Loops":1,"Actual Total Time":9.0,
        "Plans":[{"Node Type":"Seq Scan","Relation Name":"orders","Alias":"o","Filter":"(created_at >= now())","Rows Removed by Filter":1204866,
                  "Plan Rows":3200,"Actual Rows":2140,"Actual Loops":1,"Actual Total Time":6.0,"Startup Cost":0.0,"Total Cost":28411.0},
                 {"Node Type":"Index Scan","Relation Name":"order_items","Alias":"order_items","Index Name":"oi_pkey","Plan Rows":2,"Actual Rows":2,"Actual Loops":4,"Actual Total Time":0.25}]}]},
     "Planning Time":0.9,"Execution Time":10.5}]"#;

#[test]
fn postgres_json_becomes_a_tree_with_self_times() {
    let p = parse_postgres(PG).unwrap();
    assert!(p.analyzed);
    assert_eq!((p.planning_ms, p.execution_ms), (Some(0.9), Some(10.5)));
    assert_eq!(
        p.summary,
        vec![("Shared hits".to_string(), "500".to_string())]
    );
    let root = p.root.unwrap();
    assert_eq!(root.label, "Limit");
    assert_eq!(root.self_ms, Some(1.0), "10 total minus the join's 9");
    let join = &root.children[0];
    assert_eq!(join.detail.as_deref(), Some("(oi.order_id = o.id)"));
    // Children total 6 + 0.25 * 4 loops = 7, so the join itself took 2.
    assert_eq!(join.self_ms, Some(2.0));
    let scan = &join.children[0];
    assert_eq!(scan.detail.as_deref(), Some("on orders o"));
    assert_eq!(scan.est_rows, Some(3200.0));
    assert_eq!(scan.actual_rows, Some(2140.0));
    assert!(
        scan.extra
            .contains(&("Rows removed by filter".into(), "1,204,866".into()))
    );
    assert!(
        scan.extra
            .contains(&("Total cost".into(), "0.00 … 28411.00".into()))
    );
    let idx = &join.children[1];
    assert_eq!(
        idx.detail.as_deref(),
        Some("on order_items using oi_pkey"),
        "alias equal to the table is not repeated"
    );
    assert_eq!(idx.total_ms, Some(1.0), "0.25 ms x 4 loops");
}

#[test]
fn a_plain_postgres_plan_has_no_timings() {
    let p =
        parse_postgres(r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"t","Plan Rows":5}}]"#)
            .unwrap();
    assert!(!p.analyzed);
    let r = p.root.unwrap();
    assert_eq!(
        (r.est_rows, r.actual_rows, r.self_ms),
        (Some(5.0), None, None)
    );
}

#[test]
fn postgres_garbage_is_an_error_not_a_panic() {
    assert!(parse_postgres("not json").is_err());
    assert!(parse_postgres("[]").is_err());
    assert!(parse_postgres("[{}]").is_err());
}

const MY: &str = "-> Limit: 12 row(s)  (cost=5.2 rows=12) (actual time=0.1..10.0 rows=12 loops=1)
    -> Sort: x  (cost=4.0 rows=214) (actual time=0.1..9.0 rows=12 loops=1)
        -> Table scan on orders  (cost=3.0 rows=3200) (actual time=0.05..6.0 rows=2140 loops=1)
        -> Index lookup on oi using PRIMARY (order_id=o.id)  (cost=1.0 rows=2) (actual time=0.01..0.25 rows=2 loops=4)
";

#[test]
fn mysql_tree_text_is_nested_by_indent() {
    let p = parse_mysql_tree(MY);
    assert!(p.analyzed);
    let root = p.root.unwrap();
    assert_eq!(root.label, "Limit: 12 row(s)");
    assert_eq!(
        (root.est_rows, root.actual_rows, root.total_ms),
        (Some(12.0), Some(12.0), Some(10.0))
    );
    let sort = &root.children[0];
    assert_eq!(sort.children.len(), 2);
    assert_eq!(sort.children[0].label, "Table scan on orders");
    assert_eq!(sort.children[0].actual_rows, Some(2140.0));
    assert_eq!(sort.children[1].total_ms, Some(1.0));
    assert_eq!(sort.self_ms, Some(2.0), "9 minus 6 and 1");
    assert_eq!(p.execution_ms, Some(10.0));
}

#[test]
fn mysql_plain_tree_has_only_estimates() {
    let p = parse_mysql_tree("-> Table scan on t  (cost=0.35 rows=1)\n");
    assert!(!p.analyzed);
    assert_eq!(p.root.unwrap().est_rows, Some(1.0));
    assert!(parse_mysql_tree("").root.is_none());
}

#[test]
fn sqlite_rows_nest_by_parent() {
    let rows = vec![
        (
            2,
            0,
            "SEARCH orders USING INDEX orders_customer (customer_id=?)".to_string(),
        ),
        (5, 2, "SCAN items".to_string()),
        (9, 0, "USE TEMP B-TREE FOR ORDER BY".to_string()),
    ];
    let p = parse_sqlite(&rows);
    let root = p.root.unwrap();
    assert_eq!(root.label, "Query plan");
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].label, "SEARCH");
    assert_eq!(
        root.children[0].detail.as_deref(),
        Some("orders USING INDEX orders_customer (customer_id=?)")
    );
    assert_eq!(root.children[0].children[0].label, "SCAN");
    assert_eq!(root.children[1].label, "USE TEMP B-TREE FOR ORDER BY");
    let single = parse_sqlite(&rows[..1]);
    assert_eq!(
        single.root.unwrap().label,
        "SEARCH",
        "one root needs no wrapper"
    );
}
