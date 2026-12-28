//! Writing rows out as CSV, TSV, JSON, SQL INSERT statements or a Markdown
//! table. Formatting is pure (and tested); files are written by `write_file`.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::connection::config::Driver;
use crate::db::binary;
use crate::db::quote::{literal, q};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Csv,
    Tsv,
    Json,
    SqlInsert,
    Markdown,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Quoting {
    WhenNeeded,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Latin1,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExportOptions {
    pub format: Format,
    /// CSV only: one character.
    #[serde(default = "comma")]
    pub delimiter: String,
    #[serde(default = "when_needed")]
    pub quoting: Quoting,
    /// Text written for NULL in CSV, TSV and Markdown.
    #[serde(default)]
    pub null_text: String,
    #[serde(default = "utf8")]
    pub encoding: Encoding,
    #[serde(default = "yes")]
    pub header: bool,
    /// CSV and TSV: a text cell that starts with `=`, `+`, `-`, `@`, a tab or a
    /// carriage return gets a leading `'`, so a spreadsheet shows it as text
    /// instead of running it as a formula. Plain numbers are left alone.
    #[serde(default = "yes")]
    pub guard_formulas: bool,
}

fn comma() -> String {
    ",".into()
}
fn when_needed() -> Quoting {
    Quoting::WhenNeeded
}
fn utf8() -> Encoding {
    Encoding::Utf8
}
fn yes() -> bool {
    true
}

/// Writes one export a chunk at a time: `begin`, then `rows` as often as needed, then `end`.
pub struct Exporter {
    opts: ExportOptions,
    columns: Vec<String>,
    driver: Driver,
    /// `schema.table`, already quoted, for SQL INSERT.
    table: String,
    delimiter: char,
    wrote_row: bool,
    /// By column: left out of SQL INSERT.
    computed: Vec<bool>,
    overriding: bool,
    sequences: Vec<String>,
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(match binary::parts(other) {
            Some((length, hex)) => binary::text(length, hex),
            None => {
                binary::real_parts(other).map_or_else(|| other.to_string(), |(name, _)| name.into())
            }
        }),
    }
}

/// Refuses rows from the window that hold a binary value too long to have been
/// sent, rather than writing something that stands in for it.
pub fn check_complete(rows: &[Vec<Value>]) -> AppResult<()> {
    let cut = rows
        .iter()
        .flatten()
        .any(|v| matches!(binary::parts(v), Some((_, None))));
    if cut {
        return Err(AppError::Invalid(
            "These rows hold binary values too large to export from a result. Export the table itself instead.".into(),
        ));
    }
    Ok(())
}

impl Exporter {
    /// For SQL INSERT from a table: leave out the columns the database
    /// computes, which refuse a value, and let PostgreSQL take the numbers of
    /// an identity column as they are.
    pub fn match_table(&mut self, table: &crate::db::detail::TableDetail) {
        let kind = |c: &crate::db::detail::ColumnDetail, k: &str| c.generated.as_deref() == Some(k);
        self.computed = table.columns.iter().map(|c| kind(c, "generated")).collect();
        // Columns a sequence numbers, which loaded rows do not move on.
        self.sequences = table
            .columns
            .iter()
            .filter(|c| {
                self.driver == Driver::Postgres
                    && (kind(c, "identity")
                        || c.default
                            .as_deref()
                            .is_some_and(|d| d.starts_with("nextval(")))
            })
            .map(|c| c.name.clone())
            .collect();
        self.overriding =
            self.driver == Driver::Postgres && table.columns.iter().any(|c| kind(c, "identity"));
    }

    pub fn new(
        opts: ExportOptions,
        columns: Vec<String>,
        driver: Driver,
        table: String,
    ) -> AppResult<Self> {
        let delimiter = match opts.format {
            Format::Tsv => '\t',
            _ => {
                let mut it = opts.delimiter.chars();
                match (it.next(), it.next()) {
                    (Some(c), None) if c != '"' && c != '\n' && c != '\r' => c,
                    _ => {
                        return Err(AppError::Invalid(
                            "The delimiter must be one character, other than a quote or a line break"
                                .into(),
                        ));
                    }
                }
            }
        };
        Ok(Self {
            opts,
            columns,
            driver,
            table,
            delimiter,
            wrote_row: false,
            computed: Vec::new(),
            overriding: false,
            sequences: Vec::new(),
        })
    }

