//! A schema written to a file that builds a working copy of it on another server.

pub mod output;
pub mod data;
pub mod mysql;
pub mod order;
pub mod postgres;
pub mod sqlite;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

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
#[derive(Debug, Clone, Deserialize)]
pub struct ExportRequest {
    pub schema: String,
    pub contents: Contents,
    pub kinds: BTreeSet<ObjectKind>,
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
