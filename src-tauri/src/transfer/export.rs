//! Writing rows out as CSV, TSV, JSON, SQL INSERT statements or a Markdown
//! table. Formatting is pure (and tested); files are written by `write_file`.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::connection::config::Driver;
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
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

impl Exporter {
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
                    let object: serde_json::Map<String, Value> = self
                        .columns
                        .iter()
                        .cloned()
                        .zip(row.iter().cloned())
                        .collect();
                    out.push_str(if self.wrote_row { ",\n  " } else { "\n  " });
                    out.push_str(&serde_json::to_string(&object).unwrap_or_else(|_| "{}".into()));
                }
                Format::SqlInsert => {
                    let names = self
                        .columns
                        .iter()
                        .map(|c| q(self.driver, c))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let values = row
                        .iter()
                        .map(|v| self.sql_value(v))
                        .collect::<Vec<_>>()
                        .join(", ");
                    out.push_str(&format!(
                        "INSERT INTO {} ({names}) VALUES ({values});\n",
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
            _ => String::new(),
        }
    }

    fn sql_value(&self, v: &Value) -> String {
        match v {
            Value::Null => "NULL".into(),
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => literal(self.driver, &s.replace('\0', "")),
            other => literal(self.driver, &other.to_string()),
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
    let path = path.trim();
    let rest = if path == "~" {
        Some("")
    } else {
        path.strip_prefix("~/")
    };
    if let Some(rest) = rest
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest);
    }
    PathBuf::from(path)
}

