//! Row edits made in the data grid: update, insert and delete. As with
//! structure changes, the front end sends structured edits and the SQL is
//! written here. Rows are found by primary key, so a table without one cannot
//! be edited.

use serde::Deserialize;

use super::binary;
use super::change::Guard;
use super::change::{Planned, check_name, invalid};
use super::detail::{ColumnDetail, TableDetail};
use super::quote::{literal, q, qualified};
use crate::connection::config::Driver;
use crate::error::AppResult;

/// One column's value. `None` is NULL.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(from = "Sent")]
pub struct Value {
    pub column: String,
    pub value: Option<String>,
    pub kind: Kind,
}

/// A cell as it was loaded.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Loaded {
    pub column: String,
    pub cell: serde_json::Value,
}

/// Why an update may not go ahead: someone changed a value it replaces.
pub fn stale(
    expected: &[(String, serde_json::Value)],
    now: &[serde_json::Value],
) -> Option<String> {
    use serde_json::Value as Json;
    // The window's numbers come back without a trailing `.0`.
    let same = |a: &Json, b: &Json| match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    };
    let changed: Vec<&str> = expected
        .iter()
        .zip(now)
        .filter(|((_, then), now)| !same(then, now) && !crate::db::binary::unchanged(then, now))
        .map(|((column, _), _)| column.as_str())
        .collect();
    (!changed.is_empty()).then(|| {
        format!(
            "Someone else changed {} since this row was loaded, so nothing was saved over it. Discard this change, reload the table and make it again.",
            changed.join(", ")
        )
    })
}

/// What `Value::value` holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Text,
    /// The hex of binary data.
    Binary,
    /// An infinite number, by name.
    Real,
}

/// As the window sends it: text, or a binary cell as it was given one.
#[derive(Deserialize)]
struct Sent {
    column: String,
    value: Option<SentValue>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SentValue {
    Text(String),
    Binary {
        #[serde(rename = "$binary")]
        _length: u64,
        #[serde(rename = "$hex")]
        hex: Option<String>,
    },
    Real {
        #[serde(rename = "$real")]
        name: String,
    },
}

/// Stands for a binary value too long to have been sent: it is not hex, so no
/// statement can be written with it.
const NOT_SENT: &str = "?";

impl From<Sent> for Value {
    fn from(sent: Sent) -> Self {
        let (value, kind) = match sent.value {
            None => (None, Kind::Text),
            Some(SentValue::Text(t)) => (Some(t), Kind::Text),
            Some(SentValue::Binary { hex, .. }) => {
                (Some(hex.unwrap_or_else(|| NOT_SENT.into())), Kind::Binary)
            }
            Some(SentValue::Real { name }) => (Some(name), Kind::Real),
        };
        Self {
            column: sent.column,
            value,
            kind,
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RowEdit {
    /// `key` is the row's primary key as it was loaded; `set` the new values.
    Update {
        key: Vec<Value>,
        set: Vec<Value>,
        /// What the changed columns held when the row was loaded.
        #[serde(default)]
        expect: Vec<Loaded>,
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
/// must match exactly one row. The MySQL driver asks for matched rows rather
/// than changed ones, so 0 means the row is not there on every database.
pub fn row_count_problem(label: &str, affected: u64) -> Option<String> {
    if !matches!(label, "UPDATE" | "DELETE") {
        return None;
    }
    if affected > 1 {
        return Some(format!(
            "The statement matched {affected} rows, but only one was expected."
        ));
    }
    if affected == 0 {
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

fn value_sql(driver: Driver, v: &Value) -> AppResult<String> {
    match &v.value {
        None => Ok("NULL".into()),
        Some(name) if v.kind == Kind::Real => match binary::real(name) {
            Some((_, sql)) if driver == Driver::Sqlite => Ok(sql.into()),
            _ => invalid(format!("{} cannot hold that number here", v.column)),
        },
        Some(hex) if v.kind == Kind::Binary => match binary::literal(driver, hex) {
            Some(sql) => Ok(sql),
            None => invalid(format!(
                "The binary value in {} is too large to copy or match here",
                v.column
            )),
        },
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
        if v.value.is_none() {
            return invalid(format!("The primary key column {} cannot be NULL", pk.name));
        }
        parts.push(format!(
            "{} = {}",
            q(driver, &pk.name),
            value_sql(driver, v)?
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
        out.push((c.name.clone(), value_sql(driver, v)?));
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
        let mut guard = None;
        let (label, sql) = match edit {
            RowEdit::Update { key, set, expect } => {
                let set = assignments(driver, existing, set)?;
                if set.is_empty() {
                    return invalid(format!("Edit {}: there is nothing to update", i + 1));
                }
                let w = where_key(driver, existing, key).map_err(|e| prefix(i, e))?;
                let list: Vec<String> = set
                    .iter()
                    .map(|(n, v)| format!("{} = {v}", q(driver, n)))
                    .collect();
                if !expect.is_empty() {
                    let columns = expect
                        .iter()
                        .map(|l| Ok(q(driver, &column(driver, existing, &l.column)?.name)))
                        .collect::<AppResult<Vec<_>>>()
                        .map_err(|e| prefix(i, e))?;
                    // The servers keep others off the row until this commits.
                    let lock = match driver {
                        Driver::Sqlite => "",
                        _ => " FOR UPDATE",
                    };
                    guard = Some(Guard {
                        sql: format!("SELECT {} FROM {qt} {w}{lock}", columns.join(", ")),
                        expected: expect
                            .iter()
                            .map(|l| (l.column.clone(), l.cell.clone()))
                            .collect(),
                    });
                }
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
            guard,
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
#[path = "../../tests/unit/db/edit.rs"]
mod tests;
