//! The Tauri command layer: thin wrappers that check input, call the database
//! layer and return plain data. One file per area; each registers its commands
//! by path in `lib.rs`.

use std::time::Duration;

use crate::db::change::{self, ApplyReport, Change, Planned};
use crate::db::detail::{DdlOptions, ForeignKey, Plan, ServerGroup, TableDetail};
use crate::db::drivers::mongo::{
    AggregateResult, ExportRequest, FindRequest, FindResult, IndexInfo, IndexRequest, Mongo,
};
use crate::db::drivers::redisdb::{ConsoleReply, KeyDetail, Redis, RedisEdit, ScanResult};
use crate::db::edit::{self, RowEdit};
use crate::transfer::compare::{self, Diff, DiffKind, DiffRow, Script, Target};
use crate::transfer::export::{self, ExportOptions, Exporter};
use crate::transfer::import::{self, ColumnMapping, Guess, ImportOptions};
use crate::transfer::mongo_export::{self, DocFormat};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::connection::config::{ConnectionConfig, Driver, SecretStatus, Secrets};
use crate::connection::state::{self, AppState, OpenConn};
use crate::db::{Db, Page, QueryError, QueryRun, Schema, SchemaInfo, Sort, sample};
use crate::error::{AppError, AppResult};
use crate::storage::history::HistoryEntry;
use crate::{connection::tunnel, storage::secrets};

pub mod ai;
pub mod connections;
pub mod connections_import;
pub mod data_compare;
pub mod data_export;
pub mod data_import;
pub mod mongo;
pub mod query;
pub mod redis;
pub mod routines;
pub mod schema;
pub mod schema_export;

/// Run work that waits on the disk, the Keychain or a lot of CPU off the async
/// threads, so a slow Keychain prompt or a large file cannot stall other commands.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| AppError::Invalid(format!("A background task failed: {e}")))?
}

#[cfg(test)]
#[path = "../../tests/unit/commands/commands.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/commands/layer.rs"]
mod layer_tests;
