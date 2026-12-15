//! Comparing two tables row by row, and writing the statements that would make
//! one match the other. The statements are only text: nothing here runs them.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;

use crate::config::Driver;
use crate::db::change::{literal, q, qualified};
use crate::error::{AppError, AppResult};

/// Cells arrive as text from every driver, so they are compared as text.
type Cell = Option<String>;

fn cell(v: &Value) -> Cell {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    Changed,
    OnlyLeft,
    OnlyRight,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffKind,
    /// The key values.
    pub key: Vec<Cell>,
    /// Values of the shared columns on each side (`None` where the row does not exist).
    pub left: Option<Vec<Cell>>,
    pub right: Option<Vec<Cell>>,
    /// Which shared columns differ (changed rows only).
    pub differs: Vec<bool>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Diff {
    /// The columns both tables have, in the left table's order.
    pub columns: Vec<String>,
    pub left_only_columns: Vec<String>,
    pub right_only_columns: Vec<String>,
    pub identical: usize,
    pub rows: Vec<DiffRow>,
}

/// Projected rows, and where each key sits among them.
type Indexed = (Vec<Vec<Cell>>, HashMap<Vec<Cell>, usize>);

pub struct Table<'a> {
    pub columns: &'a [String],
    pub rows: &'a [Vec<Value>],
}

fn position(columns: &[String], name: &str) -> Option<usize> {
    columns.iter().position(|c| c.eq_ignore_ascii_case(name))
}

