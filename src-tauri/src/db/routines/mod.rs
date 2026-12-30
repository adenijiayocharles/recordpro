//! Functions and stored procedures (MySQL and MariaDB).

use serde::{Deserialize, Serialize};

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
    /// `None` when the server does not let this user see the code.
    pub definition: Option<String>,
    /// The settings it was written under, which a save keeps.
    pub sql_mode: String,
    pub charset: String,
    pub collation: String,
    pub parameters: Vec<Parameter>,
    /// The type a function returns.
    pub returns: Option<String>,
}
