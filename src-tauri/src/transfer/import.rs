//! Reading a CSV file and turning its rows into inserts. Parsing and value
//! clean-up are pure and tested; the inserts themselves go through the same
//! planner and apply path as row edits made in the grid.

use serde::{Deserialize, Serialize};

use crate::db::edit::{RowEdit, Value};
use crate::error::{AppError, AppResult};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_ROWS: usize = 50_000;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    /// 31/12/2026
    Dmy,
    /// 12/31/2026
    Mdy,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ColumnMapping {
    /// Position of the column in the file.
    pub file_index: usize,
    /// `None` skips it.
    pub column: Option<String>,
    /// Drop currency signs, thousands separators and spaces: `£1,200.00` becomes `1200.00`.
    #[serde(default)]
    pub clean_number: bool,
    /// Rewrite `31/12/2026` as `2026-12-31`.
    #[serde(default)]
    pub date_format: Option<DateFormat>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportOptions {
    /// An empty cell becomes NULL rather than an empty string.
    #[serde(default = "yes")]
    pub empty_as_null: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct Parsed {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub delimiter: char,
    /// "UTF-8" or "Latin-1" (used when the file is not valid UTF-8).
    pub encoding: &'static str,
}

/// Read a file as text. A UTF-8 byte order mark is dropped, and a file that is
/// not valid UTF-8 is read as Latin-1, which accepts any bytes.
pub fn read_text(path: &str) -> AppResult<(String, &'static str)> {
    let path = crate::transfer::export::expand_path(path);
    // Checked as typed and again after symlinks are followed, so a link named
    // data.csv cannot lead to a key file.
    crate::transfer::export::check_data_path(&path, crate::transfer::export::READ_EXTENSIONS)?;
    let path = std::fs::canonicalize(&path)
        .map_err(|e| AppError::Invalid(format!("Could not read {}: {e}", path.display())))?;
    crate::transfer::export::check_data_path(&path, crate::transfer::export::READ_EXTENSIONS)?;
    let meta = std::fs::metadata(&path)
        .map_err(|e| AppError::Invalid(format!("Could not read {}: {e}", path.display())))?;
    if !meta.is_file() {
        return Err(AppError::Invalid(format!(
            "{} is not a file",
            path.display()
        )));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(AppError::Invalid("The file is larger than 64 MB".into()));
    }
    let bytes = std::fs::read(&path)
        .map_err(|e| AppError::Invalid(format!("Could not read {}: {e}", path.display())))?;
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    Ok(match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), "UTF-8"),
        Err(_) => (bytes.iter().map(|&b| b as char).collect(), "Latin-1"),
    })
}

/// The delimiter that splits the first lines into the same number of fields every time.
pub fn detect_delimiter(text: &str) -> char {
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(10)
        .collect();
    let mut best = (',', 0usize);
    for d in [',', ';', '\t', '|'] {
        let counts: Vec<usize> = lines.iter().map(|l| l.matches(d).count()).collect();
        let first = counts.first().copied().unwrap_or(0);
        if first > 0 && counts.iter().all(|&c| c == first) && first > best.1 {
            best = (d, first);
        }
    }
    best.0
}

pub fn parse(text: &str, delimiter: Option<char>) -> AppResult<Parsed> {
    let delimiter = delimiter.unwrap_or_else(|| detect_delimiter(text));
    if !delimiter.is_ascii() {
        return Err(AppError::Invalid(
            "The delimiter must be an ASCII character".into(),
        ));
    }
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter as u8)
        .flexible(true)
        .has_headers(false)
        .from_reader(text.as_bytes());
    let mut records = reader.records();
    let headers: Vec<String> = match records.next() {
        Some(r) => r
            .map_err(|e| AppError::Invalid(format!("The file is not valid CSV: {e}")))?
            .iter()
            .map(|h| h.trim().to_string())
            .collect(),
        None => return Err(AppError::Invalid("The file is empty".into())),
    };
    let mut rows = Vec::new();
    for r in records {
        let r = r.map_err(|e| AppError::Invalid(format!("The file is not valid CSV: {e}")))?;
        // A blank line is not a row.
        if r.len() == 1 && r.get(0).is_some_and(|c| c.trim().is_empty()) {
            continue;
        }
        if rows.len() >= MAX_ROWS {
            return Err(AppError::Invalid(format!(
                "The file has more than {MAX_ROWS} rows. Split it and import the parts."
            )));
        }
        rows.push(r.iter().map(str::to_string).collect());
    }
    Ok(Parsed {
        headers,
        rows,
        delimiter,
        encoding: "UTF-8",
    })
}

