use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::RwLock;
use tokio::task::JoinHandle;

use crate::connection::config::{ConnectionConfig, Driver};
use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::storage::history::History;
use crate::storage::secrets::SecretStore;
use crate::storage::store::ConnectionStore;
use crate::connection::tunnel::{self, Tunnel};

/// Everything the commands share.
pub struct AppState {
    pub dir: PathBuf,
    pub store: ConnectionStore,
    pub secrets: Arc<dyn SecretStore>,
    pub history: History,
    pub conns: Connections,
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
        Driver::Postgres => Db::Postgres(db::drivers::postgres::connect(config, password, port).await?),
        Driver::Mysql => Db::MySql(db::drivers::mysql::connect(config, password, port).await?),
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

/// Open connections by id.
type SessionMap = HashMap<(String, String), Arc<tokio::sync::Mutex<db::Session>>>;

#[derive(Default)]
pub struct Connections {
    map: RwLock<HashMap<String, Arc<OpenConn>>>,
    /// Pinned console sessions by (connection id, console id). One query runs
    /// per session at a time.
    sessions: tokio::sync::Mutex<SessionMap>,
    /// The server's id for each session's connection, kept apart from the
    /// session itself so a running query (which holds the session) can be stopped.
    backends: tokio::sync::Mutex<HashMap<(String, String), i64>>,
}

impl Connections {
    /// Register a connection, replacing (and closing) any earlier one with the same id.
    pub async fn insert(&self, id: String, conn: OpenConn) {
        self.sessions.lock().await.retain(|(c, _), _| c != &id);
        self.backends.lock().await.retain(|(c, _), _| c != &id);
        let previous = self.map.write().await.insert(id, Arc::new(conn));
        if let Some(old) = previous {
            old.db.close().await;
        }
    }

    /// The pinned session for a console, opened on first use.
    pub async fn session(
        &self,
        id: &str,
        console: &str,
    ) -> AppResult<Arc<tokio::sync::Mutex<db::Session>>> {
        let conn = self.get(id).await?;
        let mut sessions = self.sessions.lock().await;
        let key = (id.to_string(), console.to_string());
        if let Some(s) = sessions.get(&key) {
            return Ok(s.clone());
        }
        let mut session = conn.db.open_session().await?;
        if let Some(backend) = session.backend_id().await {
            self.backends.lock().await.insert(key.clone(), backend);
        }
        let s = Arc::new(tokio::sync::Mutex::new(session));
        sessions.insert(key, s.clone());
        Ok(s)
    }

    /// Drop a console's session (closing its connection and so any open transaction).
    pub async fn end_session(&self, id: &str, console: &str) {
        let key = (id.to_string(), console.to_string());
        self.sessions.lock().await.remove(&key);
        self.backends.lock().await.remove(&key);
    }

