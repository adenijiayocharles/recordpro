//! Comparing two tables row by row, and writing the statements that would make
//! one match the other. The statements are only text: nothing here runs them.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;

use crate::connection::config::Driver;
use crate::db::quote::{literal, q};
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

#[cfg(test)]
#[path = "../../tests/unit/transfer/compare.rs"]
mod tests;
