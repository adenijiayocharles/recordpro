//! In the open app: the queries waiting for the user's answer, and what
//! assistants have been doing.

use std::collections::{HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use super::service::{Activity, ApprovalRequest, Approver, Decision, Status};

const ANSWER_WITHIN: Duration = Duration::from_secs(60);
/// More than anyone would read; the rest are refused.
pub const MAX_WAITING: usize = 20;
const KEPT: usize = 200;

/// The user's answer to a waiting query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Once,
    /// And the rest from this assistant on this source, until it disconnects.
    Session,
    Refuse,
}

/// A query waiting, as the window shows it.
#[derive(Debug, Clone, Serialize)]
pub struct Waiting {
    pub id: String,
    pub client: String,
    pub source_id: String,
    pub source: String,
    pub production: bool,
    pub sql: String,
}

struct Pending {
    session: String,
    settings: String,
    shown: Waiting,
    answer: oneshot::Sender<Answer>,
}

#[derive(Default)]
struct Inner {
    waiting: Vec<Pending>,
    /// (session, source, its settings) that no longer need asking.
    grants: HashSet<(String, String, String)>,
    activity: VecDeque<Activity>,
}

pub struct Broker {
    inner: Mutex<Inner>,
    /// Tells the window to look again.
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Broker {
    pub fn new(changed: Box<dyn Fn() + Send + Sync>) -> Self {
        Self {
            inner: Mutex::default(),
            changed,
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Oldest first.
    pub fn waiting(&self) -> Vec<Waiting> {
        self.inner()
            .waiting
            .iter()
            .map(|p| p.shown.clone())
            .collect()
    }

    /// Oldest first.
    pub fn history(&self) -> Vec<Activity> {
        self.inner().activity.iter().cloned().collect()
    }

    /// The source and job of each query that is running.
    #[cfg(test)]
    pub fn running(&self) -> Vec<(String, String)> {
        self.inner()
            .activity
            .iter()
            .filter(|a| a.status == Status::Running)
            .map(|a| (a.source_id.clone(), a.id.clone()))
            .collect()
    }

    pub fn decide(&self, id: &str, answer: Answer) {
        let pending = {
            let mut inner = self.inner();
            let Some(at) = inner.waiting.iter().position(|p| p.shown.id == id) else {
                return;
            };
            let pending = inner.waiting.remove(at);
            if answer == Answer::Session && !pending.shown.production {
                inner.grants.insert((
                    pending.session.clone(),
                    pending.shown.source_id.clone(),
                    pending.settings.clone(),
                ));
            }
            pending
        };
        let _ = pending.answer.send(answer);
        (self.changed)();
    }

    /// Tell the window to look again.
    pub fn notify(&self) {
        (self.changed)();
    }

    /// Refuse everything waiting and forget every grant.
    pub fn refuse_all(&self) {
        {
            let mut inner = self.inner();
            // Dropping the senders answers each with a refusal.
            inner.waiting.clear();
            inner.grants.clear();
        }
        (self.changed)();
    }

    async fn ask(&self, request: ApprovalRequest) -> Decision {
        let (answer, answered) = oneshot::channel();
        let id = uuid::Uuid::new_v4().to_string();
        {
            let mut inner = self.inner();
            let key = (
                request.session.clone(),
                request.source_id.clone(),
                request.settings.clone(),
            );
            // The source may have been marked production since the grant.
            if !request.production && inner.grants.contains(&key) {
                return Decision::Run;
            }
            if inner.waiting.len() >= MAX_WAITING {
                return Decision::Refuse;
            }
            inner.waiting.push(Pending {
                session: request.session,
                settings: request.settings,
                shown: Waiting {
                    id: id.clone(),
                    client: request.client,
                    source_id: request.source_id,
                    source: request.source,
                    production: request.production,
                    sql: request.sql,
                },
                answer,
            });
        }
        (self.changed)();
        // Taken off the list however this ends, also when the asker gives up.
        let _listed = Listed { broker: self, id };
        match tokio::time::timeout(ANSWER_WITHIN, answered).await {
            Ok(Ok(Answer::Once | Answer::Session)) => Decision::Run,
            _ => Decision::Refuse,
        }
    }
}

struct Listed<'a> {
    broker: &'a Broker,
    id: String,
}

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        let removed = {
            let mut inner = self.broker.inner();
            let before = inner.waiting.len();
            inner.waiting.retain(|p| p.shown.id != self.id);
            inner.waiting.len() != before
        };
        if removed {
            (self.broker.changed)();
        }
    }
}

impl Approver for Broker {
    fn approve<'a>(&'a self, request: ApprovalRequest) -> BoxFuture<'a, Decision> {
        Box::pin(self.ask(request))
    }

    fn session_ended(&self, session: &str) {
        {
            let mut inner = self.inner();
            inner.waiting.retain(|p| p.session != session);
            inner.grants.retain(|(s, _, _)| s != session);
        }
        (self.changed)();
    }

    fn activity(&self, entry: Activity) {
        {
            let mut inner = self.inner();
            match inner.activity.iter_mut().find(|a| a.id == entry.id) {
                Some(line) => *line = entry,
                None => inner.activity.push_back(entry),
            }
            // What is still running stays: the Stop button reads this list.
            while inner.activity.len() > KEPT {
                let done = |a: &Activity| a.status != Status::Running;
                let Some(oldest) = inner.activity.iter().position(done) else {
                    break;
                };
                inner.activity.remove(oldest);
            }
        }
        (self.changed)();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/approval.rs"]
mod tests;
