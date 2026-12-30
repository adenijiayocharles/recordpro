//! Functions and stored procedures (MySQL and MariaDB).

use serde::{Deserialize, Serialize};

use crate::db::{QueryError, QueryResult};

pub mod mysql;
pub mod text;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutineKind {
    Function,
    Procedure,
}

impl RoutineKind {
    /// The word SQL uses for it.
    pub fn sql(self) -> &'static str {
        match self {
            RoutineKind::Function => "FUNCTION",
            RoutineKind::Procedure => "PROCEDURE",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RoutineInfo {
    pub name: String,
    pub kind: RoutineKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamMode {
    In,
    Out,
    Inout,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    pub mode: ParamMode,
    /// The bare type (`decimal`), and as it was declared (`decimal(8,2)`).
    pub data_type: String,
    pub type_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineDetail {
    pub name: String,
    pub kind: RoutineKind,
    /// `None` when the server does not let this user see the code.
    pub definition: Option<String>,
    /// The settings it was written under, which a save keeps.
    pub sql_mode: String,
    pub charset: String,
    pub collation: String,
    pub parameters: Vec<Parameter>,
    /// The type a function returns.
    pub returns: Option<String>,
    /// Set by the window after a save lost the routine, so that the next one
    /// creates it again under these settings.
    #[serde(default)]
    pub gone: bool,
}

/// What saving a routine will run, and what it may cost.
#[derive(Debug, Clone, Serialize)]
pub struct SavePlan {
    pub statements: Vec<String>,
    /// Permissions on the routine itself, granted again afterwards.
    pub grants: Vec<String>,
    /// This user may not see them, so they may be lost.
    pub grants_unknown: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SaveOutcome {
    /// `warnings` are permissions that could not be granted again.
    Saved {
        name: String,
        kind: RoutineKind,
        warnings: Vec<String>,
    },
    /// The new code failed and the old code is back. `warnings` are permissions
    /// that could not be granted again.
    Restored {
        error: String,
        warnings: Vec<String>,
    },
    /// The routine could not be put back, or could not be checked. `definition`
    /// is what it was and `grants` the permissions it held.
    Lost {
        error: String,
        definition: String,
        grants: Vec<String>,
    },
}

/// What running a routine gave back.
#[derive(Debug, Clone, Serialize)]
pub struct RoutineRun {
    /// Each result that had rows, in order.
    pub results: Vec<QueryResult>,
    /// The `OUT` and `INOUT` values, as one row.
    pub output: Option<QueryResult>,
    /// There were more results than are shown.
    pub more_results: bool,
    pub error: Option<QueryError>,
}
