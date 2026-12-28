//! Ending a query that has run too long, or that the user has asked to stop.

use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult};

/// What may end a query early.
#[derive(Clone, Copy, Default)]
pub struct Watch<'a> {
    pub limit: Option<Duration>,
    /// Set by the Stop button.
    pub stop: Option<&'a AtomicBool>,
}

impl Watch<'_> {
    pub fn is_off(&self) -> bool {
        self.limit.is_none() && self.stop.is_none()
    }
}

const LOOK_EVERY: Duration = Duration::from_millis(50);
/// How long a cancelled query has to end before it is asked again.
const ASK_AGAIN: Duration = Duration::from_millis(500);
const ASKS: u32 = 10;

/// Run `work`. When the time is up or Stop is pressed, `cancel` tells the
/// database to stop it, and `work` is still waited for, so that its connection
/// is not left mid-query.
pub async fn watched<T, C: Future<Output = ()>>(
    watch: Watch<'_>,
    work: impl Future<Output = AppResult<T>>,
    mut cancel: impl FnMut() -> C,
) -> AppResult<T> {
    let mut work = pin!(work);
    let started = Instant::now();
    let why = loop {
        if watch.stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
            break "Stopped".to_string();
        }
        if let Some(limit) = watch.limit
            && started.elapsed() >= limit
        {
            break format!("Stopped after the {} s query time limit", limit.as_secs());
        }
        if let Ok(done) = tokio::time::timeout(LOOK_EVERY, work.as_mut()).await {
            return done;
        }
    };
    // A page is more than one query, so one cancel can land between two.
    for _ in 0..ASKS {
        cancel().await;
        if tokio::time::timeout(ASK_AGAIN, work.as_mut()).await.is_ok() {
            break;
        }
    }
    Err(AppError::Invalid(why))
}
