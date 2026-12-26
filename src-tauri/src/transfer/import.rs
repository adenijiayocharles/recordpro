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

/// `£1,200.00` to `1200.00`. Only this way of writing numbers is read: a dot
/// for the decimals, and commas or spaces between groups of three. Anything
/// else is refused, because guessing turns `1.200,50` into `1.20050`.
pub fn clean_number(s: &str) -> Result<String, String> {
    let refused = || format!("'{s}' is not a number (write it as 1,234.56)");
    let currency = |c: char| "£$€¥".contains(c);
    let mut body = s.trim();
    let mut negative = false;
    if let Some(inner) = body.strip_prefix('(').and_then(|b| b.strip_suffix(')')) {
        (body, negative) = (inner.trim(), true);
    }
    // One sign and one currency sign, in either order, before the digits.
    body = body.trim_start_matches(currency).trim_start();
    if let Some(rest) = body.strip_prefix('-') {
        if negative {
            return Err(refused());
        }
        (body, negative) = (rest.trim_start(), true);
    }
    body = body.trim_start_matches(currency).trim_start();
    body = body.trim_end_matches(currency).trim_end();

    let (whole, fraction) = match body.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (body, None),
    };
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    let groups: Vec<&str> = whole.split([',', ' ']).collect();
    let grouped = groups.len() == 1
        || (!groups[0].is_empty()
            && groups[0].len() <= 3
            && groups[1..].iter().all(|g| g.len() == 3));
    let whole = groups.concat();
    if !grouped
        || !digits(&whole)
        || !fraction.is_none_or(digits)
        || (whole.is_empty() && fraction.is_none_or(str::is_empty))
    {
        return Err(refused());
    }
    let sign = if negative { "-" } else { "" };
    Ok(match fraction {
        Some(f) => format!("{sign}{whole}.{f}"),
        None => format!("{sign}{whole}"),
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
                    kind: Default::default(),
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
#[path = "../../tests/unit/transfer/import.rs"]
mod tests;
