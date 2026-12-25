use super::*;
use crate::db::TableKind;
use crate::db::detail::TableStats;

fn detail(pk: &[&str]) -> TableDetail {
    let col = |n: &str| ColumnDetail {
        name: n.into(),
        data_type: "text".into(),
        keys: if pk.contains(&n) {
            vec!["PK".into()]
        } else {
            vec![]
        },
        ..Default::default()
    };
    TableDetail {
        schema: "public".into(),
        name: "customers".into(),
        kind: TableKind::Table,
        object: Default::default(),
        columns: vec![col("id"), col("name"), col("tenant")],
        indexes: vec![],
        foreign_keys: vec![],
        referenced_by: vec![],
        checks: vec![],
        stats: TableStats::default(),
    }
}
fn v(c: &str, x: Option<&str>) -> Value {
    Value {
        column: c.into(),
        value: x.map(str::to_string),
    }
}
fn sql(driver: Driver, d: &TableDetail, e: Vec<RowEdit>) -> Vec<String> {
    plan_edits(driver, "public", "customers", d, &e)
        .unwrap()
        .into_iter()
        .map(|p| p.sql)
        .collect()
}

#[test]
fn writes_update_insert_and_delete_by_primary_key() {
    let d = detail(&["id"]);
    let out = sql(
        Driver::Postgres,
        &d,
        vec![
            RowEdit::Update {
                key: vec![v("id", Some("7"))],
                set: vec![v("name", Some("O'Neil")), v("tenant", None)],
            },
            RowEdit::Insert {
                values: vec![v("name", Some("Ann"))],
            },
            RowEdit::Insert { values: vec![] },
            RowEdit::Delete {
                key: vec![v("id", Some("7"))],
            },
        ],
    );
    assert_eq!(
        out,
        [
            "UPDATE public.customers SET name = 'O''Neil', tenant = NULL WHERE id = '7'",
            "INSERT INTO public.customers (name) VALUES ('Ann')",
            "INSERT INTO public.customers DEFAULT VALUES",
            "DELETE FROM public.customers WHERE id = '7'"
        ]
    );
    let my = sql(Driver::Mysql, &d, vec![RowEdit::Insert { values: vec![] }]);
    assert_eq!(my, ["INSERT INTO `public`.`customers` () VALUES ()"]);
}

#[test]
fn composite_keys_need_every_part() {
    let d = detail(&["id", "tenant"]);
    let ok = sql(
        Driver::Sqlite,
        &d,
        vec![RowEdit::Delete {
            key: vec![v("tenant", Some("a")), v("id", Some("1"))],
        }],
    );
    assert_eq!(
        ok,
        ["DELETE FROM \"customers\" WHERE \"id\" = '1' AND \"tenant\" = 'a'"]
    );
    let e = plan_edits(
        Driver::Sqlite,
        "main",
        "customers",
        &d,
        &[RowEdit::Delete {
            key: vec![v("id", Some("1"))],
        }],
    );
    assert!(e.unwrap_err().to_string().contains("tenant is missing"));
    let extra = plan_edits(
        Driver::Sqlite,
        "main",
        "customers",
        &detail(&["id"]),
        &[RowEdit::Delete {
            key: vec![v("id", Some("1")), v("name", Some("x"))],
        }],
    );
    assert!(
        extra
            .unwrap_err()
            .to_string()
            .contains("not the primary key")
    );
}

