//! The tools an assistant has, and the rules on each data source.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, watch};

use super::Refusal;
use super::grant::{self, Grant};
#[cfg(test)]
use super::paths::STOP_FILE;
use super::paths::stopped;
use super::query;
use crate::connection::config::{AiAccess, ConnectionConfig, Driver};
use crate::connection::state::{self, Connections};
use crate::storage::history::{History, NewEntry, now_ms};
use crate::storage::secrets::{self, SecretStore};
use crate::storage::store::ConnectionStore;

/// One request from an assistant. `source` is a data source id from `list_sources`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum Call {
    ListSources,
    ListTables {
        source: String,
    },
    DescribeTable {
        source: String,
        schema: String,
        table: String,
    },
    RunQuery {
        source: String,
        sql: String,
    },
    ExplainQuery {
        source: String,
        sql: String,
    },
}

/// A query waiting for the user's yes.
#[derive(Debug, Clone, Serialize)]
pub struct ApprovalRequest {
    /// One connection from an assistant.
    pub session: String,
    /// What the assistant calls itself, which is not checked.
    pub client: String,
    pub source_id: String,
    pub source: String,
    pub production: bool,
    pub sql: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Running,
    Ok,
    Refused,
    Failed,
}

/// One thing an assistant asked for. A later entry with the same `id` replaces
/// the earlier one.
#[derive(Debug, Clone, Serialize)]
pub struct Activity {
    pub id: String,
    /// Milliseconds since the Unix epoch.
    pub at_ms: i64,
    pub client: String,
    pub source_id: String,
    pub source: String,
    /// The tool's name.
    pub action: String,
    /// `schema.table`, for a description.
    pub table: Option<String>,
    pub sql: Option<String>,
    pub status: Status,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Run,
    Refuse,
    /// Nobody can be asked: the app is closed.
    Unavailable,
}

pub trait Approver: Send + Sync {
    fn approve<'a>(&'a self, request: ApprovalRequest) -> BoxFuture<'a, Decision>;

    /// An assistant's connection closed: nothing it asked for is wanted now.
    fn session_ended(&self, _session: &str) {}

    /// Something an assistant asked for, for the app to show.
    fn activity(&self, _entry: Activity) {}
}

/// The approver of a process with no window.
pub struct Unattended;

impl Approver for Unattended {
    fn approve<'a>(&'a self, _: ApprovalRequest) -> BoxFuture<'a, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

pub struct Service {
    dir: PathBuf,
    store: ConnectionStore,
    secrets: Arc<dyn SecretStore>,
    history: History,
    approver: Arc<dyn Approver>,
    conns: Connections,
    /// The saved settings each open connection was made with.
    opened: tokio::sync::Mutex<HashMap<String, ConnectionConfig>>,
    /// The stop switch of each query that is running.
    jobs: Mutex<Jobs>,
    /// How many queries may run at once.
    running: Semaphore,
}

type Jobs = HashMap<String, watch::Sender<bool>>;

const MAX_RUNNING: usize = 8;

impl Service {
    pub fn new(
        dir: PathBuf,
        secrets: Arc<dyn SecretStore>,
        history: History,
        approver: Arc<dyn Approver>,
    ) -> Self {
        Self {
            store: ConnectionStore::new(dir.join("connections.json")),
            dir,
            secrets,
            history,
            approver,
            conns: Connections::default(),
            opened: Default::default(),
            jobs: Default::default(),
            running: Semaphore::new(MAX_RUNNING),
        }
    }

    pub fn session_ended(&self, session: &str) {
        self.approver.session_ended(session);
    }

