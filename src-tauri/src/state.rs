use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use sqlx::sqlite::SqlitePool;
use tokio::sync::RwLock;

use crate::error::{AppError, AppResult};

/// Open connections, keyed by an id handed to the front end. Pools are cheap
/// to clone (they are reference counted), so callers get a copy and the lock
/// is never held across a query.
#[derive(Default)]
pub struct Connections {
    next_id: AtomicU64,
    pools: RwLock<HashMap<String, SqlitePool>>,
}

impl Connections {
    pub async fn add(&self, pool: SqlitePool) -> String {
        let id = format!("conn-{}", self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        self.pools.write().await.insert(id.clone(), pool);
        id
    }

    pub async fn get(&self, id: &str) -> AppResult<SqlitePool> {
        self.pools
            .read()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::UnknownConnection(id.to_string()))
    }

    pub async fn remove(&self, id: &str) {
        let pool = self.pools.write().await.remove(id);
        if let Some(pool) = pool {
            pool.close().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::sqlite;

    #[tokio::test]
    async fn ids_are_unique_and_removal_closes_the_connection() {
        let conns = Connections::default();
        let a = conns.add(sqlite::open_memory().await.unwrap()).await;
        let b = conns.add(sqlite::open_memory().await.unwrap()).await;
        assert_ne!(a, b);

        let pool = conns.get(&a).await.unwrap();
        conns.remove(&a).await;
        assert!(pool.is_closed());
        assert!(matches!(
            conns.get(&a).await,
            Err(AppError::UnknownConnection(_))
        ));
        assert!(conns.get(&b).await.is_ok());
    }
}
