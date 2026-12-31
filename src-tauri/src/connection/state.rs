use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::RwLock;
use tokio::task::JoinHandle;

use crate::connection::config::{ConnectionConfig, Driver};
use crate::connection::tunnel::{self, Tunnel};
use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::storage::history::History;
use crate::storage::secrets::SecretStore;
use crate::storage::store::ConnectionStore;

/// Everything the commands share.
pub struct AppState {
    pub dir: PathBuf,
    pub log: crate::storage::errorlog::ErrorLog,
    pub store: Arc<ConnectionStore>,
    pub secrets: Arc<dyn SecretStore>,
    pub history: History,
    /// The new name of a damaged history file that was replaced at startup.
    pub history_set_aside: Option<String>,
    pub conns: Connections,
    pub exports: Exports,
}

/// The exports and table pages that are running, so one can be told to stop.
#[derive(Default)]
pub struct Exports(
    std::sync::Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Cancels that came before their run was registered.
    std::sync::Mutex<Vec<String>>,
);

impl Exports {
    /// Register a run. It is removed when the returned guard is dropped, however the run ends.
    pub fn start(&self, job: String, cancel: Arc<AtomicBool>) -> Running<'_> {
        let mut early = self.1.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = early.iter().position(|j| *j == job) {
            early.remove(at);
            cancel.store(true, Ordering::SeqCst);
        }
        drop(early);
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(job.clone(), cancel);
        Running { exports: self, job }
    }

    pub fn cancel(&self, job: &str) {
        if let Some(flag) = self.0.lock().unwrap_or_else(|e| e.into_inner()).get(job) {
            flag.store(true, Ordering::SeqCst);
        } else {
            let mut early = self.1.lock().unwrap_or_else(|e| e.into_inner());
            // A cancel after a run has ended lands here too, so only a few are kept.
            if early.len() >= 16 {
                early.remove(0);
            }
            early.push(job.to_string());
        }
    }
}

pub struct Running<'a> {
    exports: &'a Exports,
    job: String,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.exports
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.job);
    }
}

/// A connected data source: the pool, and the things that must live as long as
/// it does (the SSH tunnel, the keep-alive task).
pub struct OpenConn {
    pub db: Db,
    pub config: ConnectionConfig,
    _tunnel: Option<Tunnel>,
    keepalive: Option<JoinHandle<()>>,
}

impl OpenConn {
    /// A page of a table. The filter is SQL the user typed, so on a read-only
    /// source it runs where it cannot write.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub async fn page(
        &self,
        schema: &str,
        table: &str,
        sort: Option<&db::Sort>,
        offset: i64,
        limit: i64,
        known_total: Option<i64>,
        filter: Option<&str>,
    ) -> AppResult<db::Page> {
        self.page_watched(
            schema,
            table,
            sort,
            offset,
            limit,
            known_total,
            filter,
            None,
        )
        .await
    }

    /// A page of a table, ended by the source's query time limit or by `stop`.
    /// The filter is SQL the user typed, so on a read-only source it runs where
    /// it cannot write.
    #[allow(clippy::too_many_arguments)]
    pub async fn page_watched(
        &self,
        schema: &str,
        table: &str,
        sort: Option<&db::Sort>,
        offset: i64,
        limit: i64,
        known_total: Option<i64>,
        filter: Option<&str>,
        stop: Option<&AtomicBool>,
    ) -> AppResult<db::Page> {
        use db::drivers::{mysql, postgres, sqlite};
        let watch = db::watch::Watch {
            limit: Some(Duration::from_secs(
                self.config.advanced.query_timeout_secs.max(1),
            )),
            stop,
        };
        let mut page = match &self.db {
            Db::Sqlite(p) => {
                sqlite::page_watched(
                    p,
                    schema,
                    table,
                    sort,
                    offset,
                    limit,
                    known_total,
                    filter,
                    watch,
                )
                .await
            }
            Db::Postgres(p) => {
                postgres::page_in(
                    p,
                    self.config.advanced.read_only,
                    schema,
                    table,
                    sort,
                    offset,
                    limit,
                    known_total,
                    filter,
                    watch,
                )
                .await
            }
            Db::MySql(p) => {
                mysql::page_watched(
                    p,
                    schema,
                    table,
                    sort,
                    offset,
                    limit,
                    known_total,
                    filter,
                    watch,
                )
                .await
            }
            Db::Mongo(_) | Db::Redis(_) => Err(db::not_sql()),
        }?;
        db::binary::cut_to_fit(&mut page.rows, db::MAX_RESULT_BYTES);
        Ok(page)
    }

    /// The window asks before changing a production source. This is where that
    /// yes is required, so a change that did not ask cannot happen.
    pub fn may_change(&self, confirmed: bool) -> AppResult<()> {
        if self.config.advanced.production && !confirmed {
            return Err(AppError::Invalid(
                "This data source is marked as production, so this change needs to be confirmed. Reconnect it if you have just changed that setting.".into(),
            ));
        }
        Ok(())
    }

    /// The local end of the SSH tunnel, when there is one.
    pub fn tunnel_port(&self) -> Option<u16> {
        self._tunnel.as_ref().map(|t| t.local_port)
    }

    /// A connection with no tunnel and no keep-alive, for built-in data.
    pub fn new(db: Db, config: ConnectionConfig) -> Self {
        Self {
            db,
            config,
            _tunnel: None,
            keepalive: None,
        }
    }
}