    fn field(&self, text: &str) -> String {
        let guarded;
        let text = if self.opts.guard_formulas && is_formula_like(text) {
            guarded = format!("'{text}");
            guarded.as_str()
        } else {
            text
        };
        let needs = text.contains(self.delimiter)
            || text.contains('"')
            || text.contains('\n')
            || text.contains('\r');
        match self.opts.quoting {
            Quoting::Never => text.to_string(),
            Quoting::Always => format!("\"{}\"", text.replace('"', "\"\"")),
            Quoting::WhenNeeded if needs => format!("\"{}\"", text.replace('"', "\"\"")),
            Quoting::WhenNeeded => text.to_string(),
        }
    }

    fn delimited_line(&self, cells: impl Iterator<Item = String>) -> String {
        let d = self.delimiter.to_string();
        let mut line = cells.collect::<Vec<_>>().join(&d);
        line.push('\n');
        line
    }

    pub fn begin(&self) -> String {
        match self.opts.format {
            Format::Csv | Format::Tsv if self.opts.header => {
                self.delimited_line(self.columns.iter().map(|c| self.field(c)))
            }
            Format::Json => "[".into(),
            Format::Markdown if self.opts.header => {
                let head = self
                    .columns
                    .iter()
                    .map(|c| md(c))
                    .collect::<Vec<_>>()
                    .join(" | ");
                let rule = self
                    .columns
                    .iter()
                    .map(|_| "---")
                    .collect::<Vec<_>>()
                    .join(" | ");
                format!("| {head} |\n| {rule} |\n")
            }
            _ => String::new(),
        }
    }

    pub fn rows(&mut self, rows: &[Vec<Value>]) -> String {
        let mut out = String::new();
        for row in rows {
            match self.opts.format {
                Format::Csv | Format::Tsv => {
                    out.push_str(&self.delimited_line(row.iter().map(|v| match text_of(v) {
                        None => self.opts.null_text.clone(),
                        Some(t) => self.field(&t),
                    })));
                }
                Format::Json => {
                    let object: serde_json::Map<String, Value> =
                        self.columns
                            .iter()
                            .cloned()
                            .zip(row.iter().map(|v| match binary::parts(v) {
                                Some((length, hex)) => Value::String(binary::text(length, hex)),
                                None => binary::real_parts(v).map_or_else(
                                    || v.clone(),
                                    |(name, _)| Value::String(name.into()),
                                ),
                            }))
                            .collect();
                    out.push_str(if self.wrote_row { ",\n  " } else { "\n  " });
                    out.push_str(&serde_json::to_string(&object).unwrap_or_else(|_| "{}".into()));
                }
                Format::SqlInsert => {
                    let kept = |i: &usize| !self.computed.get(*i).copied().unwrap_or(false);
                    let names = (0..self.columns.len())
                        .filter(kept)
                        .map(|i| q(self.driver, &self.columns[i]))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let values = (0..row.len())
                        .filter(kept)
                        .map(|i| self.sql_value(&row[i]))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let overriding = if self.overriding {
                        " OVERRIDING SYSTEM VALUE"
                    } else {
                        ""
                    };
                    out.push_str(&format!(
                        "INSERT INTO {} ({names}){overriding} VALUES ({values});\n",
                        self.table
                    ));
                }
                Format::Markdown => {
                    let cells = row
                        .iter()
                        .map(|v| md(&text_of(v).unwrap_or_else(|| self.opts.null_text.clone())))
                        .collect::<Vec<_>>()
                        .join(" | ");
                    out.push_str(&format!("| {cells} |\n"));
                }
            }
            self.wrote_row = true;
        }
        out
    }

    pub fn end(&self) -> String {
        match self.opts.format {
            Format::Json if self.wrote_row => "\n]\n".into(),
            Format::Json => "]\n".into(),
            Format::SqlInsert if self.wrote_row => self.move_sequences(),
            _ => String::new(),
        }
    }