#[test]
fn refuses_what_it_cannot_identify_or_validate() {
    let none = detail(&[]);
    let e = |d: &TableDetail, edit: RowEdit| {
        plan_edits(Driver::Postgres, "public", "customers", d, &[edit])
            .unwrap_err()
            .to_string()
    };
    assert!(
        e(
            &none,
            RowEdit::Delete {
                key: vec![v("id", Some("1"))]
            }
        )
        .contains("no primary key")
    );
    assert!(
        e(
            &none,
            RowEdit::Update {
                key: vec![],
                set: vec![v("name", Some("x"))]
            }
        )
        .contains("no primary key")
    );
    // Inserting needs no key.
    assert!(
        plan_edits(
            Driver::Postgres,
            "public",
            "customers",
            &none,
            &[RowEdit::Insert {
                values: vec![v("name", Some("x"))]
            }]
        )
        .is_ok()
    );
    let d = detail(&["id"]);
    assert!(
        e(
            &d,
            RowEdit::Update {
                key: vec![v("id", Some("1"))],
                set: vec![v("zzz", Some("x"))]
            }
        )
        .contains("no column zzz")
    );
    assert!(
        e(
            &d,
            RowEdit::Update {
                key: vec![v("id", Some("1"))],
                set: vec![]
            }
        )
        .contains("nothing to update")
    );
    assert!(
        e(
            &d,
            RowEdit::Update {
                key: vec![v("id", Some("1"))],
                set: vec![v("name", Some("a")), v("name", Some("b"))]
            }
        )
        .contains("twice")
    );
    assert!(
        e(
            &d,
            RowEdit::Delete {
                key: vec![v("id", None)]
            }
        )
        .contains("cannot be NULL")
    );
    assert!(
        e(
            &d,
            RowEdit::Insert {
                values: vec![v("name", Some("a\0b"))]
            }
        )
        .contains("NUL")
    );
    let mut view = detail(&["id"]);
    view.kind = TableKind::View;
    assert!(e(&view, RowEdit::Insert { values: vec![] }).contains("Views"));
}

#[test]
fn values_are_escaped_for_each_dialect() {
    let d = detail(&["id"]);
    let edit = || {
        vec![RowEdit::Insert {
            values: vec![v("name", Some("a\\b'c"))],
        }]
    };
    assert_eq!(
        sql(Driver::Postgres, &d, edit())[0],
        "INSERT INTO public.customers (name) VALUES (E'a\\\\b''c')"
    );
    assert_eq!(
        sql(Driver::Mysql, &d, edit())[0],
        "INSERT INTO `public`.`customers` (`name`) VALUES ('a\\\\b''c')"
    );
    assert_eq!(
        sql(Driver::Sqlite, &d, edit())[0],
        "INSERT INTO \"customers\" (\"name\") VALUES ('a\\b''c')"
    );
    // A value that tries to end the literal stays inside it.
    let evil = sql(
        Driver::Postgres,
        &d,
        vec![RowEdit::Update {
            key: vec![v("id", Some("1' OR '1'='1"))],
            set: vec![v("name", Some("x'; DROP TABLE customers; --"))],
        }],
    );
    assert_eq!(
        evil[0],
        "UPDATE public.customers SET name = 'x''; DROP TABLE customers; --' WHERE id = '1'' OR ''1''=''1'"
    );
}

#[test]
fn row_count_rules() {
    assert!(row_count_problem("UPDATE", 1, false).is_none());
    assert!(
        row_count_problem("UPDATE", 2, false)
            .unwrap()
            .contains("2 rows")
    );
    assert!(
        row_count_problem("DELETE", 0, false)
            .unwrap()
            .contains("no row")
    );
    assert!(row_count_problem("UPDATE", 0, false).is_some());
    assert!(
        row_count_problem("UPDATE", 0, true).is_none(),
        "MySQL counts changed rows"
    );
    assert!(row_count_problem("DELETE", 0, true).is_some());
    assert!(row_count_problem("INSERT", 1, false).is_none());
    assert!(row_count_problem("ALTER TABLE", 0, false).is_none());
}

#[test]
fn current_row_queries_skip_inserts() {
    let d = detail(&["id"]);
    let q = current_row_queries(
        Driver::Sqlite,
        "main",
        "customers",
        &d,
        &[
            RowEdit::Insert { values: vec![] },
            RowEdit::Delete {
                key: vec![v("id", Some("3"))],
            },
        ],
    )
    .unwrap();
    assert_eq!(
        q,
        [
            None,
            Some("SELECT * FROM \"customers\" WHERE \"id\" = '3'".to_string())
        ]
    );
}