impl Drop for OpenConn {
    fn drop(&mut self) {
        if let Some(task) = &self.keepalive {
            task.abort();
        }
    }
}

const KEEPALIVE_EVERY: Duration = Duration::from_secs(30);

/// Once `ssh` is gone nothing should try to connect again, so the pool is
/// closed rather than left to find a new way to the same port.
fn close_when_tunnel_dies(tunnel: &Tunnel, db: Db) {
    let closed = tunnel.closed();
    tokio::spawn(async move {
        if closed.await {
            db.close().await;
        }
    });
}

/// Through a tunnel a wrong driver, host or port is often only silence, which
/// the pool reports as having no connection free. Say what that means.
fn behind_tunnel(error: AppError, config: &ConnectionConfig) -> AppError {
    match error {
        AppError::Database(sqlx::Error::PoolTimedOut) => AppError::Tunnel(format!(
            "the tunnel opened, but the database did not answer within {} s. Check the driver, host and port. \
             The host is looked up from the SSH server: if the database runs on that server, use 127.0.0.1.",
            config.advanced.connect_timeout_secs.max(1)
        )),
        other => other,
    }
}

/// Connect to a data source, opening its SSH tunnel first when it has one.
pub async fn open(
    config: &ConnectionConfig,
    password: Option<&str>,
    ssh_secret: Option<&str>,
    askpass_dir: &Path,
) -> AppResult<OpenConn> {
    config.validate().map_err(AppError::Invalid)?;
    if config.is_unprotected_remote() && !config.advanced.allow_insecure {
        let (kind, risk) = match config.driver {
            Driver::Mysql => ("MySQL", "the password could be intercepted"),
            Driver::Postgres => (
                "PostgreSQL",
                "everything sent, data included, could be read",
            ),
            Driver::Redis => (
                "Redis",
                "the password and everything sent, data included, could be read",
            ),
            _ => ("MongoDB", "everything sent, data included, could be read"),
        };
        return Err(AppError::Invalid(format!(
            "{} is a remote {kind} server and this connection is not encrypted, so {risk}. \
             Turn on SSL (verify-ca or verify-full) or an SSH tunnel, or tick \"I accept this risk\" in the data source settings.",
            config.host
        )));
    }
    let timeout = Duration::from_secs(config.advanced.connect_timeout_secs.max(1));

    let mut tunnel = None;
    let mut port = None;
    if config.ssh.enabled {
        let t = tunnel::open(
            &config.ssh,
            &config.host,
            config.port,
            ssh_secret,
            askpass_dir,
            timeout.as_secs(),
        )
        .await?;
        port = Some(t.local_port);
        tunnel = Some(t);
    }

    let db = match config.driver {
        Driver::Sqlite => {
            let file = config.file.as_deref().unwrap_or_default();
            Db::Sqlite(
                db::drivers::sqlite::open_file(
                    &tunnel::expand_home(file),
                    config.advanced.read_only,
                    timeout,
                    config.advanced.reconnect,
                )
                .await?,
            )
        }
        Driver::Postgres => Db::Postgres(
            db::drivers::postgres::connect(config, password, port)
                .await
                .map_err(|e| {
                    if port.is_some() {
                        behind_tunnel(e, config)
                    } else {
                        e
                    }
                })?,
        ),
        Driver::Mysql => Db::MySql(
            db::drivers::mysql::connect(config, password, port)
                .await
                .map_err(|e| {
                    if port.is_some() {
                        behind_tunnel(e, config)
                    } else {
                        e
                    }
                })?,
        ),
        Driver::Mongodb => Db::Mongo(db::drivers::mongo::connect(config, password, port).await?),
        Driver::Redis => Db::Redis(std::sync::Arc::new(
            db::drivers::redisdb::connect(config, password, port).await?,
        )),
    };

    let keepalive = config.advanced.keep_alive.then(|| {
        let db = db.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(KEEPALIVE_EVERY).await;
                let _ = db.ping().await;
            }
        })
    });
    if let Some(tunnel) = &tunnel {
        close_when_tunnel_dies(tunnel, db.clone());
    }
    Ok(OpenConn {
        db,
        config: config.clone(),
        _tunnel: tunnel,
        keepalive,
    })
}