    fn move_sequences(&self) -> String {
        let table = literal(self.driver, &self.table);
        self.sequences
            .iter()
            .map(|c| {
                format!(
                    "SELECT pg_catalog.setval(pg_catalog.pg_get_serial_sequence({table}, {}), (SELECT pg_catalog.max({}) FROM {}));\n",
                    literal(self.driver, c),
                    q(self.driver, c),
                    self.table
                )
            })
            .collect()
    }

    fn sql_value(&self, v: &Value) -> String {
        match v {
            Value::Null => "NULL".into(),
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => literal(self.driver, &s.replace('\0', "")),
            other => match binary::parts(other) {
                // Every row written as SQL holds its bytes (`check_complete`,
                // and whole-table reads have no limit).
                Some((length, hex)) => hex
                    .and_then(|h| binary::literal(self.driver, h))
                    .unwrap_or_else(|| binary::text(length, hex)),
                None => match binary::real_parts(other) {
                    Some((_, sql)) => sql.into(),
                    None => literal(self.driver, &other.to_string()),
                },
            },
        }
    }
}

/// Starts the way a spreadsheet formula does, and is not just a number.
fn is_formula_like(text: &str) -> bool {
    text.starts_with(['=', '+', '-', '@', '\t', '\r']) && text.trim().parse::<f64>().is_err()
}

/// A Markdown table cell: the pipe and line breaks would end it.
fn md(text: &str) -> String {
    text.replace('|', "\\|")
        .replace("\r\n", "<br>")
        .replace(['\n', '\r'], "<br>")
}

/// The text as bytes in the chosen encoding. Latin-1 cannot hold every character: those become `?`.
pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => {
            let mut out = vec![0xEF, 0xBB, 0xBF];
            out.extend_from_slice(text.as_bytes());
            out
        }
        Encoding::Latin1 => text
            .chars()
            .map(|c| u8::try_from(c as u32).unwrap_or(b'?'))
            .collect(),
    }
}

/// One piece of a larger export in the chosen encoding. The byte order mark
/// belongs to the start of the file, so the caller writes it (`bom`).
pub fn encode_chunk(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => text.as_bytes().to_vec(),
        Encoding::Latin1 => encode(text, Encoding::Latin1),
    }
}

pub const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// `~` and `~/` at the start of a path mean the home folder.
pub fn expand_path(path: &str) -> PathBuf {
    crate::platform::expand_home(path.trim())
}

/// File types the app writes: exports, saved DDL, document dumps and diagrams.
const WRITE_EXTENSIONS: &[&str] = &[
    "csv", "tsv", "txt", "json", "jsonl", "ndjson", "sql", "md", "markdown", "svg",
];
/// File types the importer reads.
pub const READ_EXTENSIONS: &[&str] = &["csv", "tsv", "txt"];

