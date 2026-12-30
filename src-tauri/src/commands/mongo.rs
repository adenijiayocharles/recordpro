use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::data_export::{Destination, ExportOutcome, deliver};
use super::*;

/// The MongoDB client behind a data source.
async fn mongo(state: &State<'_, AppState>, id: &str) -> AppResult<Mongo> {
    match &state.conns.get(id).await?.db {
        Db::Mongo(m) => Ok(m.clone()),
        _ => Err(AppError::Invalid("This data source is not MongoDB".into())),
    }
}

/// The same, for a change: a production source needs a yes first.
async fn mongo_to_write(
    state: &State<'_, AppState>,
    id: &str,
    confirmed: bool,
) -> AppResult<Mongo> {
    state.conns.get(id).await?.may_change(confirmed)?;
    mongo(state, id).await
}

/// One page of documents from a MongoDB collection.
#[tauri::command]
pub async fn mongo_find(
    id: String,
    request: FindRequest,
    job: String,
    state: State<'_, AppState>,
) -> AppResult<FindResult> {
    let stop = Arc::new(AtomicBool::new(false));
    let _running = state.exports.start(job, stop.clone());
    mongo(&state, &id)
        .await?
        .find_watched(&request, &stop)
        .await
}

/// Add a document. Returns its `_id`.
#[tauri::command]
pub async fn mongo_insert(
    id: String,
    database: String,
    collection: String,
    document: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<serde_json::Value> {
    mongo_to_write(&state, &id, confirmed)
        .await?
        .insert(&database, &collection, &document)
        .await
}

/// Replace the document with this `_id` (Extended JSON) by an edited one.
#[tauri::command]
pub async fn mongo_replace(
    id: String,
    database: String,
    collection: String,
    document_id: String,
    document: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    mongo_to_write(&state, &id, confirmed)
        .await?
        .replace(&database, &collection, &document_id, &document)
        .await
}

#[tauri::command]
pub async fn mongo_delete(
    id: String,
    database: String,
    collection: String,
    document_id: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    mongo_to_write(&state, &id, confirmed)
        .await?
        .delete(&database, &collection, &document_id)
        .await
}

#[tauri::command]
pub async fn mongo_indexes(
    id: String,
    database: String,
    collection: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<IndexInfo>> {
    mongo(&state, &id)
        .await?
        .indexes(&database, &collection)
        .await
}

#[tauri::command]
pub async fn mongo_create_index(
    id: String,
    request: IndexRequest,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<String> {
    mongo_to_write(&state, &id, confirmed)
        .await?
        .create_index(&request)
        .await
}

#[tauri::command]
pub async fn mongo_drop_index(
    id: String,
    database: String,
    collection: String,
    name: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    mongo_to_write(&state, &id, confirmed)
        .await?
        .drop_index(&database, &collection, &name)
        .await
}

/// Run a read-only aggregation pipeline (`$out` and `$merge` are refused).
#[tauri::command]
pub async fn mongo_aggregate(
    id: String,
    database: String,
    collection: String,
    pipeline: String,
    job: String,
    state: State<'_, AppState>,
) -> AppResult<AggregateResult> {
    let stop = Arc::new(AtomicBool::new(false));
    let _running = state.exports.start(job, stop.clone());
    mongo(&state, &id)
        .await?
        .aggregate_watched(&database, &collection, &pipeline, &stop)
        .await
}

/// Write every document a query matches to a file or the clipboard.
#[tauri::command]
pub async fn mongo_export(
    id: String,
    request: ExportRequest,
    format: DocFormat,
    encoding: export::Encoding,
    to: Destination,
    state: State<'_, AppState>,
) -> AppResult<ExportOutcome> {
    let documents = mongo(&state, &id).await?.export_documents(&request).await?;
    let text = mongo_export::format_documents(&documents, format)?;
    let mut options: ExportOptions =
        serde_json::from_value(serde_json::json!({ "format": "json" }))
            .map_err(|e| AppError::Invalid(e.to_string()))?;
    options.encoding = encoding;
    deliver(text, documents.len() as u64, &options, &to)
}
