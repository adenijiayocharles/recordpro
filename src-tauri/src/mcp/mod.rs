//! What an AI assistant connected through `--mcp` may do.

pub mod paths;
pub mod query;
pub mod service;

/// Why a request was not carried out, as the assistant is told it.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal(pub String);

impl Refusal {
    pub fn new(why: impl Into<String>) -> Self {
        Self(why.into())
    }
}

impl From<crate::error::AppError> for Refusal {
    fn from(e: crate::error::AppError) -> Self {
        Self(e.to_string())
    }
}