/// Which files the app agrees to read or write on the front end's say-so.
/// The path comes from a text box, so it is limited to the kinds of file this
/// app deals in and kept out of hidden folders (`~/.ssh`, `~/.config`) and
/// hidden files (`~/.zshrc`); that keeps a stray or hostile request from
/// replacing a shell profile or reading a private key.
pub fn check_data_path(path: &Path, allowed: &[&str]) -> AppResult<()> {
    use std::path::Component;
    let hidden = path
        .components()
        .any(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().starts_with('.')));
    if hidden {
        return Err(AppError::Invalid(
            "Files and folders whose names start with a dot are not allowed here".into(),
        ));
    }
    // The app's own data (connections.json, history) and the user's Library
    // are not places an export belongs.
    let in_library =
        crate::platform::home_dir().is_some_and(|h| path.starts_with(h.join("Library")));
    // Without case: neither macOS nor Windows tells `AppData` from `appdata`.
    let named = |name: &str| {
        path.components()
            .any(|c| matches!(c, Component::Normal(n) if n.eq_ignore_ascii_case(name)))
    };
    let app_data = named("com.recordpro.app") || (named("AppData") && !in_temp_folder(path));
    if in_library || app_data {
        return Err(AppError::Invalid(
            "Choose a folder such as Documents or Downloads, not the Library or the app's own data"
                .into(),
        ));
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    if !ext.as_deref().is_some_and(|e| allowed.contains(&e)) {
        return Err(AppError::Invalid(format!(
            "Use a file ending in {}",
            allowed
                .iter()
                .map(|e| format!(".{e}"))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    Ok(())
}

/// Whether the path stays inside the temporary folder, which on Windows is
/// under `AppData`. A `..` could lead back out, so it never counts.
fn in_temp_folder(path: &Path) -> bool {
    let temp = std::env::temp_dir();
    let climbs = path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir));
    // Also by its real name: a checked path has had links and short names resolved.
    !climbs
        && (path.starts_with(&temp)
            || std::fs::canonicalize(&temp).is_ok_and(|real| path.starts_with(real)))
}

/// A file written in pieces, so a large export never sits in memory. The
/// bytes go to a temporary file (random name, created only if nothing is
/// there, so never through a symlink someone left behind) that is moved over
/// the target by `finish`; dropping the sink without finishing removes it.
pub struct FileSink {
    tmp: PathBuf,
    target: PathBuf,
    file: Option<std::fs::File>,
    bytes: u64,
    /// Removes the unfinished file if the app quits.
    _listed: crate::cleanup::Guard,
}

impl FileSink {
    /// The path must be absolute, in a folder that exists, and an existing file
    /// is only replaced when `overwrite` says so.
    pub fn create(path: &str, overwrite: bool) -> AppResult<Self> {
        let target = expand_path(path);
        if path.trim().is_empty() || !target.is_absolute() {
            return Err(AppError::Invalid(
                "Give the full path of the file, such as ~/Exports/data.csv".into(),
            ));
        }
        let Some(name) = target.file_name() else {
            return Err(AppError::Invalid("The path does not name a file".into()));
        };
        // Follow links in the folder first, then check the real location, so a
        // link named Documents cannot lead into a hidden or system folder.
        let dir = target
            .parent()
            .filter(|d| d.is_dir())
            .and_then(|d| std::fs::canonicalize(d).ok())
            .ok_or_else(|| AppError::Invalid("That folder does not exist".into()))?;
        let target = dir.join(name);
        check_data_path(&target, WRITE_EXTENSIONS)?;
        if target.is_dir() {
            return Err(AppError::Invalid("That path is a folder".into()));
        }
        if target.exists() && !overwrite {
            return Err(AppError::Invalid(format!(
                "{} already exists",
                target.display()
            )));
        }
        let tmp = dir.join(format!(
            ".{}.{}.part",
            name.to_string_lossy(),
            uuid::Uuid::new_v4().simple()
        ));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| AppError::Invalid(format!("Could not write the file: {e}")))?;
        let listed = crate::cleanup::LEFT.add(crate::cleanup::Left::Path(tmp.clone()));
        Ok(Self {
            _listed: listed,
            tmp,
            target,
            file: Some(file),
            bytes: 0,
        })
    }

    pub fn write(&mut self, bytes: &[u8]) -> AppResult<()> {
        use std::io::Write;
        let file = self.file.as_mut().expect("written before finish");
        file.write_all(bytes)
            .map_err(|e| AppError::Invalid(format!("Could not write the file: {e}")))?;
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Move the finished file into place.
    pub fn finish(mut self) -> AppResult<PathBuf> {
        drop(self.file.take());
        std::fs::rename(&self.tmp, &self.target)
            .map_err(|e| AppError::Invalid(format!("Could not write the file: {e}")))?;
        // The rename moved it; nothing is left for Drop to remove.
        self.tmp = PathBuf::new();
        Ok(std::mem::take(&mut self.target))
    }
}

impl Drop for FileSink {
    fn drop(&mut self) {
        if !self.tmp.as_os_str().is_empty() {
            drop(self.file.take());
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

/// Write a file the user named, in one go. See `FileSink`.
pub fn write_file(path: &str, bytes: &[u8], overwrite: bool) -> AppResult<PathBuf> {
    let mut sink = FileSink::create(path, overwrite)?;
    sink.write(bytes)?;
    sink.finish()
}

#[cfg(test)]
#[path = "../../tests/unit/transfer/export.rs"]
mod tests;