    pub async fn handle(&self, session: &str, client: &str, call: Call) -> Result<Value, Refusal> {
        self.not_stopped()?;
        let client = clean(client);
        match call {
            Call::ListSources => self.list_sources().await,
            Call::ListTables { source } => {
                let config = self.connected(&source).await?;
                let conn = self.conns.get(&source).await?;
                let schema = conn.db.schema().await;
                self.looked(&client, &config, "list_tables", None, schema.is_ok());
                let schema = schema.map_err(|e| said(&e.to_string(), &config))?;
                let schemas: Vec<Value> = schema
                    .schemas
                    .iter()
                    .map(|s| {
                        let tables: Vec<Value> = s
                            .tables
                            .iter()
                            .map(|t| json!({ "name": t.name, "kind": t.kind }))
                            .collect();
                        json!({ "name": s.name, "tables": tables })
                    })
                    .collect();
                Ok(json!({ "schemas": schemas }))
            }
            Call::DescribeTable {
                source,
                schema,
                table,
            } => {
                let config = self.connected(&source).await?;
                let conn = self.conns.get(&source).await?;
                let detail = conn.db.table_detail(&schema, &table).await;
                let name = format!("{schema}.{table}");
                self.looked(
                    &client,
                    &config,
                    "describe_table",
                    Some(name),
                    detail.is_ok(),
                );
                let detail = detail.map_err(|e| said(&e.to_string(), &config))?;
                let mut told =
                    serde_json::to_value(detail).map_err(|e| Refusal::new(e.to_string()))?;
                // The owner is a user name.
                if let Some(stats) = told.get_mut("stats").and_then(Value::as_object_mut) {
                    stats.shift_remove("owner");
                }
                Ok(told)
            }
            Call::RunQuery { source, sql } => {
                self.query(session, &client, &source, &sql, false).await
            }
            Call::ExplainQuery { source, sql } => {
                self.query(session, &client, &source, &sql, true).await
            }
        }
    }

    /// Report a schema read, which is over as soon as it is asked.
    fn looked(
        &self,
        client: &str,
        config: &ConnectionConfig,
        action: &str,
        table: Option<String>,
        ok: bool,
    ) {
        let status = if ok { Status::Ok } else { Status::Failed };
        let mut entry = activity(client, config, action, status);
        entry.table = table;
        self.approver.activity(entry);
    }

    /// Stop a query. One that has not started yet never does.
    pub fn cancel(&self, job: &str) {
        if let Some(stop) = self.jobs().get(job) {
            stop.send_replace(true);
        }
    }

    /// Stop every query.
    pub fn cancel_all(&self) {
        for stop in self.jobs().values() {
            stop.send_replace(true);
        }
    }

    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Run `work`, which is the query `job` on `source`, unless it is stopped.
    async fn stoppable<T>(
        &self,
        source: &str,
        job: &str,
        mut stop: watch::Receiver<bool>,
        work: impl Future<Output = Result<T, Refusal>>,
    ) -> Result<T, Refusal> {
        let stopped = || Refusal::new("Stopped in RecordPro");
        if *stop.borrow() {
            return Err(stopped());
        }
        tokio::pin!(work);
        // Wrapped, so that the guard `wait_for` returns is not kept.
        let asked = async move {
            let _ = stop.wait_for(|stop| *stop).await;
        };
        tokio::select! {
            outcome = &mut work => outcome,
            _ = asked => loop {
                // Asked again and again: the query may still be opening its
                // connection, where there is nothing to cancel yet.
                let _ = self.conns.cancel(source, job).await;
                if tokio::time::timeout(Duration::from_millis(50), &mut work).await.is_ok() {
                    break Err(stopped());
                }
            },
        }
    }

    fn not_stopped(&self) -> Result<(), Refusal> {
        if stopped(&self.dir) {
            return Err(Refusal::new(
                "AI access is turned off in RecordPro. The user can turn it back on there.",
            ));
        }
        Ok(())
    }

    /// The user's grant for this source as it is now saved. Without one it
    /// does not exist, as far as an assistant can tell.
    async fn granted(&self, config: &ConnectionConfig) -> Option<Grant> {
        if config.effective_ai_access() == AiAccess::Off {
            return None;
        }
        let (store, config) = (self.secrets.clone(), config.clone());
        tokio::task::spawn_blocking(move || grant::load(store.as_ref(), &config))
            .await
            .ok()?
    }

