use std::path::PathBuf;

use serde::Serialize;
use tauri::State;

use crate::db::{Page, Schema, Sort, sample, sqlite};
use crate::error::AppResult;
use crate::state::Connections;

#[derive(Serialize)]
pub struct Opened {
    pub id: String,
    pub schema: Schema,
}

#[derive(Serialize)]
pub struct TestResult {
    pub version: String,
    pub millis: u128,
}

#[tauri::command]
pub async fn test_sqlite(path: String) -> AppResult<TestResult> {
    let (version, millis) = sqlite::test_file(&PathBuf::from(path)).await?;
    Ok(TestResult { version, millis })
}

#[tauri::command]
pub async fn connect_sqlite(path: String, conns: State<'_, Connections>) -> AppResult<Opened> {
    let pool = sqlite::open_file(&PathBuf::from(path)).await?;
    register(pool, &conns).await
}

#[tauri::command]
pub async fn open_sample(conns: State<'_, Connections>) -> AppResult<Opened> {
    register(sample::open().await?, &conns).await
}

async fn register(pool: sqlx::SqlitePool, conns: &Connections) -> AppResult<Opened> {
    let schema = match sqlite::schema(&pool).await {
        Ok(schema) => schema,
        Err(e) => {
            pool.close().await;
            return Err(e);
        }
    };
    let id = conns.add(pool).await;
    Ok(Opened { id, schema })
}

#[tauri::command]
pub async fn disconnect(id: String, conns: State<'_, Connections>) -> AppResult<()> {
    conns.remove(&id).await;
    Ok(())
}

#[tauri::command]
pub async fn get_schema(id: String, conns: State<'_, Connections>) -> AppResult<Schema> {
    sqlite::schema(&conns.get(&id).await?).await
}

#[tauri::command]
pub async fn table_page(
    id: String,
    table: String,
    sort: Option<Sort>,
    offset: i64,
    limit: i64,
    conns: State<'_, Connections>,
) -> AppResult<Page> {
    sqlite::page(&conns.get(&id).await?, &table, sort.as_ref(), offset, limit).await
}