/// Match rows on `key` and sort every row into identical, changed, or on one side only.
pub fn compare(left: Table, right: Table, key: &[String]) -> AppResult<Diff> {
    if key.is_empty() {
        return Err(AppError::Invalid(
            "Choose the column or columns to match rows on".into(),
        ));
    }
    let columns: Vec<String> = left
        .columns
        .iter()
        .filter(|c| position(right.columns, c).is_some())
        .cloned()
        .collect();
    if columns.is_empty() {
        return Err(AppError::Invalid(
            "The two tables have no column names in common".into(),
        ));
    }
    let key_at: Vec<usize> = key
        .iter()
        .map(|k| {
            columns
                .iter()
                .position(|c| c.eq_ignore_ascii_case(k))
                .ok_or_else(|| AppError::Invalid(format!("{k} is not a column of both tables")))
        })
        .collect::<AppResult<_>>()?;

    // The shared columns of each row, in the left table's order, whichever order the right table has them.
    let project = |t: &Table, row: &Vec<Value>| -> Vec<Cell> {
        columns
            .iter()
            .map(|c| {
                position(t.columns, c)
                    .and_then(|i| row.get(i))
                    .map(cell)
                    .unwrap_or(None)
            })
            .collect()
    };
    let index = |t: &Table, side: &str| -> AppResult<Indexed> {
        let mut rows = Vec::with_capacity(t.rows.len());
        let mut seen = HashMap::new();
        for row in t.rows {
            let r = project(t, row);
            let k: Vec<Cell> = key_at.iter().map(|&i| r[i].clone()).collect();
            if k.iter().any(Option::is_none) {
                return Err(AppError::Invalid(format!(
                    "A row in the {side} table has no value in a key column, so it cannot be matched"
                )));
            }
            if seen.insert(k.clone(), rows.len()).is_some() {
                let shown: Vec<String> = k.iter().map(|c| c.clone().unwrap_or_default()).collect();
                return Err(AppError::Invalid(format!(
                    "The key ({}) is not unique in the {side} table: {} appears more than once. Choose a different key.",
                    key.join(", "),
                    shown.join(", ")
                )));
            }
            rows.push(r);
        }
        Ok((rows, seen))
    };
    let (lrows, lmap) = index(&left, "left")?;
    let (rrows, rmap) = index(&right, "right")?;

    let mut rows = Vec::new();
    let mut identical = 0;
    for l in &lrows {
        let k: Vec<Cell> = key_at.iter().map(|&i| l[i].clone()).collect();
        match rmap.get(&k) {
            None => rows.push(DiffRow {
                kind: DiffKind::OnlyLeft,
                key: k,
                left: Some(l.clone()),
                right: None,
                differs: vec![],
            }),
            Some(&at) => {
                let r = &rrows[at];
                let differs: Vec<bool> = l.iter().zip(r).map(|(a, b)| a != b).collect();
                if differs.iter().any(|d| *d) {
                    rows.push(DiffRow {
                        kind: DiffKind::Changed,
                        key: k,
                        left: Some(l.clone()),
                        right: Some(r.clone()),
                        differs,
                    });
                } else {
                    identical += 1;
                }
            }
        }
    }
    for r in &rrows {
        let k: Vec<Cell> = key_at.iter().map(|&i| r[i].clone()).collect();
        if !lmap.contains_key(&k) {
            rows.push(DiffRow {
                kind: DiffKind::OnlyRight,
                key: k,
                left: None,
                right: Some(r.clone()),
                differs: vec![],
            });
        }
    }
    let only = |a: &[String], b: &[String]| {
        a.iter()
            .filter(|c| position(b, c).is_none())
            .cloned()
            .collect()
    };
    Ok(Diff {
        left_only_columns: only(left.columns, right.columns),
        right_only_columns: only(right.columns, left.columns),
        columns,
        identical,
        rows,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Script {
    pub text: String,
    /// Statements in the script, however many are shown.
    pub statements: usize,
}

/// Which table the script changes: it makes this side match the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Right,
    Left,
}

const MAX_SCRIPT_STATEMENTS: usize = 5000;

fn value_sql(driver: Driver, v: &Cell) -> String {
    match v {
        None => "NULL".into(),
        Some(s) => literal(driver, &s.replace('\0', "")),
    }
}

/// Statements that make the `target` table match the other one. `qt` is the
/// target's table name, already quoted for `driver`.
pub fn sync_script(
    diff: &Diff,
    key: &[String],
    driver: Driver,
    qt: &str,
    target: Target,
    label: &str,
) -> Script {
    let key_at: Vec<usize> = key
        .iter()
        .filter_map(|k| diff.columns.iter().position(|c| c.eq_ignore_ascii_case(k)))
        .collect();
    let mut statements = Vec::new();
    for row in &diff.rows {
        // `source` is the side whose values win.
        let (source, wins) = match target {
            Target::Right => (&row.left, DiffKind::OnlyLeft),
            Target::Left => (&row.right, DiffKind::OnlyRight),
        };
        let where_key = || {
            let parts: Vec<String> = key_at
                .iter()
                .zip(&row.key)
                .map(|(&i, v)| {
                    format!("{} = {}", q(driver, &diff.columns[i]), value_sql(driver, v))
                })
                .collect();
            format!("WHERE {}", parts.join(" AND "))
        };
        match (row.kind, source) {
            (DiffKind::Changed, Some(values)) => {
                let set: Vec<String> = diff
                    .columns
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| row.differs[*i])
                    .map(|(i, c)| format!("{} = {}", q(driver, c), value_sql(driver, &values[i])))
                    .collect();
                statements.push(format!(
                    "UPDATE {qt} SET {} {};",
                    set.join(", "),
                    where_key()
                ));
            }
            (kind, Some(values)) if kind == wins => {
                let names: Vec<String> = diff.columns.iter().map(|c| q(driver, c)).collect();
                let vals: Vec<String> = values.iter().map(|v| value_sql(driver, v)).collect();
                statements.push(format!(
                    "INSERT INTO {qt} ({}) VALUES ({});",
                    names.join(", "),
                    vals.join(", ")
                ));
            }
            // The row exists only on the target side: remove it.
            _ => statements.push(format!("DELETE FROM {qt} {};", where_key())),
        }
    }
    let n = statements.len();
    // The label is only a comment. A line break in it would end the comment and
    // leave the rest as SQL, so keep it to one line of plain characters.
    let label: String = label
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut text = format!(
        "-- {label} · {n} statement{}\n",
        if n == 1 { "" } else { "s" }
    );
    if n > MAX_SCRIPT_STATEMENTS {
        text.push_str(&format!("-- Showing the first {MAX_SCRIPT_STATEMENTS}\n"));
        statements.truncate(MAX_SCRIPT_STATEMENTS);
    }
    for s in statements {
        text.push_str(&s);
        text.push('\n');
    }
    Script {
        text,
        statements: n,
    }
}

pub fn quoted_table(driver: Driver, schema: &str, table: &str) -> String {
    qualified(driver, schema, table)
}

#[cfg(test)]
mod tests {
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
        assert_eq!(d.rows[1].key, [Some("3".to_string())]);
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
            [Some("1".to_string()), Some("1".to_string())]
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
}
