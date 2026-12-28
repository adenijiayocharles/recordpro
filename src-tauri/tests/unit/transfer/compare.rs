use super::*;
use serde_json::json;

fn cols(c: &[&str]) -> Vec<String> {
    c.iter().map(|s| s.to_string()).collect()
}
fn run(l: Vec<Vec<Value>>, r: Vec<Vec<Value>>) -> Diff {
    let lc = cols(&["id", "sku", "price", "stock"]);
    compare(
        Table {
            columns: &lc,
            rows: &l,
        },
        Table {
            columns: &lc,
            rows: &r,
        },
        &cols(&["id"]),
    )
    .unwrap()
}

#[test]
fn sorts_rows_into_identical_changed_and_one_sided() {
    let l = vec![
        vec![json!(1), json!("A"), json!("10.00"), json!(5)],
        vec![json!(2), json!("B"), json!("20.00"), json!(7)],
        vec![json!(3), json!("C"), json!("30.00"), json!(9)],
    ];
    let r = vec![
        vec![json!("1"), json!("A"), json!("10.00"), json!("5")],
        vec![json!(2), json!("B"), json!("25.00"), Value::Null],
        vec![json!(4), json!("D"), json!("1.00"), json!(1)],
    ];
    let d = run(l, r);
    assert_eq!(d.identical, 1, "1 matches even though one side sends text");
    assert_eq!(d.rows.len(), 3);
    let changed = &d.rows[0];
    assert_eq!(changed.kind, DiffKind::Changed);
    assert_eq!(changed.differs, [false, false, true, true]);
    assert_eq!(d.rows[1].kind, DiffKind::OnlyLeft);
    assert_eq!(d.rows[1].key, [Some(Datum::Text("3".into()))]);
    assert_eq!(d.rows[2].kind, DiffKind::OnlyRight);
}

#[test]
fn shared_columns_follow_names_not_positions() {
    let lc = cols(&["id", "Name", "extra_l"]);
    let rc = cols(&["name", "id", "extra_r"]);
    let l = vec![vec![json!(1), json!("a"), json!("x")]];
    let r = vec![vec![json!("a"), json!(1), json!("y")]];
    let d = compare(
        Table {
            columns: &lc,
            rows: &l,
        },
        Table {
            columns: &rc,
            rows: &r,
        },
        &cols(&["ID"]),
    )
    .unwrap();
    assert_eq!(d.columns, ["id", "Name"]);
    assert_eq!((d.identical, d.rows.len()), (1, 0));
    assert_eq!(d.left_only_columns, ["extra_l"]);
    assert_eq!(d.right_only_columns, ["extra_r"]);
}

#[test]
fn refuses_keys_that_cannot_match_rows() {
    let lc = cols(&["id", "v"]);
    let dup = vec![vec![json!(1), json!("a")], vec![json!(1), json!("b")]];
    let ok = vec![vec![json!(1), json!("a")]];
    let key = cols(&["id"]);
    let e = |l: &[Vec<Value>], r: &[Vec<Value>], k: &[String]| {
        compare(
            Table {
                columns: &lc,
                rows: l,
            },
            Table {
                columns: &lc,
                rows: r,
            },
            k,
        )
        .unwrap_err()
        .to_string()
    };
    assert!(e(&dup, &ok, &key).contains("not unique in the left table"));
    assert!(e(&ok, &dup, &key).contains("not unique in the right table"));
    assert!(e(&ok, &ok, &[]).contains("Choose"));
    assert!(e(&ok, &ok, &cols(&["zzz"])).contains("not a column of both"));
    let nulls = vec![vec![Value::Null, json!("a")]];
    assert!(e(&nulls, &ok, &key).contains("no value in a key column"));
    let other = cols(&["a", "b"]);
    let r = compare(
        Table {
            columns: &lc,
            rows: &ok,
        },
        Table {
            columns: &other,
            rows: &[],
        },
        &key,
    );
    assert!(
        r.unwrap_err()
            .to_string()
            .contains("no column names in common")
    );
}

#[test]
fn composite_keys_match_on_every_part() {
    let c = cols(&["a", "b", "v"]);
    let l = vec![
        vec![json!(1), json!(1), json!("x")],
        vec![json!(1), json!(2), json!("y")],
    ];
    let r = vec![
        vec![json!(1), json!(2), json!("y")],
        vec![json!(1), json!(1), json!("z")],
    ];
    let d = compare(
        Table {
            columns: &c,
            rows: &l,
        },
        Table {
            columns: &c,
            rows: &r,
        },
        &cols(&["a", "b"]),
    )
    .unwrap();
    assert_eq!(d.identical, 1);
    assert_eq!(d.rows.len(), 1);
    assert_eq!(
        d.rows[0].key,
        [Some(Datum::Text("1".into())), Some(Datum::Text("1".into()))]
    );
}