    /// The saved source, if assistants may see it. Read every time, so that a
    /// change in the app applies to the next call.
    async fn source(&self, id: &str) -> Result<(ConnectionConfig, Grant), Refusal> {
        if let Ok(config) = self.store.get(id)
            && let Some(grant) = self.granted(&config).await
        {
            return Ok((config, grant));
        }
        Err(Refusal::new("No such data source. Use list_sources."))
    }

    async fn list_sources(&self) -> Result<Value, Refusal> {
        let saved = self
            .store
            .list()
            .map_err(|_| Refusal::new("RecordPro's data sources could not be read"))?;
        let mut sources = Vec::new();
        for c in saved {
            if self.granted(&c).await.is_none() {
                continue;
            }
            // A file's folder can name the user, so only its own name is told.
            let database = match c.driver {
                Driver::Sqlite => c
                    .file
                    .as_deref()
                    .and_then(|f| std::path::Path::new(f).file_name())
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                _ => c.database.clone(),
            };
            sources.push(
                json!({ "id": c.id, "name": c.name, "driver": c.driver, "database": database }),
            );
        }
        Ok(json!({ "sources": sources }))
    }

    /// Make sure there is a connection made with the source's settings as they
    /// are now, and return them.
    async fn connected(&self, id: &str) -> Result<ConnectionConfig, Refusal> {
        let mut opened = self.opened.lock().await;
        let (config, grant) = match self.source(id).await {
            Ok(found) => found,
            Err(gone) => {
                if opened.remove(id).is_some() {
                    self.conns.remove(id).await;
                }
                return Err(gone);
            }
        };
        if opened.get(id) == Some(&config) && self.conns.get(id).await.is_ok() {
            return Ok(config);
        }
        if opened.remove(id).is_some() {
            self.conns.remove(id).await;
        }
        // The reason can name the host or the user, so none is given.
        let failed = || {
            Refusal::new(format!(
                "Could not connect to {}. Open it in RecordPro to see why.",
                config.name
            ))
        };
        // Read-only whatever the source says, which opens a SQLite file that way.
        let mut reading = config.clone();
        reading.advanced.read_only = true;
        let conn = state::open(
            &reading,
            secrets::exposed(&grant.password),
            secrets::exposed(&grant.ssh_secret),
            &self.dir,
        )
        .await
        .map_err(|_| failed())?;
        self.conns.insert(id.to_string(), conn).await;
        opened.insert(id.to_string(), config.clone());
        Ok(config)
    }

