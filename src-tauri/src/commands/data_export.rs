use super::*;

// ---- export ----

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Destination {
    File { path: String, overwrite: bool },
    Clipboard,
}

#[derive(Serialize)]
pub struct ExportOutcome {
    pub rows: u64,
    pub bytes: u64,
    /// Where the file went.
    pub path: Option<String>,
    /// The text, for the clipboard (the front end puts it there).
    pub text: Option<String>,
}

const MAX_CLIPBOARD_BYTES: usize = 16 * 1024 * 1024;

pub(super) fn deliver(
    text: String,
    rows: u64,
    options: &ExportOptions,
    to: &Destination,
) -> AppResult<ExportOutcome> {
    match to {
        Destination::File { path, overwrite } => {
            let bytes = export::encode(&text, options.encoding);
            let written = export::write_file(path, &bytes, *overwrite)?;
            Ok(ExportOutcome {
                rows,
                bytes: bytes.len() as u64,
                path: Some(written.display().to_string()),
                text: None,
            })
        }
        Destination::Clipboard => {
            if text.len() > MAX_CLIPBOARD_BYTES {
                return Err(AppError::Invalid(
                    "That is too much to copy. Save it to a file instead.".into(),
                ));
            }
            Ok(ExportOutcome {
                rows,
                bytes: text.len() as u64,
                path: None,
                text: Some(text),
            })
        }
    }
}

/// Export a whole table. The rows stream from one ordered statement straight
/// into the file, a chunk at a time, so memory stays flat however big the table is.
#[tauri::command]
pub async fn export_table(
    id: String,
    schema: String,
    table: String,
    options: ExportOptions,
    to: Destination,
    state: State<'_, AppState>,
) -> AppResult<ExportOutcome> {
    let conn = state.conns.get(&id).await?;
    let detail = conn.db.table_detail(&schema, &table).await?;
    let columns: Vec<String> = detail.columns.iter().map(|c| c.name.clone()).collect();
    let driver = conn.config.driver;
    let mut exporter = Exporter::new(
        options.clone(),
        columns,
        driver,
        crate::db::quote::qualified(driver, &schema, &table),
    )?;
    exporter.match_table(&detail);
    const CHUNK: usize = 1000;
    match &to {
        Destination::File { path, overwrite } => {
            // Checked before any row is read, so a bad path fails at once.
            let mut sink = export::FileSink::create(path, *overwrite)?;
            let enc = options.encoding;
            if enc == export::Encoding::Utf8Bom {
                sink.write(&export::UTF8_BOM)?;
            }
            sink.write(&export::encode_chunk(&exporter.begin(), enc))?;
            let rows = conn
                .db
                .stream_table(&schema, &table, CHUNK, &mut |rows| {
                    sink.write(&export::encode_chunk(&exporter.rows(rows), enc))
                })
                .await?;
            sink.write(&export::encode_chunk(&exporter.end(), enc))?;
            let bytes = sink.bytes();
            let written = sink.finish()?;
            Ok(ExportOutcome {
                rows,
                bytes,
                path: Some(written.display().to_string()),
                text: None,
            })
        }
        Destination::Clipboard => {
            let mut text = exporter.begin();
            let rows = conn
                .db
                .stream_table(&schema, &table, CHUNK, &mut |rows| {
                    text.push_str(&exporter.rows(rows));
                    if text.len() > MAX_CLIPBOARD_BYTES {
                        return Err(AppError::Invalid(
                            "That is too much to copy. Save it to a file instead.".into(),
                        ));
                    }
                    Ok(())
                })
                .await?;
            text.push_str(&exporter.end());
            Ok(ExportOutcome {
                rows,
                bytes: text.len() as u64,
                path: None,
                text: Some(text),
            })
        }
    }
}

/// Export rows the front end already has, such as a query result.
#[tauri::command]
pub async fn export_rows(
    id: String,
    name: String,
    columns: Vec<String>,
    rows: Vec<Vec<serde_json::Value>>,
    options: ExportOptions,
    to: Destination,
    state: State<'_, AppState>,
) -> AppResult<ExportOutcome> {
    let driver = state.conns.get(&id).await?.config.driver;
    // Formatting and writing are off the threads other commands run on.
    blocking(move || {
        export::check_complete(&rows)?;
        let mut exporter = Exporter::new(
            options.clone(),
            columns,
            driver,
            crate::db::quote::q(driver, &name),
        )?;
        let mut text = exporter.begin();
        text.push_str(&exporter.rows(&rows));
        text.push_str(&exporter.end());
        deliver(text, rows.len() as u64, &options, &to)
    })
    .await
}

/// What the first rows will look like, for the dialog's preview.
#[tauri::command]
pub async fn export_preview(
    id: String,
    name: String,
    columns: Vec<String>,
    rows: Vec<Vec<serde_json::Value>>,
    options: ExportOptions,
    state: State<'_, AppState>,
) -> AppResult<String> {
    let driver = state.conns.get(&id).await?.config.driver;
    blocking(move || {
        let mut exporter = Exporter::new(options, columns, driver, name)?;
        let mut text = exporter.begin();
        text.push_str(&exporter.rows(&rows));
        text.push_str(&exporter.end());
        Ok(text)
    })
    .await
}

/// Save text the user asked to save (a table's DDL, for one), to a path they chose.
#[tauri::command]
pub async fn save_text(path: String, text: String, overwrite: bool) -> AppResult<String> {
    blocking(move || {
        Ok(export::write_file(&path, text.as_bytes(), overwrite)?
            .display()
            .to_string())
    })
    .await
}
