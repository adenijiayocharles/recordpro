//! Turning each database's plan output into one tree of `PlanNode`s.

use serde_json::Value;

use super::{Plan, PlanNode};

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

fn pg_node(v: &Value) -> PlanNode {
    let children: Vec<PlanNode> = v
        .get("Plans")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(pg_node).collect())
        .unwrap_or_default();

    let label = text(v, "Node Type").unwrap_or_else(|| "Node".into());
    // "on orders o", "using orders_pkey", then the condition that matters most.
    let mut detail: Vec<String> = Vec::new();
    if let Some(rel) = text(v, "Relation Name") {
        detail.push(match text(v, "Alias") {
            Some(a) if a != rel => format!("on {rel} {a}"),
            _ => format!("on {rel}"),
        });
    }
    if let Some(ix) = text(v, "Index Name") {
        detail.push(format!("using {ix}"));
    }
    for key in [
        "Hash Cond",
        "Merge Cond",
        "Join Filter",
        "Index Cond",
        "Recheck Cond",
    ] {
        if let Some(c) = text(v, key) {
            detail.push(c);
            break;
        }
    }
    if let Some(keys) = v.get("Sort Key").and_then(Value::as_array) {
        let keys: Vec<&str> = keys.iter().filter_map(Value::as_str).collect();
        if !keys.is_empty() {
            detail.push(format!("by {}", keys.join(", ")));
        }
    }

    let loops = num(v, "Actual Loops");
    let actual_total = num(v, "Actual Total Time").map(|t| t * loops.unwrap_or(1.0));
    let child_total: f64 = children.iter().filter_map(|c| c.total_ms).sum();
    let self_ms = actual_total.map(|t| (t - child_total).max(0.0));

    let mut extra: Vec<(String, String)> = Vec::new();
    let mut add = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            extra.push((name.to_string(), value));
        }
    };
    add("Filter", text(v, "Filter"));
    add(
        "Rows removed by filter",
        num(v, "Rows Removed by Filter").map(fmt_int),
    );
    add("Buffers hit", num(v, "Shared Hit Blocks").map(fmt_int));
    add("Buffers read", num(v, "Shared Read Blocks").map(fmt_int));
    if let (Some(a), Some(b)) = (num(v, "Startup Cost"), num(v, "Total Cost")) {
        add("Total cost", Some(format!("{a:.2} … {b:.2}")));
    }
    add("Loops", loops.map(fmt_int));
    add("Join type", text(v, "Join Type"));
    add("Sort method", text(v, "Sort Method"));

    PlanNode {
        label,
        detail: (!detail.is_empty()).then(|| detail.join(" ")),
        est_rows: num(v, "Plan Rows"),
        actual_rows: num(v, "Actual Rows"),
        self_ms,
        total_ms: actual_total,
        loops,
        extra,
        children,
    }
}