/// What "Test connection" reports.
pub struct TestOutcome {
    pub version: String,
    pub millis: u128,
}

pub async fn test(
    config: &ConnectionConfig,
    password: Option<&str>,
    ssh_secret: Option<&str>,
    askpass_dir: &Path,
) -> AppResult<TestOutcome> {
    let started = Instant::now();
    // A test only checks that the server can be reached and logged in to, so
    // the user's "Session setup SQL" is left out: it may be slow, or fail
    // for reasons that have nothing to do with the connection.
    let mut config = config.clone();
    config.advanced.on_connect.clear();
    let conn = open(&config, password, ssh_secret, askpass_dir).await?;
    let version = conn.db.version().await?;
    let millis = started.elapsed().as_millis();
    conn.db.close().await;
    Ok(TestOutcome { version, millis })
}

/// A console's connection, with what is needed to stop it kept apart from the
/// session itself, which a running query holds.
struct Pinned {
    session: Arc<tokio::sync::Mutex<db::Session>>,
    /// The server's id for the connection.
    backend: Option<i64>,
    /// The same for SQLite, which is stopped from inside the process.
    stop: Option<Arc<db::Stop>>,
}

const STOP_LIMIT: Duration = Duration::from_secs(3);

/// Close a connection, waiting only a moment: closing a pool waits for its
/// queries, which nobody should have to. A busy one finishes in the background.
async fn close(conn: Arc<OpenConn>) {
    let closing = tokio::spawn(async move { conn.db.close().await });
    // Dropping the handle leaves the task running.
    let _ = tokio::time::timeout(Duration::from_millis(200), closing).await;
}

/// Empty while the connection is being opened.
type Slot = Arc<tokio::sync::OnceCell<Pinned>>;

/// Open connections by id.
#[derive(Default)]
pub struct Connections {
    map: RwLock<HashMap<String, Arc<OpenConn>>>,
    /// Pinned console sessions by (connection id, console id). One query runs
    /// per session at a time. The lock is never held while connecting, so one
    /// slow server does not hold up the others.
    sessions: tokio::sync::Mutex<HashMap<(String, String), Slot>>,
}

impl Connections {
    /// Register a connection, replacing (and closing) any earlier one with the same id.
    pub async fn insert(&self, id: String, conn: OpenConn) {
        // The map first: a session being opened then sees it is out of date.
        let previous = self.map.write().await.insert(id.clone(), Arc::new(conn));
        self.sessions.lock().await.retain(|(c, _), _| c != &id);
        if let Some(old) = previous {
            close(old).await;
        }
    }

    /// The pinned session for a console, opened on first use.
    pub async fn session(
        &self,
        id: &str,
        console: &str,
    ) -> AppResult<Arc<tokio::sync::Mutex<db::Session>>> {
        let conn = self.get(id).await?;
        let key = (id.to_string(), console.to_string());
        let slot = self
            .sessions
            .lock()
            .await
            .entry(key.clone())
            .or_default()
            .clone();
        let pinned = slot
            .get_or_try_init(|| async {
                let mut session = conn.db.open_session().await?;
                Ok::<_, AppError>(Pinned {
                    backend: session.backend_id().await,
                    stop: session.stopper(),
                    session: Arc::new(tokio::sync::Mutex::new(session)),
                })
            })
            .await?;
        // The console may have been closed, or the source removed or reopened,
        // while this was connecting.
        let sessions = self.sessions.lock().await;
        let wanted = sessions.get(&key).is_some_and(|s| Arc::ptr_eq(s, &slot))
            && Arc::ptr_eq(&self.get(id).await?, &conn);
        if !wanted {
            return Err(AppError::Invalid(
                "The console was closed while it was connecting".into(),
            ));
        }
        Ok(pinned.session.clone())
    }