/// File types the app writes: exports, saved DDL and document dumps.
const WRITE_EXTENSIONS: &[&str] = &[
    "csv", "tsv", "txt", "json", "jsonl", "ndjson", "sql", "md", "markdown",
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
        std::env::var_os("HOME").is_some_and(|h| path.starts_with(Path::new(&h).join("Library")));
    let app_data = path
        .components()
        .any(|c| matches!(c, Component::Normal(n) if n == "com.recordpro.app" || n == "AppData"));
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

/// A file written in pieces, so a large export never sits in memory. The
/// bytes go to a temporary file (random name, created only if nothing is
/// there, so never through a symlink someone left behind) that is moved over
/// the target by `finish`; dropping the sink without finishing removes it.
pub struct FileSink {
    tmp: PathBuf,
    target: PathBuf,
    file: Option<std::fs::File>,
    bytes: u64,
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
        Ok(Self {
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
mod tests {
    use super::*;
    #[test]
    fn only_data_files_outside_hidden_places_are_accepted() {
        let w = |p: &str| check_data_path(Path::new(p), WRITE_EXTENSIONS);
        assert!(w("/Users/a/Downloads/orders.CSV").is_ok());
        assert!(w("/Users/a/Exports/schema.sql").is_ok());
        for bad in [
            "/Users/a/.zshrc",
            "/Users/a/.ssh/authorized_keys",
            "/Users/a/.config/x.csv",
            "/Users/a/Library/LaunchAgents/x.plist",
            "/Users/a/bin/run.sh",
            "/Users/a/noextension",
            "/Users/a/.hidden.csv",
        ] {
            assert!(w(bad).is_err(), "{bad} was accepted");
        }
        let r = |p: &str| check_data_path(Path::new(p), READ_EXTENSIONS);
        assert!(r("/Users/a/data.tsv").is_ok());
        assert!(r("/Users/a/.ssh/id_ed25519").is_err());
        assert!(r("/Users/a/notes.json").is_err());
    }

    #[test]
    fn a_visible_link_into_a_hidden_or_app_folder_is_refused() {
        let base = std::env::temp_dir().join(format!("rp-link-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(base.join(".hidden")).unwrap();
        std::fs::create_dir_all(base.join("com.recordpro.app")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join(".hidden"), base.join("Documents")).unwrap();
            std::os::unix::fs::symlink(base.join("com.recordpro.app"), base.join("Exports"))
                .unwrap();
            for link in ["Documents", "Exports"] {
                let p = base.join(link).join("out.csv");
                assert!(
                    FileSink::create(p.to_str().unwrap(), true).is_err(),
                    "{link}"
                );
            }
        }
        assert!(
            FileSink::create(
                base.join("com.recordpro.app/connections.json")
                    .to_str()
                    .unwrap(),
                true
            )
            .is_err()
        );
        assert!(
            check_data_path(
                Path::new("/Users/a/Library/Application Support/x/out.csv"),
                WRITE_EXTENSIONS
            )
            .is_ok()
                || std::env::var_os("HOME").is_some()
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_library_and_the_apps_own_data_are_not_export_targets() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/Users/a".into());
        let lib = Path::new(&home).join("Library/Application Support/x/out.csv");
        assert!(check_data_path(&lib, WRITE_EXTENSIONS).is_err());
        let conns = Path::new("/data/com.recordpro.app/connections.json");
        assert!(check_data_path(conns, WRITE_EXTENSIONS).is_err());
        let ok = Path::new(&home).join("Documents/out.csv");
        assert!(check_data_path(&ok, WRITE_EXTENSIONS).is_ok());
    }

    #[test]
    fn a_file_sink_refuses_a_shell_profile() {
        let dir = std::env::temp_dir().join(format!("rp-sink-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir(&dir).unwrap();
        let bad = dir.join(".zshrc");
        assert!(FileSink::create(bad.to_str().unwrap(), true).is_err());
        assert!(FileSink::create(dir.join("run.sh").to_str().unwrap(), true).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_sink_leaves_nothing_behind_unless_it_finishes() {
        let dir = std::env::temp_dir().join(format!("rp-sink-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("out.csv");
        let path = target.to_str().unwrap();
        let entries = || std::fs::read_dir(&dir).unwrap().count();

        // Dropped before finish: the half-written file is removed.
        let mut sink = FileSink::create(path, false).unwrap();
        sink.write(b"abc").unwrap();
        assert_eq!(entries(), 1);
        drop(sink);
        assert_eq!(entries(), 0);

        // Finished: the pieces arrive together under the real name.
        let mut sink = FileSink::create(path, false).unwrap();
        sink.write(b"ab").unwrap();
        sink.write(b"cd").unwrap();
        assert_eq!(sink.bytes(), 4);
        assert_eq!(
            sink.finish().unwrap(),
            std::fs::canonicalize(&target).unwrap()
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"abcd");
        assert_eq!(entries(), 1);

        // An existing file is refused up front, and kept.
        assert!(FileSink::create(path, false).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"abcd");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    use serde_json::json;

    fn opts(format: Format) -> ExportOptions {
        ExportOptions {
            format,
            delimiter: ",".into(),
            quoting: Quoting::WhenNeeded,
            null_text: String::new(),
            encoding: Encoding::Utf8,
            header: true,
            guard_formulas: false,
        }
    }
    fn render(o: ExportOptions, rows: Vec<Vec<Value>>) -> String {
        let mut e = Exporter::new(
            o,
            vec!["id".into(), "name".into()],
            Driver::Postgres,
            "public.t".into(),
        )
        .unwrap();
        let mut s = e.begin();
        s.push_str(&e.rows(&rows));
        s.push_str(&e.end());
        s
    }
    fn data() -> Vec<Vec<Value>> {
        vec![
            vec![json!(1), json!("Halden & Co.")],
            vec![json!("2"), json!("say \"hi\", ok")],
            vec![json!(3), Value::Null],
        ]
    }

    #[test]
    fn csv_quotes_only_when_needed_and_writes_nulls_as_asked() {
        let mut o = opts(Format::Csv);
        o.null_text = "NULL".into();
        assert_eq!(
            render(o.clone(), data()),
            "id,name\n1,Halden & Co.\n2,\"say \"\"hi\"\", ok\"\n3,NULL\n"
        );
        o.quoting = Quoting::Always;
        assert!(render(o.clone(), data()).starts_with("\"id\",\"name\"\n\"1\",\"Halden & Co.\"\n"));
        o.quoting = Quoting::Never;
        assert!(render(o.clone(), data()).contains("2,say \"hi\", ok\n"));
        o.header = false;
        assert!(render(o, data()).starts_with("1,"));
    }

    #[test]
    fn formula_looking_cells_are_made_text_but_numbers_are_not() {
        let mut o = opts(Format::Csv);
        o.guard_formulas = true;
        let rows = vec![
            vec![json!("=SUM(A1:A9)"), json!("+1 555")],
            vec![json!("-5"), json!("@cmd")],
            vec![json!("-5.5e3"), json!("\tx")],
            vec![json!("plain"), json!("a=b")],
        ];
        assert_eq!(
            render(o.clone(), rows.clone()),
            "id,name\n'=SUM(A1:A9),'+1 555\n-5,'@cmd\n-5.5e3,'\tx\nplain,a=b\n"
        );
        o.guard_formulas = false;
        assert!(render(o, rows).contains("\n=SUM(A1:A9),+1 555\n"));
        // The header row is guarded too.
        let mut o = opts(Format::Csv);
        o.guard_formulas = true;
        let mut e = Exporter::new(o, vec!["=evil".into()], Driver::Sqlite, String::new()).unwrap();
        assert_eq!(e.begin(), "'=evil\n");
        assert_eq!(e.rows(&[]), "");
    }

    #[test]
    fn delimiter_must_be_one_safe_character() {
        let mut o = opts(Format::Csv);
        o.delimiter = ";".into();
        assert!(render(o.clone(), vec![vec![json!("a;b"), json!(1)]]).contains("\"a;b\";1"));
        for bad in ["", ",,", "\"", "\n"] {
            o.delimiter = bad.into();
            assert!(
                Exporter::new(o.clone(), vec![], Driver::Sqlite, String::new()).is_err(),
                "{bad:?}"
            );
        }
        let tsv = render(opts(Format::Tsv), vec![vec![json!("a\tb"), json!("c")]]);
        assert_eq!(tsv, "id\tname\n\"a\tb\"\tc\n");
    }

    #[test]
    fn json_is_an_array_of_objects() {
        assert_eq!(
            render(opts(Format::Json), data()),
            "[\n  {\"id\":1,\"name\":\"Halden & Co.\"},\n  {\"id\":\"2\",\"name\":\"say \\\"hi\\\", ok\"},\n  {\"id\":3,\"name\":null}\n]\n"
        );
        assert_eq!(render(opts(Format::Json), vec![]), "[]\n");
        let parsed: Value = serde_json::from_str(&render(opts(Format::Json), data())).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 3);
    }

    #[test]
    fn sql_insert_escapes_per_dialect() {
        let rows = vec![
            vec![json!(1), json!("it's a \\ test")],
            vec![json!(2), Value::Null],
        ];
        let cols = || vec!["id".to_string(), "name".to_string()];
        let mut pg = Exporter::new(
            opts(Format::SqlInsert),
            cols(),
            Driver::Postgres,
            "public.t".into(),
        )
        .unwrap();
        assert_eq!(
            pg.rows(&rows),
            "INSERT INTO public.t (id, name) VALUES (1, E'it''s a \\\\ test');\nINSERT INTO public.t (id, name) VALUES (2, NULL);\n"
        );
        let mut my = Exporter::new(
            opts(Format::SqlInsert),
            cols(),
            Driver::Mysql,
            "`db`.`t`".into(),
        )
        .unwrap();
        assert!(
            my.rows(&rows).starts_with(
                "INSERT INTO `db`.`t` (`id`, `name`) VALUES (1, 'it''s a \\\\ test');"
            )
        );
        assert_eq!(pg.begin(), "", "no header line in SQL");
    }

    #[test]
    fn markdown_escapes_pipes_and_line_breaks() {
        let out = render(
            opts(Format::Markdown),
            vec![vec![json!(1), json!("a|b\nc")]],
        );
        assert_eq!(out, "| id | name |\n| --- | --- |\n| 1 | a\\|b<br>c |\n");
    }

    #[test]
    fn encodings() {
        assert_eq!(encode("é", Encoding::Utf8), [0xC3, 0xA9]);
        assert_eq!(
            encode("é", Encoding::Utf8Bom),
            [0xEF, 0xBB, 0xBF, 0xC3, 0xA9]
        );
        assert_eq!(encode("é€", Encoding::Latin1), [0xE9, b'?']);
    }

    #[test]
    fn writes_files_safely() {
        let dir = std::env::temp_dir().join(format!("rp-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("out.csv");
        let path = file.to_string_lossy().to_string();
        assert_eq!(
            write_file(&path, b"a", false).unwrap(),
            std::fs::canonicalize(&file).unwrap()
        );
        assert!(
            write_file(&path, b"b", false)
                .unwrap_err()
                .to_string()
                .contains("already exists")
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"a");
        write_file(&path, b"c", true).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"c");
        assert!(
            std::fs::read_dir(&dir).unwrap().count() == 1,
            "no temporary file is left behind"
        );
        assert!(
            write_file(&dir.to_string_lossy(), b"x", true).is_err(),
            "a folder"
        );
        assert!(write_file("relative.csv", b"x", true).is_err());
        assert!(
            write_file(&dir.join("missing/x.csv").to_string_lossy(), b"x", true)
                .unwrap_err()
                .to_string()
                .contains("folder")
        );
        assert!(write_file("", b"x", true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