    /// Stop the statement a console is running, if the server can. The session
    /// stays open. Returns whether a stop was asked for.
    pub async fn cancel(&self, id: &str, console: &str) -> AppResult<bool> {
        let key = (id.to_string(), console.to_string());
        let backend = self.backends.lock().await.get(&key).copied();
        match backend {
            Some(b) => {
                self.get(id).await?.db.cancel(b).await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub async fn get(&self, id: &str) -> AppResult<Arc<OpenConn>> {
        self.map
            .read()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::UnknownConnection(id.to_string()))
    }

    pub async fn remove(&self, id: &str) {
        self.sessions.lock().await.retain(|(conn, _), _| conn != id);
        self.backends.lock().await.retain(|(conn, _), _| conn != id);
        let conn = self.map.write().await.remove(id);
        if let Some(conn) = conn {
            conn.db.close().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::drivers::sqlite;

    async fn memory_conn(name: &str) -> OpenConn {
        OpenConn {
            db: Db::Sqlite(sqlite::open_memory().await.unwrap()),
            config: ConnectionConfig::sqlite(name.into(), name.into(), String::new()),
            _tunnel: None,
            keepalive: None,
        }
    }

    #[tokio::test]
    async fn a_manual_transaction_keeps_changes_until_commit_and_drops_them_on_rollback() {
        use crate::db::{Isolation, QueryRun, TxnAction, txn_statements};
        let conns = Connections::default();
        conns.insert("a".into(), memory_conn("a").await).await;
        let conn = conns.get("a").await.unwrap();
        let session = conns.session("a", "c").await.unwrap();
        let go = |action| txn_statements(&conn.config.driver, action, Isolation::Default);
        let count = || async {
            match session
                .lock()
                .await
                .run_from("SELECT count(*) FROM t", 0, 10)
                .await
            {
                QueryRun::Ok { result } => result.rows[0][0].to_string(),
                QueryRun::Error { error } => panic!("{}", error.message),
            }
        };
        session
            .lock()
            .await
            .run_from("CREATE TABLE t (x INTEGER)", 0, 1)
            .await;

        session
            .lock()
            .await
            .txn(&go(TxnAction::Begin))
            .await
            .unwrap();
        session
            .lock()
            .await
            .run_from("INSERT INTO t VALUES (1)", 0, 1)
            .await;
        assert_eq!(count().await, "1");
        session
            .lock()
            .await
            .txn(&go(TxnAction::Rollback))
            .await
            .unwrap();
        assert_eq!(count().await, "0");

        session
            .lock()
            .await
            .txn(&go(TxnAction::Begin))
            .await
            .unwrap();
        session
            .lock()
            .await
            .run_from("INSERT INTO t VALUES (2)", 0, 1)
            .await;
        session
            .lock()
            .await
            .txn(&go(TxnAction::Commit))
            .await
            .unwrap();
        assert_eq!(count().await, "1");
        // A commit with nothing open is the database's error, passed on.
        assert!(
            session
                .lock()
                .await
                .txn(&go(TxnAction::Commit))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn remove_closes_the_connection_and_forgets_the_id() {
        let conns = Connections::default();
        conns.insert("a".into(), memory_conn("a").await).await;
        let held = conns.get("a").await.unwrap();
        conns.remove("a").await;
        let Db::Sqlite(pool) = &held.db else {
            unreachable!()
        };
        assert!(pool.is_closed());
        assert!(matches!(
            conns.get("a").await,
            Err(AppError::UnknownConnection(_))
        ));
        conns.remove("a").await; // removing twice is harmless
    }

    #[tokio::test]
    async fn inserting_the_same_id_again_closes_the_old_connection() {
        let conns = Connections::default();
        conns.insert("a".into(), memory_conn("one").await).await;
        let first = conns.get("a").await.unwrap();
        conns.insert("a".into(), memory_conn("two").await).await;
        let Db::Sqlite(pool) = &first.db else {
            unreachable!()
        };
        assert!(pool.is_closed());
        assert_eq!(conns.get("a").await.unwrap().config.name, "two");
    }

    #[tokio::test]
    async fn opening_a_sqlite_file_through_open_works_and_a_bad_path_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.sqlite");
        let rw = sqlx::sqlite::SqlitePoolOptions::new()
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        sqlx::query("CREATE TABLE t (x)")
            .execute(&rw)
            .await
            .unwrap();
        rw.close().await;

        let cfg =
            ConnectionConfig::sqlite("id".into(), "x".into(), path.to_string_lossy().into_owned());
        let outcome = test(&cfg, None, None, dir.path()).await.unwrap();
        assert!(!outcome.version.is_empty());

        let missing = ConnectionConfig::sqlite(
            "id".into(),
            "x".into(),
            dir.path().join("nope").to_string_lossy().into_owned(),
        );
        assert!(test(&missing, None, None, dir.path()).await.is_err());
        let invalid = ConnectionConfig::sqlite("id".into(), "".into(), "f".into());
        assert!(matches!(
            test(&invalid, None, None, dir.path()).await,
            Err(AppError::Invalid(_))
        ));
    }

    #[tokio::test]
    async fn unprotected_remote_mysql_is_refused_until_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = ConnectionConfig::sqlite("id".into(), "m".into(), String::new());
        cfg.driver = Driver::Mysql;
        cfg.file = None;
        cfg.host = "192.0.2.1".into(); // TEST-NET, never answers
        cfg.port = 3306;
        cfg.user = "u".into();
        cfg.advanced.connect_timeout_secs = 1;

        let refused = test(&cfg, Some("pw"), None, dir.path())
            .await
            .err()
            .expect("refused")
            .to_string();
        assert!(refused.contains("not encrypted"), "{refused}");

        // Accepting the risk lets it try; it then fails on the network, not on the check.
        cfg.advanced.allow_insecure = true;
        let tried = test(&cfg, Some("pw"), None, dir.path())
            .await
            .err()
            .expect("no server")
            .to_string();
        assert!(!tried.contains("not encrypted"), "{tried}");
    }

    #[tokio::test]
    async fn a_server_connection_through_a_dead_tunnel_reports_the_tunnel_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = ConnectionConfig::sqlite("id".into(), "pg".into(), String::new());
        cfg.driver = Driver::Postgres;
        cfg.file = None;
        cfg.host = "db.internal".into();
        cfg.port = 5432;
        cfg.user = "u".into();
        cfg.ssh.enabled = true;
        cfg.ssh.host = "127.0.0.1".into();
        cfg.ssh.port = 1;
        cfg.ssh.user = "deploy".into();
        cfg.ssh.auth = crate::connection::config::SshAuth::Agent;
        cfg.advanced.connect_timeout_secs = 5;
        let err = test(&cfg, None, None, dir.path())
            .await
            .err()
            .expect("must fail")
            .to_string();
        assert!(err.starts_with("SSH tunnel: "), "{err}");
    }

    #[tokio::test]
    async fn a_console_session_keeps_its_connection_between_runs() {
        use crate::db::QueryRun;
        let dir = std::env::temp_dir().join(format!("rp-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.sqlite");
        std::fs::File::create(&file).unwrap();
        let db = Db::Sqlite(
            sqlite::open_file(&file, false, Duration::from_secs(5), false)
                .await
                .unwrap(),
        );
        let conns = Connections::default();
        let mut config =
            ConnectionConfig::sqlite("s".into(), "s".into(), file.to_string_lossy().into());
        config.advanced.read_only = false;
        conns
            .insert("s".into(), OpenConn::new(db.clone(), config))
            .await;

        let one = conns.session("s", "console-1").await.unwrap();
        let again = conns.session("s", "console-1").await.unwrap();
        assert!(
            Arc::ptr_eq(&one, &again),
            "the same console gets the same session"
        );
        let other = conns.session("s", "console-2").await.unwrap();
        assert!(!Arc::ptr_eq(&one, &other));

        // A temporary table exists only on the connection that made it.
        let ok = |r: QueryRun| matches!(r, QueryRun::Ok { .. });
        assert!(ok(one
            .lock()
            .await
            .run("CREATE TEMP TABLE scratch (x INTEGER)", 10)
            .await));
        assert!(
            ok(one
                .lock()
                .await
                .run("INSERT INTO scratch VALUES (1)", 10)
                .await),
            "next run, same connection"
        );
        assert!(
            !ok(other.lock().await.run("SELECT * FROM scratch", 10).await),
            "other console does not see it"
        );
        assert!(
            !ok(db.run("SELECT * FROM scratch", 10).await),
            "the pool does not see it"
        );

        // A transaction left open dies with the session and does not leak into the pool.
        assert!(ok(other
            .lock()
            .await
            .run("CREATE TABLE kept (x INTEGER)", 10)
            .await));
        assert!(ok(other.lock().await.run("BEGIN", 10).await));
        assert!(ok(other
            .lock()
            .await
            .run("INSERT INTO kept VALUES (1)", 10)
            .await));
        drop(other);
        conns.end_session("s", "console-2").await;
        let QueryRun::Ok { result } = db.run("SELECT count(*) FROM kept", 10).await else {
            panic!("count failed")
        };
        assert_eq!(result.rows[0][0].to_string().trim_matches('"'), "0");

        // Removing the connection drops its sessions (the pool waits for them to be returned).
        drop((one, again));
        conns.remove("s").await;
        assert!(conns.sessions.lock().await.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
