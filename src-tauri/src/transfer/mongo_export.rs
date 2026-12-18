//! Writing MongoDB documents out as JSON, JSON Lines, CSV or TSV.
//!
//! Documents arrive as canonical Extended JSON, so JSON files keep every
//! type (an ObjectId, a date, a 64-bit number) and can be loaded back with
//! `mongoimport`. CSV and TSV have no types: scalars become plain text and
//! nested documents and arrays stay as compact JSON in one cell.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::connection::config::Driver;
use crate::error::{AppError, AppResult};
use crate::transfer::export::{ExportOptions, Exporter};

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DocFormat {
    /// One array of documents.
    Json,
    /// One document per line.
    JsonLines,
    Csv,
    Tsv,
}

/// A date as ISO text from `{ "$date": ... }`, in either Extended JSON form.
fn date_text(inner: &Value) -> Option<String> {
    let millis = match inner {
        Value::String(s) => return Some(s.clone()),
        Value::Object(o) => o.get("$numberLong")?.as_str()?.parse::<i64>().ok()?,
        _ => return None,
    };
    mongodb::bson::DateTime::from_millis(millis)
        .try_to_rfc3339_string()
        .ok()
}

/// One value as a spreadsheet cell: text, or null when there is none.
fn cell(v: &Value) -> Value {
    match v {
        Value::Null => Value::Null,
        Value::String(s) => Value::String(s.clone()),
        Value::Bool(b) => Value::String(b.to_string()),
        Value::Number(n) => Value::String(n.to_string()),
        Value::Object(o) if o.len() == 1 => {
            let (key, inner) = o.iter().next().expect("one entry");
            let text = match (key.as_str(), inner) {
                (
                    "$oid" | "$numberInt" | "$numberLong" | "$numberDouble" | "$numberDecimal",
                    Value::String(s),
                ) => Some(s.clone()),
                ("$date", inner) => date_text(inner),
                _ => None,
            };
            Value::String(text.unwrap_or_else(|| v.to_string()))
        }
        other => Value::String(other.to_string()),
    }
}

/// Top-level field names in the order they first appear.
fn columns(docs: &[Value]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for doc in docs {
        if let Value::Object(fields) = doc {
            for key in fields.keys() {
                if seen.insert(key.clone()) {
                    names.push(key.clone());
                }
            }
        }
    }
    names
}

/// Most columns a CSV or TSV export holds. A collection with more distinct
/// top-level fields than this belongs in JSON.
const MAX_COLUMNS: usize = 2_000;
/// Most text one export builds.
const MAX_TEXT_BYTES: usize = 256 * 1024 * 1024;
/// Rows turned into text at a time, so the cells never exist all at once.
const CHUNK_ROWS: usize = 1_000;

/// The whole file as text.
pub fn format_documents(docs: &[Value], format: DocFormat) -> AppResult<String> {
    let failed = |e: serde_json::Error| AppError::Invalid(format!("Could not write JSON: {e}"));
    match format {
        DocFormat::Json => {
            let mut text = String::from("[");
            for (i, doc) in docs.iter().enumerate() {
                text.push_str(if i == 0 { "\n" } else { ",\n" });
                text.push_str(&serde_json::to_string_pretty(doc).map_err(failed)?);
            }
            text.push_str(if docs.is_empty() { "]\n" } else { "\n]\n" });
            Ok(text)
        }
        DocFormat::JsonLines => {
            let mut text = String::new();
            for doc in docs {
                text.push_str(&serde_json::to_string(doc).map_err(failed)?);
                text.push('\n');
            }
            Ok(text)
        }
        DocFormat::Csv | DocFormat::Tsv => {
            let names = columns(docs);
            if names.len() > MAX_COLUMNS {
                return Err(AppError::Invalid(format!(
                    "These documents have {} different fields, more than the {MAX_COLUMNS} a CSV can hold. Export as JSON, or project fewer fields.",
                    names.len()
                )));
            }
            let name = if format == DocFormat::Csv {
                "csv"
            } else {
                "tsv"
            };
            let options: ExportOptions =
                serde_json::from_value(json!({ "format": name })).map_err(failed)?;
            let mut exporter =
                Exporter::new(options, names.clone(), Driver::Mongodb, String::new())?;
            let mut text = exporter.begin();
            for chunk in docs.chunks(CHUNK_ROWS) {
                let rows: Vec<Vec<Value>> = chunk
                    .iter()
                    .map(|doc| {
                        names
                            .iter()
                            .map(|n| doc.get(n).map_or(Value::Null, cell))
                            .collect()
                    })
                    .collect();
                text.push_str(&exporter.rows(&rows));
                if text.len() > MAX_TEXT_BYTES {
                    return Err(AppError::Invalid(
                        "The export is larger than 256 MB. Narrow the filter or project fewer fields.".into(),
                    ));
                }
            }
            text.push_str(&exporter.end());
            Ok(text)
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/transfer/mongo_export.rs"]
mod tests;
