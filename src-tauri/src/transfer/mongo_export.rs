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
mod tests {
    use super::*;

    fn docs() -> Vec<Value> {
        vec![
            json!({
                "_id": { "$oid": "6571a3c9e1b2f4a8d9c01a21" },
                "name": "=SUM(A1)",
                "n": { "$numberLong": "9000000000" },
                "at": { "$date": { "$numberLong": "1765703564000" } },
                "tags": ["a", "b"],
            }),
            json!({ "_id": { "$oid": "6571a3d0e1b2f4a8d9c01a58" }, "extra": true, "gone": null }),
        ]
    }

    #[test]
    fn json_keeps_extended_types_and_is_one_array() {
        let text = format_documents(&docs(), DocFormat::Json).unwrap();
        let back: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back, Value::Array(docs()));
        assert_eq!(format_documents(&[], DocFormat::Json).unwrap(), "[]\n");
    }

    #[test]
    fn json_lines_is_one_document_per_line() {
        let text = format_documents(&docs(), DocFormat::JsonLines).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(serde_json::from_str::<Value>(lines[1]).unwrap(), docs()[1]);
    }

    #[test]
    fn csv_has_a_column_per_field_and_plain_text_cells() {
        let text = format_documents(&docs(), DocFormat::Csv).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("_id,name,n,at,tags,extra,gone"));
        // The formula in `name` is guarded, the date is ISO text, the array stays JSON.
        assert_eq!(
            lines.next(),
            Some(
                "6571a3c9e1b2f4a8d9c01a21,'=SUM(A1),9000000000,2025-12-14T09:12:44Z,\"[\"\"a\"\",\"\"b\"\"]\",,"
            )
        );
        assert_eq!(lines.next(), Some("6571a3d0e1b2f4a8d9c01a58,,,,,true,"));
    }

    #[test]
    fn a_csv_with_too_many_columns_is_refused() {
        let wide: Value = (0..=MAX_COLUMNS)
            .map(|i| (format!("f{i}"), json!(1)))
            .collect::<serde_json::Map<_, _>>()
            .into();
        let e = format_documents(std::slice::from_ref(&wide), DocFormat::Csv)
            .unwrap_err()
            .to_string();
        assert!(e.contains("different fields"), "{e}");
        // JSON has no such limit.
        assert!(format_documents(std::slice::from_ref(&wide), DocFormat::Json).is_ok());
    }

    #[test]
    fn many_rows_are_written_in_order_across_chunks() {
        let docs: Vec<Value> = (0..CHUNK_ROWS * 2 + 5).map(|i| json!({ "i": i })).collect();
        let text = format_documents(&docs, DocFormat::Csv).unwrap();
        assert_eq!(text.lines().count(), docs.len() + 1);
        assert_eq!(
            text.lines().last(),
            Some(format!("{}", docs.len() - 1).as_str())
        );
    }

    #[test]
    fn tsv_uses_tabs() {
        let text = format_documents(&docs()[1..], DocFormat::Tsv).unwrap();
        assert!(text.lines().next().unwrap().contains('\t'));
    }
}
