//! Database layer. Phase 1 has SQLite only; later drivers get their own module
//! next to `sqlite` and return the same types where the data is tabular.

pub mod sample;
pub mod sqlite;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ColumnInfo {
    pub name: String,
    /// Declared type, exactly as written in the schema (may be empty in SQLite).
    pub data_type: String,
    pub not_null: bool,
    pub primary_key: bool,
    pub foreign_key: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TableKind {
    Table,
    View,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TableInfo {
    pub name: String,
    pub kind: TableKind,
    pub columns: Vec<ColumnInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Schema {
    pub version: String,
    pub tables: Vec<TableInfo>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SortDir {
    Asc,
    Desc,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sort {
    pub column: String,
    pub dir: SortDir,
}

#[derive(Debug, Clone, Serialize)]
pub struct Page {
    pub rows: Vec<Vec<serde_json::Value>>,
    /// Rows in the whole table, ignoring paging.
    pub total: i64,
}