/// `£1,200.00` to `1200.00`. A value with no digit is refused.
pub fn clean_number(s: &str) -> Result<String, String> {
    let negative = s.contains('-') || (s.contains('(') && s.contains(')'));
    let digits: String = s
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if !digits.chars().any(|c| c.is_ascii_digit()) || digits.matches('.').count() > 1 {
        return Err(format!("'{s}' is not a number"));
    }
    Ok(if negative {
        format!("-{digits}")
    } else {
        digits
    })
}

/// `31/12/2026 09:30` to `2026-12-31 09:30`.
pub fn convert_date(s: &str, format: DateFormat) -> Result<String, String> {
    let (date, rest) = match s.trim().split_once([' ', 'T']) {
        Some((d, r)) => (d, Some(r)),
        None => (s.trim(), None),
    };
    let parts: Vec<&str> = date.split(['/', '-', '.']).collect();
    let bad = || format!("'{s}' is not a date");
    let [a, b, year] = parts[..] else {
        return Err(bad());
    };
    let (day, month) = match format {
        DateFormat::Dmy => (a, b),
        DateFormat::Mdy => (b, a),
    };
    let num = |t: &str, max: u32| t.parse::<u32>().ok().filter(|n| (1..=max).contains(n));
    let (Some(d), Some(m), Some(y)) = (
        num(day, 31),
        num(month, 12),
        year.parse::<u32>()
            .ok()
            .filter(|y| (1000..=9999).contains(y)),
    ) else {
        return Err(bad());
    };
    Ok(match rest {
        Some(r) => format!("{y:04}-{m:02}-{d:02} {}", r.trim()),
        None => format!("{y:04}-{m:02}-{d:02}"),
    })
}

/// A guess at what a file column holds, for pre-ticking clean-up options.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Guess {
    /// Every sampled value is a number once currency signs and separators are dropped, and some had them.
    pub needs_number_cleanup: bool,
    /// Every sampled value looks like `dd/mm/yyyy`, and at least one cannot be `mm/dd/yyyy`.
    pub date_format: Option<DateFormat>,
}

pub fn guess(values: &[&str]) -> Guess {
    let filled: Vec<&str> = values
        .iter()
        .copied()
        .filter(|v| !v.trim().is_empty())
        .collect();
    let plain = |v: &str| v.trim().parse::<f64>().is_ok();
    // A sign or brackets may lead; after that only digits, separators and currency signs.
    let numberish = |v: &str| {
        let body = v
            .trim()
            .trim_start_matches(['-', '('])
            .trim_end_matches(')');
        !body.is_empty()
            && body
                .chars()
                .all(|c| c.is_ascii_digit() || ",. £$€¥".contains(c))
    };
    let needs_number_cleanup = !filled.is_empty()
        && filled
            .iter()
            .all(|v| numberish(v) && clean_number(v).is_ok())
        && filled.iter().any(|v| !plain(v));
    let slashed = |v: &&str| {
        v.split(['/', '-', '.']).count() == 3
            && v.split_whitespace().next().is_some_and(|d| d.contains('/'))
    };
    let date_format = if !filled.is_empty()
        && filled
            .iter()
            .all(|v| slashed(v) && convert_date(v, DateFormat::Dmy).is_ok())
    {
        // A day above 12 cannot be a month, so day-first is certain; otherwise it could be either.
        filled
            .iter()
            .any(|v| convert_date(v, DateFormat::Mdy).is_err())
            .then_some(DateFormat::Dmy)
    } else {
        None
    };
    Guess {
        needs_number_cleanup,
        date_format,
    }
}