#[test]
fn writes_the_statements_that_make_the_right_side_match_the_left() {
    let l = vec![
        vec![json!(1), json!("A"), json!("10.00"), json!(5)],
        vec![json!(3), json!("it's"), json!("30.00"), Value::Null],
    ];
    let r = vec![
        vec![json!(1), json!("A"), json!("9.00"), json!(5)],
        vec![json!(9), json!("Z"), json!("1.00"), json!(1)],
    ];
    let d = run(l, r);
    let s = sync_script(
        &d,
        &cols(&["id"]),
        Driver::Postgres,
        "public.products",
        Target::Right,
        "Make staging match prod",
    );
    assert_eq!(s.statements, 3);
    assert_eq!(
        s.text,
        "-- Make staging match prod · 3 statements\n\
             UPDATE public.products SET price = '10.00' WHERE id = '1';\n\
             INSERT INTO public.products (id, sku, price, stock) VALUES ('3', 'it''s', '30.00', NULL);\n\
             DELETE FROM public.products WHERE id = '9';\n"
    );
}

#[test]
fn the_other_direction_swaps_inserts_and_deletes() {
    let l = vec![vec![json!(1), json!("A"), json!("10.00"), json!(5)]];
    let r = vec![
        vec![json!(1), json!("A"), json!("9.00"), json!(5)],
        vec![json!(9), json!("Z"), json!("1.00"), json!(1)],
    ];
    let d = run(l, r);
    let s = sync_script(
        &d,
        &cols(&["id"]),
        Driver::Mysql,
        "`db`.`products`",
        Target::Left,
        "Make prod match staging",
    );
    assert_eq!(
        s.text,
        "-- Make prod match staging · 2 statements\n\
             UPDATE `db`.`products` SET `price` = '9.00' WHERE `id` = '1';\n\
             INSERT INTO `db`.`products` (`id`, `sku`, `price`, `stock`) VALUES ('9', 'Z', '1.00', '1');\n"
    );
    let none = run(
        vec![vec![json!(1), json!("A"), json!("1"), json!(1)]],
        vec![vec![json!(1), json!("A"), json!("1"), json!(1)]],
    );
    assert_eq!(
        sync_script(
            &none,
            &cols(&["id"]),
            Driver::Sqlite,
            "\"t\"",
            Target::Right,
            "x"
        )
        .text,
        "-- x · 0 statements\n"
    );
}

#[test]
fn values_with_quotes_cannot_break_out_of_a_statement() {
    let l = vec![vec![
        json!(1),
        json!("x'; DROP TABLE t; --"),
        json!("1"),
        json!(1),
    ]];
    let d = run(l, vec![]);
    let s = sync_script(
        &d,
        &cols(&["id"]),
        Driver::Postgres,
        "t",
        Target::Right,
        "x",
    );
    assert!(s.text.contains("'x''; DROP TABLE t; --'"));
    assert_eq!(s.text.lines().count(), 2);
}

#[test]
fn a_line_break_in_the_label_cannot_escape_the_comment() {
    let d = run(vec![], vec![]);
    let s = sync_script(
        &d,
        &cols(&["id"]),
        Driver::Postgres,
        "t",
        Target::Right,
        "a\nDROP TABLE t;\r\nb",
    );
    assert_eq!(s.text.lines().count(), 1);
    assert!(s.text.starts_with("-- a DROP TABLE t;"));
}

#[test]
fn very_large_differences_are_shortened_for_the_window() {
    let row = |v: String| DiffRow {
        kind: DiffKind::OnlyLeft,
        key: vec![Some(Datum::Text("1".into()))],
        left: Some(vec![Some(Datum::Text("1".into())), Some(Datum::Text(v))]),
        right: None,
        differs: vec![],
    };
    let mut small = vec![row("x".repeat(100))];
    cut_for_window(&mut small, 1_000);
    assert_eq!(small, vec![row("x".repeat(100))]);
    let mut large = vec![row("x".repeat(5_000))];
    cut_for_window(&mut large, 1_000);
    assert_eq!(large, vec![row("<5000 bytes, too large to show>".into())]);
}
