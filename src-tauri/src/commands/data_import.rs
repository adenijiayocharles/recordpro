use super::*;

// ---- import ----

#[derive(Serialize)]
pub struct FileInfo {
    pub headers: Vec<String>,
    pub sample: Vec<Vec<String>>,
    pub total_rows: usize,
    pub delimiter: String,
    pub encoding: &'static str,
    /// One per column: what clean-up its first values seem to need.
    pub guesses: Vec<Guess>,
}

/// Read and parse a CSV on a blocking thread: a 64 MB file is a lot of disk and CPU.
async fn read_csv(path: String, delimiter: Option<String>) -> AppResult<import::Parsed> {
    blocking(move || read_csv_now(&path, delimiter.as_deref())).await
}

fn read_csv_now(path: &str, delimiter: Option<&str>) -> AppResult<import::Parsed> {
    let delimiter = match delimiter.filter(|d| !d.is_empty()) {
        None => None,
        Some("\\t") => Some('\t'),
        Some(d) => {
            let mut it = d.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => Some(c),
                _ => {
                    return Err(AppError::Invalid(
                        "The delimiter must be one character".into(),
                    ));
                }
            }
        }
    };
    let (text, encoding) = import::read_text(path)?;
    let mut parsed = import::parse(&text, delimiter)?;
    parsed.encoding = encoding;
    Ok(parsed)
}

/// Look at a file before importing it: its columns, a few rows, the delimiter.
#[tauri::command]
pub async fn import_inspect(path: String, delimiter: Option<String>) -> AppResult<FileInfo> {
    let parsed = read_csv(path, delimiter).await?;
    let guesses = (0..parsed.headers.len())
        .map(|i| {
            let values: Vec<&str> = parsed
                .rows
                .iter()
                .take(50)
                .map(|r| r.get(i).map(String::as_str).unwrap_or(""))
                .collect();
            import::guess(&values)
        })
        .collect();
    Ok(FileInfo {
        sample: parsed.rows.iter().take(5).cloned().collect(),
        total_rows: parsed.rows.len(),
        delimiter: if parsed.delimiter == '\t' {
            "\\t".into()
        } else {
            parsed.delimiter.to_string()
        },
        encoding: parsed.encoding,
        headers: parsed.headers,
        guesses,
    })
}

#[derive(Serialize)]
pub struct ImportSample {
    pub rows: usize,
    /// The first few INSERT statements, as they will run.
    pub statements: Vec<Planned>,
    /// Rows that cannot be converted. The import is refused while there are any.
    pub problems: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
async fn plan_import(
    conn: &crate::connection::state::OpenConn,
    schema: &str,
    table: &str,
    path: &str,
    delimiter: Option<&str>,
    mappings: &[ColumnMapping],
    options: &ImportOptions,
    only: Option<usize>,
) -> AppResult<(usize, Vec<Planned>, Vec<String>)> {
    if mappings.iter().all(|m| m.column.is_none()) {
        return Err(AppError::Invalid("Match at least one column".into()));
    }
    let parsed = read_csv(path.to_string(), delimiter.map(str::to_string)).await?;
    let existing = conn.db.table_detail(schema, table).await?;
    let driver = conn.config.driver;
    let (schema, table) = (schema.to_string(), table.to_string());
    let (mappings, options) = (mappings.to_vec(), options.clone());
    // Converting and planning tens of thousands of rows is a lot of CPU.
    blocking(move || {
        let (mut edits, problems) = import::to_inserts(&parsed, &mappings, &options);
        let rows = parsed.rows.len();
        if let Some(n) = only {
            edits.truncate(n);
        }
        let planned = edit::plan_edits(driver, &schema, &table, &existing, &edits)?;
        Ok((rows, planned, problems))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn import_sample(
    id: String,
    schema: String,
    table: String,
    path: String,
    delimiter: Option<String>,
    mappings: Vec<ColumnMapping>,
    options: ImportOptions,
    state: State<'_, AppState>,
) -> AppResult<ImportSample> {
    let conn = state.conns.get(&id).await?;
    let (rows, statements, problems) = plan_import(
        &conn,
        &schema,
        &table,
        &path,
        delimiter.as_deref(),
        &mappings,
        &options,
        Some(5),
    )
    .await?;
    Ok(ImportSample {
        rows,
        statements,
        problems,
    })
}

/// Insert the file's rows. Nothing is imported if any row cannot be converted.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn import_apply(
    id: String,
    schema: String,
    table: String,
    path: String,
    delimiter: Option<String>,
    mappings: Vec<ColumnMapping>,
    options: ImportOptions,
    one_transaction: bool,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    conn.may_change(confirmed)?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let (_, planned, problems) = plan_import(
        &conn,
        &schema,
        &table,
        &path,
        delimiter.as_deref(),
        &mappings,
        &options,
        None,
    )
    .await?;
    if !problems.is_empty() {
        return Err(AppError::Invalid(format!(
            "Nothing was imported. {}",
            problems.join(" ")
        )));
    }
    if planned.is_empty() {
        return Err(AppError::Invalid("The file has no rows to import".into()));
    }
    conn.db.apply_planned(&planned, one_transaction).await
}

#[cfg(test)]
#[path = "../../tests/unit/commands/data_import.rs"]
mod tests;
