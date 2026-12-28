//! A schema written to a file that builds a working copy of it on another server.

pub mod choose;
pub mod data;
pub mod mysql;
pub mod order;
pub mod output;
pub mod postgres;
pub mod sqlite;
pub mod tools;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::AppResult;
use crate::transfer::schema_export::tools::find;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Contents {
    StructureAndData,
    Structure,
    Data,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Tables,
    Views,
    MaterializedViews,
    Functions,
    Triggers,
    Events,
    Types,
    Sequences,
    Grants,
}

/// What the user asked for.
/// Which exporter writes the script.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    /// The database maker's dump tool.
    Tool,
    #[default]
    BuiltIn,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExportRequest {
    pub schema: String,
    pub contents: Contents,
    pub kinds: BTreeSet<ObjectKind>,
    #[serde(default)]
    pub engine: Engine,
}

impl ExportRequest {
    pub fn wants(&self, kind: ObjectKind) -> bool {
        self.kinds.contains(&kind)
    }
    pub fn structure(&self) -> bool {
        self.contents != Contents::Data
    }
    pub fn data(&self) -> bool {
        self.contents != Contents::Structure
    }
}

/// One kind of object the schema holds, and how many.
#[derive(Debug, Clone, Serialize)]
pub struct KindCount {
    pub kind: ObjectKind,
    pub count: u64,
}

/// What the dialog needs to offer an export of one schema.
#[derive(Debug, Clone, Serialize)]
pub struct ExportInfo {
    pub kinds: Vec<KindCount>,
    /// `(a, b)`: something of kind `a` uses something of kind `b`.
    pub needs: Vec<(ObjectKind, ObjectKind)>,
    pub not_included: Vec<String>,
    /// The database's dump tool, where it has one: whether it can be used, and
    /// what its script would leave out.
    pub tool: Option<find::ToolStatus>,
    pub tool_not_included: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportReport {
    pub path: String,
    pub bytes: u64,
    pub exporter: String,
}

/// Only the kinds there is something of.
fn present(counts: &[(ObjectKind, u64)]) -> Vec<KindCount> {
    counts
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|&(kind, count)| KindCount { kind, count })
        .collect()
}

pub async fn info(db: &Db, schema: &str) -> AppResult<ExportInfo> {
    let (kinds, needs, not_included) = match db {
        Db::Sqlite(pool) => {
            let kinds = present(&sqlite::counts(pool).await?);
            (
                kinds,
                sqlite::NEEDS.to_vec(),
                sqlite::unsupported(pool).await?,
            )
        }
        Db::Postgres(pool) => (
            present(&postgres::counts(pool, schema).await?),
            postgres::needs(pool, schema).await?,
            postgres::unsupported(pool, schema).await?,
        ),
        Db::MySql(pool) => (
            present(&mysql::counts(pool, schema).await?),
            mysql::needs(pool, schema).await?,
            mysql::unsupported(pool, schema).await?,
        ),
        _ => return Err(crate::db::not_sql()),
    };
    let held = |kind| kinds.iter().any(|k: &KindCount| k.kind == kind);
    let needs = needs
        .into_iter()
        .filter(|&(a, b)| held(a) && held(b))
        .collect();
    Ok(ExportInfo {
        kinds,
        needs,
        not_included,
        tool: None,
        tool_not_included: Vec::new(),
    })
}

/// Write the schema to `out`. Returns which exporter did it.
pub async fn export(db: &Db, req: &ExportRequest, out: &mut output::Output) -> AppResult<String> {
    match db {
        Db::Sqlite(pool) => sqlite::export(pool, req, out).await?,
        Db::Postgres(pool) => postgres::export(pool, req, out).await?,
        Db::MySql(pool) => mysql::export(pool, req, out).await?,
        _ => return Err(crate::db::not_sql()),
    }
    Ok("built in".into())
}

/// The structure part of the script as text, for showing before it is saved.
pub async fn preview(db: &Db, mut req: ExportRequest, limit: usize) -> AppResult<String> {
    req.contents = Contents::Structure;
    req.engine = Engine::BuiltIn;
    let mut out = output::Output::preview(limit);
    export(db, &req, &mut out).await?;
    Ok(out.text())
}

#[cfg(test)]
#[path = "../../../tests/unit/transfer/schema_export/info.rs"]
mod tests;