fn fmt_int(n: f64) -> String {
    let s = format!("{}", n.round() as i64);
    let mut out = String::new();
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 && ch != '-' {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

/// `EXPLAIN (FORMAT JSON ...)` output: a one-element array.
pub fn parse_postgres(raw: &str) -> Result<Plan, String> {
    let v: Value =
        serde_json::from_str(raw).map_err(|e| format!("could not read the plan: {e}"))?;
    let top = v
        .as_array()
        .and_then(|a| a.first())
        .ok_or("the plan is empty")?;
    let root_json = top.get("Plan").ok_or("the plan has no root node")?;
    let root = pg_node(root_json);
    let analyzed = top.get("Execution Time").is_some();
    let mut summary = Vec::new();
    if let Some(hit) = num(root_json, "Shared Hit Blocks") {
        summary.push(("Shared hits".to_string(), fmt_int(hit)));
    }
    Ok(Plan {
        root: Some(root),
        raw: serde_json::to_string_pretty(&v).unwrap_or_else(|_| raw.to_string()),
        planning_ms: num(top, "Planning Time"),
        execution_ms: num(top, "Execution Time"),
        analyzed,
        summary,
    })
}

/// MySQL's `EXPLAIN [ANALYZE]` tree text: one `-> node` per line, nested by
/// four spaces, with `(cost=.. rows=..)` and, when analysed,
/// `(actual time=a..b rows=n loops=l)`.
pub fn parse_mysql_tree(raw: &str) -> Plan {
    struct Flat {
        depth: usize,
        node: PlanNode,
    }
    let mut flat: Vec<Flat> = Vec::new();
    for line in raw.lines() {
        let Some(at) = line.find("-> ") else { continue };
        let depth = line[..at].chars().filter(|c| *c == ' ').count() / 4;
        let body = &line[at + 3..];
        let label_end = body
            .find("  (cost=")
            .or_else(|| body.find("  (actual "))
            .unwrap_or(body.len());
        let mut node = PlanNode {
            label: body[..label_end].trim().to_string(),
            ..Default::default()
        };
        let stats = &body[label_end..];
        if let Some(c) = stats.find("(cost=") {
            let seg = &stats[c..];
            node.est_rows = after(seg, "rows=").and_then(parse_f);
            if let Some(cost) = after(seg, "cost=").map(|s| s.split(' ').next().unwrap_or("")) {
                node.extra.push(("Cost".into(), cost.to_string()));
            }
        }
        if let Some(a) = stats.find("(actual time=") {
            let seg = &stats[a..];
            let times = after(seg, "time=")
                .map(|s| s.split(' ').next().unwrap_or(""))
                .unwrap_or("");
            let end = times.split("..").nth(1).and_then(|t| t.parse::<f64>().ok());
            node.actual_rows = after(seg, "rows=").and_then(parse_f);
            node.loops = after(seg, "loops=").and_then(parse_f);
            node.total_ms = end.map(|e| e * node.loops.unwrap_or(1.0));
        }
        flat.push(Flat { depth, node });
    }

    // Build the tree: a node's children are the following deeper nodes.
    fn build(
        flat: &mut std::vec::IntoIter<Flat>,
        peek: &mut Option<Flat>,
        depth: usize,
    ) -> Vec<PlanNode> {
        let mut out = Vec::new();
        loop {
            let next = match peek.take() {
                Some(n) => n,
                None => match flat.next() {
                    Some(n) => n,
                    None => break,
                },
            };
            if next.depth < depth {
                *peek = Some(next);
                break;
            }
            let mut node = next.node;
            node.children = build(flat, peek, next.depth + 1);
            let child_total: f64 = node.children.iter().filter_map(|c| c.total_ms).sum();
            node.self_ms = node.total_ms.map(|t| (t - child_total).max(0.0));
            out.push(node);
        }
        out
    }
    let analyzed = flat.iter().any(|f| f.node.actual_rows.is_some());
    let mut roots = build(&mut flat.into_iter(), &mut None, 0);
    let root = match roots.len() {
        0 => None,
        1 => roots.pop(),
        _ => Some(PlanNode {
            label: "Plan".into(),
            children: roots,
            ..Default::default()
        }),
    };
    let execution_ms = root.as_ref().and_then(|r| r.total_ms);
    Plan {
        root,
        raw: raw.to_string(),
        planning_ms: None,
        execution_ms,
        analyzed,
        summary: vec![],
    }
}

fn after<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    s.find(key).map(|i| &s[i + key.len()..])
}

fn parse_f(s: &str) -> Option<f64> {
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e' || c == 'E'))
        .unwrap_or(s.len());
    s[..end].parse().ok()
}

/// SQLite's `EXPLAIN QUERY PLAN` rows as (id, parent, detail).
pub fn parse_sqlite(rows: &[(i64, i64, String)]) -> Plan {
    fn node(rows: &[(i64, i64, String)], id: i64, text: &str) -> PlanNode {
        let (label, detail) = match text.split_once(' ') {
            Some((w, rest)) if matches!(w, "SCAN" | "SEARCH") => {
                (w.to_string(), Some(rest.to_string()))
            }
            _ => (text.to_string(), None),
        };
        PlanNode {
            label,
            detail,
            children: rows
                .iter()
                .filter(|(_, p, _)| *p == id)
                .map(|(cid, _, t)| node(rows, *cid, t))
                .collect(),
            ..Default::default()
        }
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.0).collect();
    let roots: Vec<PlanNode> = rows
        .iter()
        .filter(|(_, p, _)| !ids.contains(p))
        .map(|(id, _, t)| node(rows, *id, t))
        .collect();
    let raw = rows
        .iter()
        .map(|(id, p, t)| format!("{id}\t{p}\t{t}"))
        .collect::<Vec<_>>()
        .join("\n");
    let root = match roots.len() {
        0 => None,
        1 => roots.into_iter().next(),
        _ => Some(PlanNode {
            label: "Query plan".into(),
            children: roots,
            ..Default::default()
        }),
    };
    Plan {
        root,
        raw,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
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
        let p = parse_postgres(
            r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"t","Plan Rows":5}}]"#,
        )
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
}