    async fn query(
        &self,
        session: &str,
        client: &str,
        id: &str,
        sql: &str,
        explain: bool,
    ) -> Result<Value, Refusal> {
        let (config, _) = self.source(id).await?;
        // Nobody is asked to approve what would be refused anyway.
        query::check(sql)?;
        let action = if explain {
            "explain_query"
        } else {
            "run_query"
        };
        let mut entry = activity(client, &config, action, Status::Running);
        entry.sql = Some(sql.into());
        if config.effective_ai_access() == AiAccess::Ask {
            let request = ApprovalRequest {
                session: session.into(),
                client: client.into(),
                source_id: id.into(),
                source: config.name.clone(),
                production: config.advanced.production,
                sql: sql.into(),
            };
            let decision = self.approver.approve(request).await;
            if decision != Decision::Run {
                entry.status = Status::Refused;
                self.approver.activity(entry.clone());
            }
            match decision {
                Decision::Run => {}
                Decision::Refuse => return Err(Refusal::new("The user did not allow this query")),
                Decision::Unavailable => {
                    return Err(Refusal::new("Open RecordPro to approve this"));
                }
            }
            // Waiting takes a while, and the user may have stopped it all.
            self.not_stopped()?;
        }
        // The yes was for the source as it was then.
        let allowed = config;
        let config = self.connected(id).await?;
        if config != allowed {
            return Err(Refusal::new(
                "The data source changed while this waited. Try again.",
            ));
        }
        self.not_stopped()?;
        let Ok(_permit) = self.running.try_acquire() else {
            entry.status = Status::Refused;
            self.approver.activity(entry);
            return Err(Refusal::new(
                "Too many queries are running. Try again shortly.",
            ));
        };
        // Listed before it is reported, so that whoever hears of it can stop it.
        let (stop, stopped) = watch::channel(false);
        self.jobs().insert(entry.id.clone(), stop);
        let started = std::time::Instant::now();
        self.approver.activity(entry.clone());
        let work = async {
            self.not_stopped()?;
            let outcome = if explain {
                query::explain(&self.conns, id, &entry.id, sql)
                    .await
                    .map(|plan| (json!({ "plan": plan }), None))
            } else {
                query::run_read_only(&self.conns, id, &entry.id, sql)
                    .await
                    .map(|a| {
                        let rows = a.rows.len() as u64;
                        (json!(a), Some(rows))
                    })
            };
            // Stopped from another process while it ran: keep the rows back.
            self.not_stopped()?;
            outcome
        };
        let outcome = self.stoppable(id, &entry.id, stopped, work).await;
        self.jobs().remove(&entry.id);
        entry.status = if outcome.is_ok() {
            Status::Ok
        } else {
            Status::Failed
        };
        entry.duration_ms = Some(started.elapsed().as_millis() as u64);
        self.approver.activity(entry);
        if config.advanced.record_history {
            let database = match config.driver {
                Driver::Sqlite => "main",
                _ => config.database.as_str(),
            };
            // A failure to write history must not hide the answer.
            let _ = self
                .history
                .add(NewEntry {
                    connection_id: id,
                    connection: &config.name,
                    database,
                    sql,
                    ok: outcome.is_ok(),
                    duration_ms: started.elapsed().as_millis() as u64,
                    rows: outcome.as_ref().ok().and_then(|(_, rows)| *rows),
                    message: outcome.as_ref().err().map(|r| r.0.as_str()),
                    client: Some(client),
                })
                .await;
        }
        outcome
            .map(|(value, _)| value)
            .map_err(|r| said(&r.0, &config))
    }
}

fn activity(client: &str, config: &ConnectionConfig, action: &str, status: Status) -> Activity {
    Activity {
        id: uuid::Uuid::new_v4().to_string(),
        at_ms: now_ms(),
        client: client.into(),
        source_id: config.id.clone(),
        source: config.name.clone(),
        action: action.into(),
        table: None,
        sql: None,
        status,
        duration_ms: None,
    }
}

/// An assistant's name, fit to store and show.
fn clean(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    if name.trim().is_empty() {
        "An assistant".into()
    } else {
        name
    }
}

fn said(message: &str, config: &ConnectionConfig) -> Refusal {
    Refusal::new(redact(message, config))
}

/// Take the source's host, users and machines out of a database's message.
fn redact(message: &str, config: &ConnectionConfig) -> String {
    let mut out = hide_logins(message);
    for secret in [
        &config.ssh.host,
        &config.host,
        &config.ssh.user,
        &config.user,
    ] {
        out = hide_word(&out, secret);
    }
    out
}

/// MySQL names the login as `'user'@'host'`, where the host is this computer's
/// address as the server sees it.
fn hide_logins(message: &str) -> String {
    let mut out = message.to_string();
    let mut from = 0;
    while let Some(at) = out[from..].find("'@'").map(|i| from + i) {
        let start = out[..at].rfind('\'');
        let end = out[at + 3..].find('\'').map(|i| at + 3 + i + 1);
        match (start, end) {
            (Some(start), Some(end)) => {
                out.replace_range(start..end, "(login)");
                from = start;
            }
            _ => from = at + 3,
        }
    }
    out
}

/// Replace `word` where it stands on its own.
fn hide_word(text: &str, word: &str) -> String {
    if word.is_empty() {
        return text.to_string();
    }
    let part = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (at, _) in text.match_indices(word) {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        if at < copied || before.is_some_and(part) || after.is_some_and(part) {
            continue;
        }
        out.push_str(&text[copied..at]);
        out.push_str("(hidden)");
        copied = at + word.len();
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/service.rs"]
mod tests;