    /// Drop a console's session (closing its connection and so any open transaction).
    pub async fn end_session(&self, id: &str, console: &str) {
        let key = (id.to_string(), console.to_string());
        self.sessions.lock().await.remove(&key);
    }

    /// After something failed on a console: whether its connection is gone, and
    /// if so forget it, so that the next run connects again. Nothing is run
    /// again here, because what the old connection held is lost with it.
    pub async fn drop_dead_session(&self, id: &str, console: &str) -> bool {
        const ANSWERS_WITHIN: Duration = Duration::from_secs(5);
        let key = (id.to_string(), console.to_string());
        let slot = self.sessions.lock().await.get(&key).cloned();
        let Some(slot) = slot else {
            return false;
        };
        let Some(session) = slot.get().map(|p| p.session.clone()) else {
            return false;
        };
        let alive =
            tokio::time::timeout(ANSWERS_WITHIN, async { session.lock().await.alive().await })
                .await
                .unwrap_or(false);
        if !alive {
            let mut sessions = self.sessions.lock().await;
            if sessions.get(&key).is_some_and(|s| Arc::ptr_eq(s, &slot)) {
                sessions.remove(&key);
            }
        }
        !alive
    }

    /// Stop the statement a console is running, if the server can. The session
    /// stays open. Returns whether a stop was asked for.
    pub async fn cancel(&self, id: &str, console: &str) -> AppResult<bool> {
        let key = (id.to_string(), console.to_string());
        let slot = self.sessions.lock().await.get(&key).cloned();
        let Some(pinned) = slot.as_ref().and_then(|s| s.get()) else {
            return Ok(false);
        };
        if let Some(stop) = &pinned.stop {
            stop.request();
            return Ok(true);
        }
        match pinned.backend {
            Some(b) => {
                self.get(id).await?.db.cancel(b).await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Close a console's connection from the server's side, ending whatever it
    /// is running. Returns whether there was one to close.
    pub async fn kill(&self, id: &str, console: &str) -> AppResult<bool> {
        let key = (id.to_string(), console.to_string());
        let slot = self.sessions.lock().await.get(&key).cloned();
        let Some(backend) = slot.as_ref().and_then(|s| s.get()?.backend) else {
            return Ok(false);
        };
        self.get(id).await?.db.kill(backend).await?;
        Ok(true)
    }

    pub async fn get(&self, id: &str) -> AppResult<Arc<OpenConn>> {
        let conn = self
            .map
            .read()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::UnknownConnection(id.to_string()))?;
        if conn._tunnel.as_ref().is_some_and(|t| !t.is_open()) {
            return Err(AppError::Tunnel(
                "the SSH tunnel closed. Disconnect this data source and connect it again.".into(),
            ));
        }
        Ok(conn)
    }

    /// Disconnect. Console statements are stopped. Other queries run to their
    /// end in the background: the pool, and the tunnel they go through, close
    /// after them.
    pub async fn remove(&self, id: &str) {
        self.stop_consoles(id).await;
        let conn = self.map.write().await.remove(id);
        self.sessions.lock().await.retain(|(conn, _), _| conn != id);
        if let Some(conn) = conn {
            close(conn).await;
        }
    }

    /// Ask every console of a source that is running something to stop it.
    async fn stop_consoles(&self, id: &str) {
        let running: Vec<String> = self
            .sessions
            .lock()
            .await
            .iter()
            .filter(|((c, _), slot)| {
                c == id && slot.get().is_some_and(|p| p.session.try_lock().is_err())
            })
            .map(|((_, console), _)| console.clone())
            .collect();
        for console in running {
            // A server that cannot be reached is being disconnected from anyway.
            let _ = tokio::time::timeout(STOP_LIMIT, self.cancel(id, &console)).await;
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/connection/state.rs"]
mod tests;
