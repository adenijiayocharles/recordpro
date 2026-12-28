use super::*;

/// The Redis client behind a data source.
async fn redis(state: &State<'_, AppState>, id: &str) -> AppResult<std::sync::Arc<Redis>> {
    match &state.conns.get(id).await?.db {
        Db::Redis(r) => Ok(r.clone()),
        _ => Err(AppError::Invalid("This data source is not Redis".into())),
    }
}

/// The same, for a change: a production source needs a yes first.
async fn redis_to_write(
    state: &State<'_, AppState>,
    id: &str,
    confirmed: bool,
) -> AppResult<std::sync::Arc<Redis>> {
    state.conns.get(id).await?.may_change(confirmed)?;
    redis(state, id).await
}

/// One batch of keys from a Redis database (`db` is its number), found with `SCAN`.
#[tauri::command]
pub async fn redis_scan(
    id: String,
    db: i64,
    pattern: String,
    kind: Option<String>,
    cursor: String,
    state: State<'_, AppState>,
) -> AppResult<ScanResult> {
    redis(&state, &id)
        .await?
        .scan(db, &pattern, kind.as_deref(), &cursor, 200)
        .await
}

/// A key's type, expiry, size and a bounded part of its value.
#[tauri::command]
pub async fn redis_key(
    id: String,
    db: i64,
    key: String,
    offset: usize,
    state: State<'_, AppState>,
) -> AppResult<KeyDetail> {
    redis(&state, &id).await?.key(db, &key, offset).await
}

/// Change one entry of a key's value.
#[tauri::command]
pub async fn redis_edit(
    id: String,
    db: i64,
    key: String,
    edit: RedisEdit,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    redis_to_write(&state, &id, confirmed)
        .await?
        .edit(db, &key, &edit)
        .await
}

/// Rename a key; refuses to replace one that exists.
#[tauri::command]
pub async fn redis_rename(
    id: String,
    db: i64,
    key: String,
    new_name: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    redis_to_write(&state, &id, confirmed)
        .await?
        .rename(db, &key, &new_name)
        .await
}

/// Delete a key. The window asks first.
#[tauri::command]
pub async fn redis_delete(
    id: String,
    db: i64,
    key: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    redis_to_write(&state, &id, confirmed)
        .await?
        .delete(db, &key)
        .await
}

/// Expire a key after `seconds`, or keep it for ever with `None`.
#[tauri::command]
pub async fn redis_ttl(
    id: String,
    db: i64,
    key: String,
    seconds: Option<u64>,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    redis_to_write(&state, &id, confirmed)
        .await?
        .set_ttl(db, &key, seconds)
        .await
}

/// Run a typed redis-cli line. A destructive one comes back with `confirm` set and does not run until sent again with `confirmed`.
#[tauri::command]
pub async fn redis_command(
    id: String,
    db: i64,
    line: String,
    confirmed: Option<bool>,
    state: State<'_, AppState>,
) -> AppResult<ConsoleReply> {
    redis(&state, &id)
        .await?
        .command(db, &line, confirmed.unwrap_or(false))
        .await
}

/// Memory the server reports using, for the status bar; `None` when it will not say.
#[tauri::command]
pub async fn redis_memory(id: String, state: State<'_, AppState>) -> AppResult<Option<String>> {
    Ok(redis(&state, &id).await?.used_memory().await)
}
