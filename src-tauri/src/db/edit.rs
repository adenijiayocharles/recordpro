//! Row edits made in the data grid: update, insert and delete. As with
//! structure changes, the front end sends structured edits and the SQL is
//! written here. Rows are found by primary key, so a table without one cannot
//! be edited.

use serde::Deserialize;

use super::change::{Planned, check_name, invalid};
use super::detail::{ColumnDetail, TableDetail};
use super::quote::{literal, q, qualified};
use crate::connection::config::Driver;
use crate::error::AppResult;

/// One column's value. `None` is NULL.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Value {
    pub column: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RowEdit {
    /// `key` is the row's primary key as it was loaded; `set` the new values.
    Update {
        key: Vec<Value>,
        set: Vec<Value>,
    },
    /// Columns left out take their defaults.
    Insert {
        values: Vec<Value>,
    },
    Delete {
        key: Vec<Value>,
    },
}

/// What the database says about a statement's row count. An UPDATE or DELETE
/// must touch exactly one row; MySQL reports 0 for an UPDATE that changed
/// nothing, which is fine.
pub fn row_count_problem(label: &str, affected: u64, mysql: bool) -> Option<String> {
    if !matches!(label, "UPDATE" | "DELETE") {
        return None;
    }
    if affected > 1 {
        return Some(format!(
            "The statement matched {affected} rows, but only one was expected. Nothing should be changed by it."
        ));
    }
    if affected == 0 && !(mysql && label == "UPDATE") {
        return Some(
            "The statement matched no row. It may have been changed or deleted since it was loaded."
                .into(),
        );
    }
    None
}

fn column<'a>(driver: Driver, d: &'a TableDetail, name: &str) -> AppResult<&'a ColumnDetail> {
    let found = d.columns.iter().find(|c| {
        if driver == Driver::Postgres {
            c.name == name
        } else {
            c.name.eq_ignore_ascii_case(name)
        }
    });
    match found {
        Some(c) => Ok(c),
        None => invalid(format!("There is no column {name} in this table")),
    }
}

fn value_sql(driver: Driver, v: &Option<String>) -> AppResult<String> {
    match v {
        None => Ok("NULL".into()),
        Some(text) if text.contains('\0') => invalid("A value cannot contain a NUL character"),
        Some(text) => Ok(literal(driver, text)),
    }
}

fn pk_columns(d: &TableDetail) -> Vec<&ColumnDetail> {
    d.columns
        .iter()
        .filter(|c| c.keys.iter().any(|k| k == "PK"))
        .collect()
}

/// `WHERE pk = 'v' AND ...`, for exactly the table's primary key columns.
fn where_key(driver: Driver, d: &TableDetail, key: &[Value]) -> AppResult<String> {
    let pks = pk_columns(d);
    if pks.is_empty() {
        return invalid(format!(
            "{} has no primary key, so its rows cannot be told apart. Rows can only be edited in tables with one.",
            d.name
        ));
    }
    let mut parts = Vec::new();
    for pk in &pks {
        let Some(v) = key.iter().find(|k| k.column.eq_ignore_ascii_case(&pk.name)) else {
            return invalid(format!("The primary key column {} is missing", pk.name));
        };
        let Some(text) = &v.value else {
            return invalid(format!("The primary key column {} cannot be NULL", pk.name));
        };
        parts.push(format!(
            "{} = {}",
            q(driver, &pk.name),
            value_sql(driver, &Some(text.clone()))?
        ));
    }
    if key.len() != pks.len() {
        return invalid("The key names columns that are not the primary key");
    }
    Ok(format!("WHERE {}", parts.join(" AND ")))
}

fn assignments(driver: Driver, d: &TableDetail, set: &[Value]) -> AppResult<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    for v in set {
        let c = column(driver, d, &v.column)?;
        if out.iter().any(|(n, _)| n.eq_ignore_ascii_case(&c.name)) {
            return invalid(format!("Column {} is set twice", c.name));
        }
        out.push((c.name.clone(), value_sql(driver, &v.value)?));
    }
    Ok(out)
}

pub fn plan_edits(
    driver: Driver,
    schema: &str,
    table: &str,
    existing: &TableDetail,
    edits: &[RowEdit],
) -> AppResult<Vec<Planned>> {
    if existing.kind == super::TableKind::View {
        return invalid("Views cannot be edited here");
    }
    check_name("Table name", table)?;
    let qt = qualified(driver, schema, table);
    let mut out = Vec::new();
    for (i, edit) in edits.iter().enumerate() {
        let (label, sql) = match edit {
            RowEdit::Update { key, set } => {
                let set = assignments(driver, existing, set)?;
                if set.is_empty() {
                    return invalid(format!("Edit {}: there is nothing to update", i + 1));
                }
                let w = where_key(driver, existing, key).map_err(|e| prefix(i, e))?;
                let list: Vec<String> = set
                    .iter()
                    .map(|(n, v)| format!("{} = {v}", q(driver, n)))
                    .collect();
                ("UPDATE", format!("UPDATE {qt} SET {} {w}", list.join(", ")))
            }
            RowEdit::Insert { values } => {
                let vals = assignments(driver, existing, values).map_err(|e| prefix(i, e))?;
                let sql = if vals.is_empty() {
                    match driver {
                        Driver::Mysql => format!("INSERT INTO {qt} () VALUES ()"),
                        _ => format!("INSERT INTO {qt} DEFAULT VALUES"),
                    }
                } else {
                    let names: Vec<String> = vals.iter().map(|(n, _)| q(driver, n)).collect();
                    let values: Vec<&str> = vals.iter().map(|(_, v)| v.as_str()).collect();
                    format!(
                        "INSERT INTO {qt} ({}) VALUES ({})",
                        names.join(", "),
                        values.join(", ")
                    )
                };
                ("INSERT", sql)
            }
            RowEdit::Delete { key } => {
                let w = where_key(driver, existing, key).map_err(|e| prefix(i, e))?;
                ("DELETE", format!("DELETE FROM {qt} {w}"))
            }
        };
        out.push(Planned {
            sql,
            label: label.into(),
            change: i,
            no_transaction: false,
            destructive: false,
        });
    }
    Ok(out)
}

fn prefix(i: usize, e: crate::error::AppError) -> crate::error::AppError {
    crate::error::AppError::Invalid(format!("Edit {}: {e}", i + 1))
}

/// For "show affected rows first": a SELECT of the row each update or delete
/// will touch (`None` for inserts, which touch nothing yet).
pub fn current_row_queries(
    driver: Driver,
    schema: &str,
    table: &str,
    existing: &TableDetail,
    edits: &[RowEdit],
) -> AppResult<Vec<Option<String>>> {
    let qt = qualified(driver, schema, table);
    edits
        .iter()
        .enumerate()
        .map(|(i, e)| match e {
            RowEdit::Update { key, .. } | RowEdit::Delete { key } => {
                let w = where_key(driver, existing, key).map_err(|e| prefix(i, e))?;
                Ok(Some(format!("SELECT * FROM {qt} {w}")))
            }
            RowEdit::Insert { .. } => Ok(None),
        })
        .collect()
}

#[cfg(test)]
mod tests {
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
}