/// The inserts for every row, and what is wrong with the rows that cannot be converted.
pub fn to_inserts(
    parsed: &Parsed,
    mappings: &[ColumnMapping],
    options: &ImportOptions,
) -> (Vec<RowEdit>, Vec<String>) {
    let used: Vec<&ColumnMapping> = mappings.iter().filter(|m| m.column.is_some()).collect();
    let mut edits = Vec::new();
    let mut problems = Vec::new();
    for (n, row) in parsed.rows.iter().enumerate() {
        let mut values = Vec::new();
        let mut row_ok = true;
        for m in &used {
            let raw = row.get(m.file_index).map(String::as_str).unwrap_or("");
            let converted = if raw.trim().is_empty() {
                Ok(if options.empty_as_null {
                    None
                } else {
                    Some(raw.to_string())
                })
            } else if m.clean_number {
                clean_number(raw).map(Some)
            } else if let Some(f) = m.date_format {
                convert_date(raw, f).map(Some)
            } else {
                Ok(Some(raw.to_string()))
            };
            match converted {
                Ok(value) => values.push(Value {
                    column: m.column.clone().unwrap_or_default(),
                    value,
                }),
                Err(e) => {
                    if problems.len() < 20 {
                        problems.push(format!("Row {} (line {}): {e}", n + 1, n + 2));
                    }
                    row_ok = false;
                    break;
                }
            }
        }
        if row_ok {
            edits.push(RowEdit::Insert { values });
        }
    }
    let bad = parsed.rows.len() - edits.len();
    if bad > problems.len() {
        problems.push(format!(
            "…and {} more rows with problems",
            bad - problems.len()
        ));
    }
    (edits, problems)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reading_refuses_other_file_types_hidden_folders_and_links_to_them() {
        let dir = std::env::temp_dir().join(format!("rp-read-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join(".secret")).unwrap();
        std::fs::write(dir.join("ok.csv"), "a,b\n1,2\n").unwrap();
        std::fs::write(dir.join("key"), "PRIVATE").unwrap();
        std::fs::write(dir.join(".secret/data.csv"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("key"), dir.join("link.csv")).unwrap();
        let read = |n: &str| read_text(dir.join(n).to_str().unwrap());
        assert!(read("ok.csv").is_ok());
        assert!(read("key").is_err());
        assert!(read(".secret/data.csv").is_err());
        #[cfg(unix)]
        assert!(read("link.csv").is_err(), "a link to a key file was read");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    use super::*;

    fn map(i: usize, c: &str) -> ColumnMapping {
        ColumnMapping {
            file_index: i,
            column: Some(c.into()),
            clean_number: false,
            date_format: None,
        }
    }
    fn parsed(text: &str) -> Parsed {
        parse(text, None).unwrap()
    }
    fn opts() -> ImportOptions {
        ImportOptions {
            empty_as_null: true,
        }
    }

    #[test]
    fn parses_quotes_blank_lines_and_ragged_rows() {
        let p = parsed("Company,Notes\n\"Halden, Co.\",\"say \"\"hi\"\"\"\n\nshort\n");
        assert_eq!(p.headers, ["Company", "Notes"]);
        assert_eq!(p.rows, [vec!["Halden, Co.", "say \"hi\""], vec!["short"]]);
        assert!(parse("", None).is_err());
    }

    #[test]
    fn detects_the_delimiter() {
        assert_eq!(detect_delimiter("a;b;c\n1;2;3\n"), ';');
        assert_eq!(detect_delimiter("a\tb\n1\t2\n"), '\t');
        assert_eq!(detect_delimiter("a|b\n1|2\n"), '|');
        assert_eq!(detect_delimiter("a,b\n1,2\n"), ',');
        assert_eq!(detect_delimiter("just one column\nanother\n"), ',');
        assert_eq!(parse("a;b\n1;2\n", None).unwrap().delimiter, ';');
        assert_eq!(parse("a;b\n1;2\n", Some(',')).unwrap().headers, ["a;b"]);
    }

    #[test]
    fn cleans_numbers() {
        assert_eq!(clean_number("£1,200.00").unwrap(), "1200.00");
        assert_eq!(clean_number(" $ 5 ").unwrap(), "5");
        assert_eq!(clean_number("-3.5").unwrap(), "-3.5");
        assert_eq!(clean_number("(42.00)").unwrap(), "-42.00");
        assert!(clean_number("n/a").is_err());
        assert!(clean_number("1.2.3").is_err());
        assert!(clean_number("").is_err());
    }

    #[test]
    fn converts_dates() {
        assert_eq!(
            convert_date("18/04/2023", DateFormat::Dmy).unwrap(),
            "2023-04-18"
        );
        assert_eq!(
            convert_date("04/18/2023", DateFormat::Mdy).unwrap(),
            "2023-04-18"
        );
        assert_eq!(
            convert_date("1/2/2023 09:30", DateFormat::Dmy).unwrap(),
            "2023-02-01 09:30"
        );
        assert!(convert_date("31/02x/2023", DateFormat::Dmy).is_err());
        assert!(convert_date("32/01/2023", DateFormat::Dmy).is_err());
        assert!(convert_date("01/13/2023", DateFormat::Dmy).is_err());
        assert!(convert_date("2023", DateFormat::Dmy).is_err());
        assert!(
            convert_date("1/1/23", DateFormat::Dmy).is_err(),
            "two-digit years are ambiguous"
        );
    }

    #[test]
    fn guesses_clean_up_from_sample_values() {
        assert!(guess(&["£1,200.00", "£350.00"]).needs_number_cleanup);
        assert!(
            !guess(&["1200", "350.5"]).needs_number_cleanup,
            "already plain numbers"
        );
        assert!(!guess(&["abc", "12"]).needs_number_cleanup);
        assert!(!guess(&["2023-04-18"]).needs_number_cleanup);
        assert_eq!(
            guess(&["18/04/2023", "01/05/2023"]).date_format,
            Some(DateFormat::Dmy)
        );
        assert_eq!(
            guess(&["01/05/2023", "02/06/2023"]).date_format,
            None,
            "could be either order"
        );
        assert_eq!(guess(&["2023-04-18"]).date_format, None);
        assert_eq!(
            guess(&["", " "]),
            Guess {
                needs_number_cleanup: false,
                date_format: None
            }
        );
    }

    #[test]
    fn builds_inserts_with_the_mapping() {
        let p = parsed(
            "Company,Notes,MRR,Signup\nNorthwind,,\"£1,200.00\",18/04/2023\nHalden,hi,£5,01/05/2023\n",
        );
        let mut mrr = map(2, "mrr");
        mrr.clean_number = true;
        let mut date = map(3, "created_at");
        date.date_format = Some(DateFormat::Dmy);
        let skipped = ColumnMapping {
            file_index: 1,
            column: None,
            clean_number: false,
            date_format: None,
        };
        let (edits, problems) = to_inserts(
            &p,
            &[map(0, "name"), skipped, mrr.clone(), date.clone()],
            &opts(),
        );
        assert!(problems.is_empty());
        let RowEdit::Insert { values } = &edits[0] else {
            panic!()
        };
        let got: Vec<(&str, Option<&str>)> = values
            .iter()
            .map(|v| (v.column.as_str(), v.value.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("name", Some("Northwind")),
                ("mrr", Some("1200.00")),
                ("created_at", Some("2023-04-18"))
            ]
        );

        // Empty cells: NULL by default, an empty string when asked.
        let (edits, _) = to_inserts(&p, &[map(1, "notes")], &opts());
        assert!(matches!(&edits[0], RowEdit::Insert { values } if values[0].value.is_none()));
        let (edits, _) = to_inserts(
            &p,
            &[map(1, "notes")],
            &ImportOptions {
                empty_as_null: false,
            },
        );
        assert!(
            matches!(&edits[0], RowEdit::Insert { values } if values[0].value.as_deref() == Some(""))
        );
    }

    #[test]
    fn rows_that_cannot_be_converted_are_reported_not_imported() {
        let p = parsed("n,d\n1,18/04/2023\nx,99/99/2023\n3,05/06/2023\n");
        let mut d = map(1, "d");
        d.date_format = Some(DateFormat::Dmy);
        let (edits, problems) = to_inserts(&p, &[map(0, "n"), d], &opts());
        assert_eq!(edits.len(), 2);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("Row 2 (line 3):") && problems[0].contains("not a date"));
    }

    #[test]
    fn reads_files_and_falls_back_to_latin1() {
        let dir = std::env::temp_dir().join(format!("rp-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let utf8 = dir.join("u.csv");
        std::fs::write(&utf8, b"\xEF\xBB\xBFname\ncaf\xC3\xA9\n").unwrap();
        let (text, enc) = read_text(&utf8.to_string_lossy()).unwrap();
        assert_eq!((text.as_str(), enc), ("name\ncaf\u{e9}\n", "UTF-8"));
        let latin = dir.join("l.csv");
        std::fs::write(&latin, b"name\ncaf\xE9\n").unwrap();
        let (text, enc) = read_text(&latin.to_string_lossy()).unwrap();
        assert_eq!((text.as_str(), enc), ("name\ncaf\u{e9}\n", "Latin-1"));
        assert!(read_text(&dir.to_string_lossy()).is_err());
        assert!(read_text(&dir.join("missing.csv").to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn imports_a_file_into_a_table_and_rolls_back_on_a_bad_row() {
        use crate::connection::config::Driver;
        use crate::db::{Db, drivers::sqlite, edit::plan_edits};
        let pool = sqlite::open_memory().await.unwrap();
        sqlx::query("CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, mrr NUMERIC, created_at TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        let db = Db::Sqlite(pool);
        let existing = db.table_detail("main", "customers").await.unwrap();
        let p = parsed(
            "Company,MRR,Signup\nNorthwind,\"£1,200.00\",18/04/2023\nHalden,£5,01/05/2023\n,£7,02/06/2023\n",
        );
        let mut mrr = map(1, "mrr");
        mrr.clean_number = true;
        let mut date = map(2, "created_at");
        date.date_format = Some(DateFormat::Dmy);
        let (edits, problems) = to_inserts(&p, &[map(0, "name"), mrr, date], &opts());
        assert!(problems.is_empty());
        let planned = plan_edits(Driver::Sqlite, "main", "customers", &existing, &edits).unwrap();

        // The third row has an empty name (NULL) and the column is NOT NULL: nothing is imported.
        let r = db.apply_planned(&planned, true).await.unwrap();
        assert!(r.rolled_back && r.statements[2].error.is_some(), "{r:?}");
        let count = |db: &Db| {
            let db = db.clone();
            async move {
                match db.run("SELECT count(*) FROM customers", 1).await {
                    crate::db::QueryRun::Ok { result } => result.rows[0][0]
                        .to_string()
                        .trim_matches('"')
                        .parse::<i64>()
                        .unwrap(),
                    _ => panic!("count failed"),
                }
            }
        };
        assert_eq!(count(&db).await, 0);

        // Without that row everything goes in, converted.
        let planned =
            plan_edits(Driver::Sqlite, "main", "customers", &existing, &edits[..2]).unwrap();
        assert!(db.apply_planned(&planned, true).await.unwrap().committed);
        assert_eq!(count(&db).await, 2);
        let crate::db::QueryRun::Ok { result } = db
            .run(
                "SELECT name, mrr, created_at FROM customers ORDER BY id",
                10,
            )
            .await
        else {
            panic!()
        };
        assert_eq!(result.rows[0][0].as_str(), Some("Northwind"));
        assert_eq!(result.rows[0][2].as_str(), Some("2023-04-18"));
        assert!(result.rows[0][1].to_string().contains("1200"));
    }
}
