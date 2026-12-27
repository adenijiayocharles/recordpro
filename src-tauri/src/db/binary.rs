//! Bytes in a result. A cell that holds binary data is sent as
//! `{"$binary": length, "$hex": "…"}`, never as text that stands in for it, so
//! that exports, comparisons and row keys work with the real bytes. No SQL
//! driver returns an object for any other value.

use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::{Value, json};

use crate::connection::config::Driver;

/// The most bytes of one value sent to the window. A longer one carries only its
/// length, and cannot be copied, edited or matched there. Reading a whole table
/// for export or compare has no limit.
pub const SHOWN_LIMIT: usize = 16 * 1024;

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{b:02X}");
    }
    out
}

pub fn cell(bytes: &[u8], limit: Option<usize>) -> Value {
    if limit.is_some_and(|l| bytes.len() > l) {
        // Not the bytes, but enough to tell whether they are still the same.
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        json!({ "$binary": bytes.len(), "$check": format!("{:016X}", hasher.finish()) })
    } else {
        json!({ "$binary": bytes.len(), "$hex": hex(bytes) })
    }
}

/// An infinite number, which JSON cannot hold: `{"$real": "-Infinity"}`.
/// Only SQLite returns one as a number.
pub fn infinite(v: f64) -> Value {
    json!({ "$real": if v > 0.0 { "Infinity" } else { "-Infinity" } })
}

/// The name of an infinite number, and how SQLite writes it.
pub fn real(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "Infinity" => Some(("Infinity", "9e999")),
        "-Infinity" => Some(("-Infinity", "-9e999")),
        _ => None,
    }
}

pub fn real_parts(v: &Value) -> Option<(&'static str, &'static str)> {
    real(v.as_object()?.get("$real")?.as_str()?)
}

/// The hex of a binary cell: `Some(None)` when it was too long to be sent.
pub fn parts(v: &Value) -> Option<(u64, Option<&str>)> {
    let o = v.as_object()?;
    Some((
        o.get("$binary")?.as_u64()?,
        o.get("$hex").and_then(Value::as_str),
    ))
}

/// `X'0A1B'`, for MySQL and SQLite. `None` unless `hex` is whole bytes of hex,
/// which also means nothing else can reach the statement through it.
/// PostgreSQL sends bytes as text, so it never needs this.
pub fn literal(driver: Driver, hex: &str) -> Option<String> {
    let whole = hex.len().is_multiple_of(2) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    (whole && matches!(driver, Driver::Mysql | Driver::Sqlite)).then(|| format!("X'{hex}'"))
}

/// How a binary cell reads in a text file.
pub fn text(length: u64, hex: Option<&str>) -> String {
    match hex {
        Some(h) => format!("0x{h}"),
        None => format!("<binary {length} bytes>"),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/db/binary.rs"]
mod tests;
