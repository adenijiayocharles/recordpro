//! Redis: browse keys and read values. Nothing here writes.
//!
//! A data source is one server. Its logical databases (`db0`, `db1`, ...) are
//! shown as schemas, and groups of keys that share a prefix (`session:*`) as
//! tables, so the explorer, SSH, SSL and the Keychain are the ones the SQL
//! drivers use. Keys are found with `SCAN`, never `KEYS`, so a large keyspace
//! does not stall the server.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use redis::aio::MultiplexedConnection;
use redis::{
    AsyncConnectionConfig, Client, ConnectionAddr, IntoConnectionInfo, RedisConnectionInfo,
    TlsCertificates,
};
use serde::{Deserialize, Serialize};

use crate::db::{ColumnInfo, Schema, SchemaInfo, TableInfo, TableKind};
use crate::connection::config::{ConnectionConfig, SslMode};
use crate::error::{AppError, AppResult};
use crate::connection::tunnel::expand_home;

/// Keys sampled per database to build the prefix groups in the explorer.
const GROUP_SAMPLE: usize = 5_000;
/// Rows of a hash, list, set or sorted set sent to the window at once.
pub const MAX_VALUE_ROWS: usize = 500;
/// Bytes of a string value sent to the window.
pub const MAX_STRING_BYTES: usize = 1024 * 1024;
/// Keys one scan request may return.
pub const MAX_SCAN_KEYS: usize = 1_000;
/// Databases a server can have; the default is 16.
const MAX_DB: i64 = 255;

#[derive(Clone)]
pub struct Redis {
    addr: ConnectionAddr,
    login: RedisConnectionInfo,
    certs: Option<TlsCertificates>,
    default_db: i64,
    timeout: Duration,
    query_timeout: Duration,
    read_only: bool,
    production: bool,
    /// One multiplexed connection per logical database, opened on first use.
    conns: Arc<tokio::sync::Mutex<HashMap<i64, MultiplexedConnection>>>,
}

fn failed(e: redis::RedisError) -> AppError {
    AppError::Invalid(format!("Redis: {e}"))
}

/// The logical database a data source starts on: the Database field, or 0.
pub fn parse_db(text: &str) -> AppResult<i64> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(0);
    }
    t.parse::<i64>()
        .ok()
        .filter(|n| (0..=MAX_DB).contains(n))
        .ok_or_else(|| {
            AppError::Invalid(format!(
                "For Redis the Database is a number from 0 to {MAX_DB}, such as 0"
            ))
        })
}

fn read_file(label: &str, path: &str) -> AppResult<Vec<u8>> {
    std::fs::read(expand_home(path))
        .map_err(|e| AppError::Invalid(format!("Cannot read the {label} file: {e}")))
}

fn tls(config: &ConnectionConfig) -> AppResult<Option<(bool, Option<TlsCertificates>)>> {
    let ssl = &config.ssl;
    if !ssl.enabled || ssl.mode == SslMode::Disable {
        return Ok(None);
    }
    let path = |p: &Option<String>| {
        p.as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
    };
    let ca = path(&ssl.ca_cert);
    let cert = path(&ssl.client_cert);
    let key = path(&ssl.client_key);
    let client_tls = match (cert, key) {
        (Some(c), Some(k)) => Some(redis::ClientTlsConfig {
            client_cert: read_file("client certificate", &c)?,
            client_key: read_file("client key", &k)?,
        }),
        (None, None) => None,
        _ => {
            return Err(AppError::Invalid(
                "Choose both a client certificate and a client key, or neither".into(),
            ));
        }
    };
    let root_cert = ca.map(|c| read_file("CA certificate", &c)).transpose()?;
    let certs = (client_tls.is_some() || root_cert.is_some()).then_some(TlsCertificates {
        client_tls,
        root_cert,
    });
    // "Require" asks for encryption without checking who is at the other end.
    Ok(Some((ssl.mode == SslMode::Require, certs)))
}

/// Connect and log in. The password goes in as a credential, never in a URL.
pub async fn connect(
    config: &ConnectionConfig,
    password: Option<&str>,
    tunnel_port: Option<u16>,
) -> AppResult<Redis> {
    let (host, port) = match tunnel_port {
        Some(p) => ("127.0.0.1".to_string(), p),
        None => (config.host.trim().to_string(), config.port),
    };
    let addr = match tls(config)? {
        Some((insecure, _)) => ConnectionAddr::TcpTls {
            host,
            port,
            insecure,
            tls_params: None,
        },
        None => ConnectionAddr::Tcp(host, port),
    };
    let certs = tls(config)?.and_then(|(_, c)| c);
    let mut login = RedisConnectionInfo::default();
    if !config.user.trim().is_empty() {
        login = login.set_username(config.user.trim());
    }
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        login = login.set_password(p);
    }
    let default_db = parse_db(&config.database)?;
    let r = Redis {
        addr,
        login,
        certs,
        default_db,
        timeout: Duration::from_secs(config.advanced.connect_timeout_secs.max(1)),
        query_timeout: Duration::from_secs(config.advanced.query_timeout_secs.max(1)),
        read_only: config.advanced.read_only,
        production: config.advanced.production,
        conns: Arc::default(),
    };
    // The client connects lazily; a PING makes a bad host or login fail now.
    r.ping().await?;
    Ok(r)
}

/// What Redis sends for a key's type, in the order the design lists them.
pub const KINDS: [&str; 5] = ["string", "hash", "list", "set", "zset"];

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct KeyEntry {
    pub name: String,
    pub kind: String,
    /// Milliseconds left, `-1` for no expiry.
    pub ttl_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanResult {
    pub keys: Vec<KeyEntry>,
    /// Where to continue; `"0"` once the whole keyspace has been visited.
    pub cursor: String,
    /// Keys in the whole database.
    pub db_size: u64,
    /// Keys whose names are not text and so are left out.
    pub skipped: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "shape", rename_all = "lowercase")]
pub enum RedisValue {
    Text {
        text: String,
        /// The bytes were not text; `text` is a lossy reading.
        binary: bool,
        truncated: bool,
    },
    Table {
        columns: [String; 2],
        rows: Vec<[String; 2]>,
        truncated: bool,
    },
    Note {
        note: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct KeyDetail {
    pub name: String,
    pub kind: String,
    pub ttl_ms: i64,
    /// Bytes the key uses, when the server will say.
    pub size: Option<u64>,
    pub encoding: Option<String>,
    /// Characters, fields, items or members, by type.
    pub length: u64,
    pub value: RedisValue,
}

fn lossy(bytes: &[u8]) -> (String, bool) {
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), false),
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), true),
    }
}

impl Redis {
    fn client(&self, db: i64) -> AppResult<Client> {
        let info = self
            .addr
            .clone()
            .into_connection_info()
            .map_err(failed)?
            .set_redis_settings(self.login.clone().set_db(db));
        match &self.certs {
            Some(c) => Client::build_with_tls(info, c.clone()).map_err(failed),
            None => Client::open(info).map_err(failed),
        }
    }

    async fn conn(&self, db: i64) -> AppResult<MultiplexedConnection> {
        if !(0..=MAX_DB).contains(&db) {
            return Err(AppError::Invalid("No such Redis database".into()));
        }
        let mut map = self.conns.lock().await;
        if let Some(c) = map.get(&db) {
            return Ok(c.clone());
        }
        let config = AsyncConnectionConfig::new()
            .set_connection_timeout(Some(self.timeout))
            .set_response_timeout(Some(self.timeout.max(Duration::from_secs(10))));
        let c = self
            .client(db)?
            .get_multiplexed_async_connection_with_config(&config)
            .await
            .map_err(failed)?;
        map.insert(db, c.clone());
        Ok(c)
    }

    pub async fn ping(&self) -> AppResult<()> {
        let mut c = self.conn(self.default_db).await?;
        redis::cmd("PING")
            .query_async::<String>(&mut c)
            .await
            .map(|_| ())
            .map_err(failed)
    }

    pub async fn close(&self) {
        self.conns.lock().await.clear();
    }

    async fn info(&self, section: &str) -> AppResult<String> {
        let mut c = self.conn(self.default_db).await?;
        redis::cmd("INFO")
            .arg(section)
            .query_async::<String>(&mut c)
            .await
            .map_err(failed)
    }

    pub async fn version(&self) -> AppResult<String> {
        let info = self.info("server").await?;
        Ok(info_field(&info, "redis_version")
            .or_else(|| info_field(&info, "valkey_version"))
            .unwrap_or_else(|| "unknown".into()))
    }

    /// `used_memory_human` for the status bar, when the login may read it.
    pub async fn used_memory(&self) -> Option<String> {
        info_field(&self.info("memory").await.ok()?, "used_memory_human")
    }

    /// Keys per logical database that has any, from `INFO keyspace`.
    async fn keyspace(&self) -> AppResult<BTreeMap<i64, u64>> {
        let info = self.info("keyspace").await?;
        let mut out = BTreeMap::new();
        for line in info.lines() {
            let Some(rest) = line.strip_prefix("db") else {
                continue;
            };
            let Some((n, fields)) = rest.split_once(':') else {
                continue;
            };
            let (Ok(n), Some(keys)) = (
                n.parse::<i64>(),
                fields.split(',').find_map(|f| f.strip_prefix("keys=")),
            ) else {
                continue;
            };
            out.insert(n, keys.parse().unwrap_or(0));
        }
        Ok(out)
    }

    pub async fn schema(&self) -> AppResult<Schema> {
        let version = self.version().await?;
        let mut sizes = self.keyspace().await?;
        sizes.entry(self.default_db).or_insert(0);
        let mut schemas = Vec::new();
        for (db, size) in sizes {
            let mut tables = Vec::new();
            if size > 0 {
                tables = self.groups(db).await.unwrap_or_default();
            }
            schemas.push(SchemaInfo {
                name: format!("db{db}"),
                tables,
            });
        }
        Ok(Schema {
            version,
            database: format!("db{}", self.default_db),
            schemas,
        })
    }

    /// Groups of keys that share the text before the first `:`, from a sample.
    async fn groups(&self, db: i64) -> AppResult<Vec<TableInfo>> {
        let mut c = self.conn(db).await?;
        let mut counts: BTreeMap<String, u64> = BTreeMap::new();
        let mut cursor = "0".to_string();
        let mut seen = 0usize;
        loop {
            let (next, keys): (String, Vec<Vec<u8>>) = redis::cmd("SCAN")
                .arg(&cursor)
                .arg("COUNT")
                .arg(1000)
                .query_async(&mut c)
                .await
                .map_err(failed)?;
            for k in &keys {
                let name = String::from_utf8_lossy(k);
                let group = match name.split_once(':') {
                    Some((p, _)) => format!("{p}:*"),
                    None => "(no prefix)".to_string(),
                };
                *counts.entry(group).or_default() += 1;
            }
            seen += keys.len();
            cursor = next;
            if cursor == "0" || seen >= GROUP_SAMPLE {
                break;
            }
        }
        Ok(counts
            .into_iter()
            .map(|(name, n)| TableInfo {
                name,
                kind: TableKind::Table,
                columns: Vec::<ColumnInfo>::new(),
                documents: Some(n),
            })
            .collect())
    }

    /// One batch of keys matching `pattern`, optionally of one type, from `cursor`.
    pub async fn scan(
        &self,
        db: i64,
        pattern: &str,
        kind: Option<&str>,
        cursor: &str,
        want: usize,
    ) -> AppResult<ScanResult> {
        if cursor.is_empty() || !cursor.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AppError::Invalid("That scan position is not valid".into()));
        }
        if let Some(k) = kind
            && !KINDS.contains(&k)
        {
            return Err(AppError::Invalid(format!("Unknown key type: {k}")));
        }
        let want = want.clamp(1, MAX_SCAN_KEYS);
        let pattern = if pattern.trim().is_empty() {
            "*"
        } else {
            pattern
        };
        let mut c = self.conn(db).await?;
        let mut cursor = cursor.to_string();
        let mut names: Vec<String> = Vec::new();
        let mut skipped = 0u32;
        // The TYPE option needs Redis 6; older servers are filtered afterwards.
        let mut server_filter = kind.is_some();
        // A scan that finds little still has to stop: bound the round trips.
        for _ in 0..200 {
            let mut cmd = redis::cmd("SCAN");
            cmd.arg(&cursor)
                .arg("MATCH")
                .arg(pattern)
                .arg("COUNT")
                .arg(500);
            if server_filter && let Some(k) = kind {
                cmd.arg("TYPE").arg(k);
            }
            let reply: Result<(String, Vec<Vec<u8>>), _> = cmd.query_async(&mut c).await;
            let (next, keys) = match reply {
                Ok(r) => r,
                Err(_) if server_filter => {
                    server_filter = false;
                    continue;
                }
                Err(e) => return Err(failed(e)),
            };
            for k in keys {
                match String::from_utf8(k) {
                    Ok(s) => names.push(s),
                    Err(_) => skipped += 1,
                }
            }
            cursor = next;
            if cursor == "0" || names.len() >= want {
                break;
            }
        }
        names.sort();
        names.dedup();
        names.truncate(want.max(1) * 2);

        let mut pipe = redis::pipe();
        for n in &names {
            pipe.cmd("TYPE").arg(n).cmd("PTTL").arg(n);
        }
        let replies: Vec<redis::Value> = if names.is_empty() {
            Vec::new()
        } else {
            pipe.query_async(&mut c).await.map_err(failed)?
        };
        let mut keys = Vec::new();
        for (n, pair) in names.into_iter().zip(replies.chunks(2)) {
            let k: String = redis::from_redis_value(pair[0].clone()).unwrap_or_default();
            let ttl: i64 = redis::from_redis_value(pair[1].clone()).unwrap_or(-1);
            if k == "none" {
                continue; // expired between the scan and now
            }
            if let Some(want_kind) = kind
                && k != want_kind
            {
                continue;
            }
            keys.push(KeyEntry {
                name: n,
                kind: k,
                ttl_ms: ttl.max(-1),
            });
        }
        let db_size: u64 = redis::cmd("DBSIZE")
            .query_async(&mut c)
            .await
            .map_err(failed)?;
        Ok(ScanResult {
            keys,
            cursor,
            db_size,
            skipped,
        })
    }

    /// A key's type, expiry, size and a bounded part of its value.
    pub async fn key(&self, db: i64, key: &str, offset: usize) -> AppResult<KeyDetail> {
        let mut c = self.conn(db).await?;
        let kind: String = redis::cmd("TYPE")
            .arg(key)
            .query_async(&mut c)
            .await
            .map_err(failed)?;
        if kind == "none" {
            return Err(AppError::Invalid(
                "That key no longer exists; it may have expired".into(),
            ));
        }
        let ttl: i64 = redis::cmd("PTTL")
            .arg(key)
            .query_async(&mut c)
            .await
            .unwrap_or(-1);
        // Both are optional: a login may not be allowed to ask.
        let size: Option<u64> = redis::cmd("MEMORY")
            .arg("USAGE")
            .arg(key)
            .query_async(&mut c)
            .await
            .ok();
        let encoding: Option<String> = redis::cmd("OBJECT")
            .arg("ENCODING")
            .arg(key)
            .query_async(&mut c)
            .await
            .ok();
        let end = offset + MAX_VALUE_ROWS - 1;
        let (length, value) = match kind.as_str() {
            "string" => {
                let len: u64 = redis::cmd("STRLEN")
                    .arg(key)
                    .query_async(&mut c)
                    .await
                    .map_err(failed)?;
                let bytes: Vec<u8> = redis::cmd("GETRANGE")
                    .arg(key)
                    .arg(0)
                    .arg(MAX_STRING_BYTES - 1)
                    .query_async(&mut c)
                    .await
                    .map_err(failed)?;
                let (text, binary) = lossy(&bytes);
                (
                    len,
                    RedisValue::Text {
                        text,
                        binary,
                        truncated: len as usize > MAX_STRING_BYTES,
                    },
                )
            }
            "hash" => {
                let len: u64 = redis::cmd("HLEN")
                    .arg(key)
                    .query_async(&mut c)
                    .await
                    .map_err(failed)?;
                let rows = scan_pairs(&mut c, "HSCAN", key).await?;
                let truncated = len as usize > rows.len();
                (
                    len,
                    RedisValue::Table {
                        columns: ["Field".into(), "Value".into()],
                        rows,
                        truncated,
                    },
                )
            }
            "list" => {
                let len: u64 = redis::cmd("LLEN")
                    .arg(key)
                    .query_async(&mut c)
                    .await
                    .map_err(failed)?;
                let items: Vec<Vec<u8>> = redis::cmd("LRANGE")
                    .arg(key)
                    .arg(offset)
                    .arg(end)
                    .query_async(&mut c)
                    .await
                    .map_err(failed)?;
                let rows = items
                    .iter()
                    .enumerate()
                    .map(|(i, v)| [(offset + i).to_string(), lossy(v).0])
                    .collect();
                (
                    len,
                    RedisValue::Table {
                        columns: ["Index".into(), "Value".into()],
                        rows,
                        truncated: len as usize > offset + items.len(),
                    },
                )
            }
            "set" => {
                let len: u64 = redis::cmd("SCARD")
                    .arg(key)
                    .query_async(&mut c)
                    .await
                    .map_err(failed)?;
                let members = scan_members(&mut c, key).await?;
                let truncated = len as usize > members.len();
                let rows = members
                    .into_iter()
                    .enumerate()
                    .map(|(i, m)| [(i + 1).to_string(), m])
                    .collect();
                (
                    len,
                    RedisValue::Table {
                        columns: ["#".into(), "Member".into()],
                        rows,
                        truncated,
                    },
                )
            }
            "zset" => {
                let len: u64 = redis::cmd("ZCARD")
                    .arg(key)
                    .query_async(&mut c)
                    .await
                    .map_err(failed)?;
                let flat: Vec<(Vec<u8>, String)> = redis::cmd("ZRANGE")
                    .arg(key)
                    .arg(offset)
                    .arg(end)
                    .arg("WITHSCORES")
                    .query_async(&mut c)
                    .await
                    .map_err(failed)?;
                let n = flat.len();
                let rows = flat.into_iter().map(|(m, s)| [lossy(&m).0, s]).collect();
                (
                    len,
                    RedisValue::Table {
                        columns: ["Member".into(), "Score".into()],
                        rows,
                        truncated: len as usize > offset + n,
                    },
                )
            }
            "stream" => {
                let len: u64 = redis::cmd("XLEN")
                    .arg(key)
                    .query_async(&mut c)
                    .await
                    .unwrap_or(0);
                (
                    len,
                    RedisValue::Note {
                        note: "Stream entries are not shown yet.".into(),
                    },
                )
            }
            other => (
                0,
                RedisValue::Note {
                    note: format!("Values of type “{other}” are not shown."),
                },
            ),
        };
        Ok(KeyDetail {
            name: key.to_string(),
            kind,
            ttl_ms: ttl.max(-1),
            size,
            encoding,
            length,
            value,
        })
    }
}

/// One change to a key's value. The key must already exist and be of the
/// matching type, so a typo cannot quietly create a new key.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RedisEdit {
    SetString { value: String },
    HashSet { field: String, value: String },
    HashDelete { field: String },
    ListSet { index: i64, value: String },
    ListPush { value: String },
    SetAdd { member: String },
    SetRemove { member: String },
    ZAdd { member: String, score: f64 },
    ZRemove { member: String },
}

impl RedisEdit {
    /// The type of key this change applies to.
    fn kind(&self) -> &'static str {
        match self {
            Self::SetString { .. } => "string",
            Self::HashSet { .. } | Self::HashDelete { .. } => "hash",
            Self::ListSet { .. } | Self::ListPush { .. } => "list",
            Self::SetAdd { .. } | Self::SetRemove { .. } => "set",
            Self::ZAdd { .. } | Self::ZRemove { .. } => "zset",
        }
    }

    /// The text this change writes, for the size limit.
    fn payload(&self) -> usize {
        match self {
            Self::SetString { value } | Self::ListPush { value } | Self::ListSet { value, .. } => {
                value.len()
            }
            Self::HashSet { field, value } => field.len() + value.len(),
            Self::HashDelete { field } => field.len(),
            Self::SetAdd { member }
            | Self::SetRemove { member }
            | Self::ZAdd { member, .. }
            | Self::ZRemove { member } => member.len(),
        }
    }
}

/// What the console printed for one line.
#[derive(Debug, Clone, Serialize)]
pub struct ConsoleReply {
    pub text: String,
    /// The command changes data, so the key list should be read again.
    pub changed: bool,
    /// Set instead of running: the command needs a yes first, and this says why.
    pub confirm: Option<String>,
}

/// The most reply text sent to the console.
const MAX_REPLY_BYTES: usize = 1024 * 1024;

impl Redis {
    fn writable(&self) -> AppResult<()> {
        if self.read_only {
            return Err(AppError::Invalid("This data source is read-only".into()));
        }
        Ok(())
    }

    /// Run a bounded command on one logical database.
    async fn run<T: redis::FromRedisValue>(&self, db: i64, cmd: &redis::Cmd) -> AppResult<T> {
        let mut c = self.conn(db).await?;
        match tokio::time::timeout(self.query_timeout, cmd.query_async::<T>(&mut c)).await {
            Ok(r) => r.map_err(failed),
            Err(_) => Err(AppError::Invalid(format!(
                "Redis did not answer within {} seconds",
                self.query_timeout.as_secs()
            ))),
        }
    }

    /// Change one entry of an existing key.
    pub async fn edit(&self, db: i64, key: &str, edit: &RedisEdit) -> AppResult<()> {
        self.writable()?;
        if edit.payload() > MAX_STRING_BYTES {
            return Err(AppError::Invalid("That value is larger than 1 MB".into()));
        }
        let kind: String = self.run(db, redis::cmd("TYPE").arg(key)).await?;
        if kind == "none" {
            return Err(AppError::Invalid(
                "That key no longer exists; it may have expired".into(),
            ));
        }
        if kind != edit.kind() {
            return Err(AppError::Invalid(format!(
                "That key is a {kind}, not a {}",
                edit.kind()
            )));
        }
        match edit {
            RedisEdit::SetString { value } => {
                // A value that is not text would be rewritten as text, changing its bytes.
                let len: u64 = self.run(db, redis::cmd("STRLEN").arg(key)).await?;
                if len as usize > MAX_STRING_BYTES {
                    return Err(AppError::Invalid(
                        "This value is larger than 1 MB, so it cannot be edited here".into(),
                    ));
                }
                let current: Vec<u8> = self.run(db, redis::cmd("GET").arg(key)).await?;
                if std::str::from_utf8(&current).is_err() {
                    return Err(AppError::Invalid(
                        "This value is not text, so editing it here would change its bytes".into(),
                    ));
                }
                let _: () = self
                    .run(db, redis::cmd("SET").arg(key).arg(value).arg("KEEPTTL"))
                    .await?;
            }
            RedisEdit::HashSet { field, value } => {
                let _: i64 = self
                    .run(db, redis::cmd("HSET").arg(key).arg(field).arg(value))
                    .await?;
            }
            RedisEdit::HashDelete { field } => {
                let n: i64 = self.run(db, redis::cmd("HDEL").arg(key).arg(field)).await?;
                if n == 0 {
                    return Err(AppError::Invalid("That field is already gone".into()));
                }
            }
            RedisEdit::ListSet { index, value } => {
                let _: () = self
                    .run(db, redis::cmd("LSET").arg(key).arg(*index).arg(value))
                    .await?;
            }
            RedisEdit::ListPush { value } => {
                let _: i64 = self
                    .run(db, redis::cmd("RPUSH").arg(key).arg(value))
                    .await?;
            }
            RedisEdit::SetAdd { member } => {
                let _: i64 = self
                    .run(db, redis::cmd("SADD").arg(key).arg(member))
                    .await?;
            }
            RedisEdit::SetRemove { member } => {
                let n: i64 = self
                    .run(db, redis::cmd("SREM").arg(key).arg(member))
                    .await?;
                if n == 0 {
                    return Err(AppError::Invalid("That member is already gone".into()));
                }
            }
            RedisEdit::ZAdd { member, score } => {
                if score.is_nan() {
                    return Err(AppError::Invalid("A score must be a number".into()));
                }
                let _: i64 = self
                    .run(db, redis::cmd("ZADD").arg(key).arg(*score).arg(member))
                    .await?;
            }
            RedisEdit::ZRemove { member } => {
                let n: i64 = self
                    .run(db, redis::cmd("ZREM").arg(key).arg(member))
                    .await?;
                if n == 0 {
                    return Err(AppError::Invalid("That member is already gone".into()));
                }
            }
        }
        Ok(())
    }

    /// Give a key another name. It never replaces a key that already has that name.
    pub async fn rename(&self, db: i64, key: &str, new_name: &str) -> AppResult<()> {
        self.writable()?;
        if new_name.is_empty() {
            return Err(AppError::Invalid("Enter a new name".into()));
        }
        if new_name == key {
            return Ok(());
        }
        let done: i64 = self
            .run(db, redis::cmd("RENAMENX").arg(key).arg(new_name))
            .await?;
        if done == 0 {
            return Err(AppError::Invalid(format!(
                "A key named “{new_name}” already exists"
            )));
        }
        Ok(())
    }

    pub async fn delete(&self, db: i64, key: &str) -> AppResult<()> {
        self.writable()?;
        let n: i64 = self.run(db, redis::cmd("DEL").arg(key)).await?;
        if n == 0 {
            return Err(AppError::Invalid("That key is already gone".into()));
        }
        Ok(())
    }

    /// Expire a key in `seconds`, or make it permanent with `None`.
    pub async fn set_ttl(&self, db: i64, key: &str, seconds: Option<u64>) -> AppResult<()> {
        self.writable()?;
        let done: i64 = match seconds {
            None => self.run(db, redis::cmd("PERSIST").arg(key)).await?,
            // 0 would delete the key at once; Delete is the way to do that.
            Some(0) => {
                return Err(AppError::Invalid(
                    "Enter a number of seconds above 0, or leave it empty for no expiry".into(),
                ));
            }
            Some(s) if s > 315_360_000 => {
                return Err(AppError::Invalid("That is more than ten years".into()));
            }
            Some(s) => self.run(db, redis::cmd("EXPIRE").arg(key).arg(s)).await?,
        };
        if done == 0 && seconds.is_some() {
            return Err(AppError::Invalid("That key no longer exists".into()));
        }
        Ok(())
    }

    /// Run one typed line like `redis-cli` would, on one logical database.
    pub async fn command(&self, db: i64, line: &str, confirmed: bool) -> AppResult<ConsoleReply> {
        use crate::db::redis_console::{Class, classify, format_value, split_args};
        let args = split_args(line).map_err(AppError::Invalid)?;
        let class = classify(&args);
        let ask = |text: String| ConsoleReply {
            text: String::new(),
            changed: false,
            confirm: Some(text),
        };
        match &class {
            Class::Blocked(why) => return Err(AppError::Invalid((*why).to_string())),
            Class::Read => {}
            Class::Write | Class::Destructive(_) => {
                self.writable()?;
                if let Class::Destructive(why) = class
                    && !confirmed
                {
                    return Ok(ask(why.to_string()));
                }
                if self.production && !confirmed {
                    return Ok(ask(
                        "This data source is marked as production, and this command changes data"
                            .to_string(),
                    ));
                }
            }
        }
        let mut cmd = redis::cmd(&String::from_utf8_lossy(&args[0]));
        for a in &args[1..] {
            cmd.arg(a.as_slice());
        }
        let value: redis::Value = self.run(db, &cmd).await?;
        let mut text = format_value(&value);
        if text.len() > MAX_REPLY_BYTES {
            let mut cut = MAX_REPLY_BYTES;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            text.push_str("\n… (the reply was cut at 1 MB)");
        }
        Ok(ConsoleReply {
            text,
            changed: class != Class::Read,
            confirm: None,
        })
    }
}

/// `field:value` out of an `INFO` reply.
fn info_field(info: &str, name: &str) -> Option<String> {
    info.lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
        .map(|v| v.trim().to_string())
}

/// Up to `MAX_VALUE_ROWS` field/value pairs of a hash.
async fn scan_pairs(
    c: &mut MultiplexedConnection,
    cmd: &str,
    key: &str,
) -> AppResult<Vec<[String; 2]>> {
    let mut rows: Vec<[String; 2]> = Vec::new();
    let mut cursor = "0".to_string();
    loop {
        let (next, flat): (String, Vec<Vec<u8>>) = redis::cmd(cmd)
            .arg(key)
            .arg(&cursor)
            .arg("COUNT")
            .arg(200)
            .query_async(c)
            .await
            .map_err(failed)?;
        for pair in flat.chunks(2) {
            if let [f, v] = pair {
                rows.push([lossy(f).0, lossy(v).0]);
            }
        }
        cursor = next;
        if cursor == "0" || rows.len() >= MAX_VALUE_ROWS {
            break;
        }
    }
    rows.truncate(MAX_VALUE_ROWS);
    Ok(rows)
}

/// Up to `MAX_VALUE_ROWS` members of a set.
async fn scan_members(c: &mut MultiplexedConnection, key: &str) -> AppResult<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let mut cursor = "0".to_string();
    loop {
        let (next, members): (String, Vec<Vec<u8>>) = redis::cmd("SSCAN")
            .arg(key)
            .arg(&cursor)
            .arg("COUNT")
            .arg(200)
            .query_async(c)
            .await
            .map_err(failed)?;
        out.extend(members.iter().map(|m| lossy(m).0));
        cursor = next;
        if cursor == "0" || out.len() >= MAX_VALUE_ROWS {
            break;
        }
    }
    out.truncate(MAX_VALUE_ROWS);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_numbers() {
        assert_eq!(parse_db("").unwrap(), 0);
        assert_eq!(parse_db(" 3 ").unwrap(), 3);
        assert!(parse_db("-1").is_err());
        assert!(parse_db("256").is_err());
        assert!(parse_db("cache").is_err());
    }

    #[test]
    fn info_fields_are_read_by_name() {
        let info = "# Server\r\nredis_version:7.2.4\r\nredis_mode:standalone\r\n";
        assert_eq!(info_field(info, "redis_version").as_deref(), Some("7.2.4"));
        assert_eq!(info_field(info, "redis"), None);
        assert_eq!(info_field(info, "missing"), None);
    }

    #[test]
    fn binary_values_are_flagged() {
        assert_eq!(lossy(b"hi"), ("hi".to_string(), false));
        let (text, binary) = lossy(&[0xff, b'a']);
        assert!(binary);
        assert!(text.contains('a'));
    }

    // The tests below need a real server. Set RECORDPRO_TEST_REDIS_HOST (and
    // optionally _PORT, _PASSWORD); without it they pass trivially. They use
    // database 9 and empty it first, so point them at a scratch server.

    fn live_config() -> Option<ConnectionConfig> {
        let host = std::env::var("RECORDPRO_TEST_REDIS_HOST").ok()?;
        let mut c = ConnectionConfig::sqlite("t".into(), "t".into(), String::new());
        c.driver = crate::connection::config::Driver::Redis;
        c.file = None;
        c.host = host;
        c.port = std::env::var("RECORDPRO_TEST_REDIS_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(6379);
        c.database = "9".into();
        Some(c)
    }

    fn password() -> Option<String> {
        std::env::var("RECORDPRO_TEST_REDIS_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
    }

    async fn live() -> Option<Redis> {
        let cfg = live_config()?;
        let r = connect(&cfg, password().as_deref(), None).await.unwrap();
        let mut c = r.conn(9).await.unwrap();
        let _: () = redis::cmd("FLUSHDB").query_async(&mut c).await.unwrap();
        let cmds: [&[&str]; 8] = [
            &["SET", "cache:a", "{\"id\": 1}"],
            &["SET", "cache:b", "two"],
            &["SET", "rate:1", "17", "EX", "100"],
            &["HSET", "session:u1", "user_id", "1042", "plan", "pro"],
            &["RPUSH", "queue:emails", "a", "b", "c"],
            &["SADD", "users:online", "u1", "u2"],
            &["ZADD", "leaderboard:w", "10", "u1", "20", "u2"],
            &["SET", "plain", "x"],
        ];
        for cmd in cmds {
            let mut q = redis::cmd(cmd[0]);
            for a in &cmd[1..] {
                q.arg(*a);
            }
            let _: () = q.query_async(&mut c).await.unwrap();
        }
        Some(r)
    }

    #[tokio::test]
    async fn live_schema_groups_keys_by_prefix() {
        let Some(r) = live().await else { return };
        let schema = r.schema().await.unwrap();
        assert_eq!(schema.database, "db9");
        let db9 = schema.schemas.iter().find(|s| s.name == "db9").unwrap();
        let cache = db9.tables.iter().find(|t| t.name == "cache:*").unwrap();
        assert_eq!(cache.documents, Some(2));
        assert!(db9.tables.iter().any(|t| t.name == "(no prefix)"));
        assert!(!r.version().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn live_scan_filters_by_pattern_and_type() {
        let Some(r) = live().await else { return };
        let all = r.scan(9, "*", None, "0", 100).await.unwrap();
        assert_eq!(all.keys.len(), 8);
        assert_eq!(all.db_size, 8);
        assert_eq!(all.cursor, "0");
        let cache = r.scan(9, "cache:*", None, "0", 100).await.unwrap();
        assert_eq!(
            cache
                .keys
                .iter()
                .map(|k| k.name.as_str())
                .collect::<Vec<_>>(),
            ["cache:a", "cache:b"]
        );
        let hashes = r.scan(9, "*", Some("hash"), "0", 100).await.unwrap();
        assert_eq!(hashes.keys.len(), 1);
        assert_eq!(hashes.keys[0].kind, "hash");
        let rate = r.scan(9, "rate:*", None, "0", 100).await.unwrap();
        assert!(rate.keys[0].ttl_ms > 0 && rate.keys[0].ttl_ms <= 100_000);
        assert_eq!(cache.keys[0].ttl_ms, -1);
        assert!(r.scan(9, "*", Some("bogus"), "0", 100).await.is_err());
        assert!(r.scan(9, "*", None, "abc", 100).await.is_err());
    }

    #[tokio::test]
    async fn live_key_values_by_type() {
        let Some(r) = live().await else { return };
        let s = r.key(9, "cache:a", 0).await.unwrap();
        assert_eq!(s.kind, "string");
        assert_eq!(s.length, 9);
        assert!(
            matches!(&s.value, RedisValue::Text { text, binary: false, .. } if text == "{\"id\": 1}")
        );
        let h = r.key(9, "session:u1", 0).await.unwrap();
        assert_eq!(h.length, 2);
        assert!(matches!(&h.value, RedisValue::Table { rows, .. } if rows.len() == 2));
        let l = r.key(9, "queue:emails", 1).await.unwrap();
        assert!(
            matches!(&l.value, RedisValue::Table { rows, .. } if rows[0] == ["1".to_string(), "b".to_string()] && rows.len() == 2)
        );
        let z = r.key(9, "leaderboard:w", 0).await.unwrap();
        assert!(
            matches!(&z.value, RedisValue::Table { rows, .. } if rows[0][0] == "u1" && rows[1][1] == "20")
        );
        let set = r.key(9, "users:online", 0).await.unwrap();
        assert_eq!(set.length, 2);
        assert!(r.key(9, "no-such-key", 0).await.is_err());
    }

    #[tokio::test]
    async fn live_wrong_password_fails_and_pattern_is_not_a_command() {
        let Some(mut cfg) = live_config() else { return };
        cfg.user = "nobody".into();
        assert!(connect(&cfg, Some("wrong"), None).await.is_err());
        // A key pattern is only ever an argument to MATCH.
        let Some(r) = live().await else { return };
        let odd = r.scan(9, "*\r\nFLUSHALL\r\n", None, "0", 10).await.unwrap();
        assert!(odd.keys.is_empty());
        assert_eq!(r.scan(9, "*", None, "0", 100).await.unwrap().keys.len(), 8);
    }

    #[tokio::test]
    async fn live_edits_change_one_entry_and_check_the_type() {
        let Some(r) = live().await else { return };
        r.edit(
            9,
            "cache:b",
            &RedisEdit::SetString {
                value: "three".into(),
            },
        )
        .await
        .unwrap();
        let v = r.key(9, "cache:b", 0).await.unwrap();
        assert!(matches!(&v.value, RedisValue::Text { text, .. } if text == "three"));
        // Editing a string keeps its expiry.
        r.edit(9, "rate:1", &RedisEdit::SetString { value: "18".into() })
            .await
            .unwrap();
        assert!(r.key(9, "rate:1", 0).await.unwrap().ttl_ms > 0);
        r.edit(
            9,
            "session:u1",
            &RedisEdit::HashSet {
                field: "plan".into(),
                value: "free".into(),
            },
        )
        .await
        .unwrap();
        r.edit(
            9,
            "session:u1",
            &RedisEdit::HashDelete {
                field: "user_id".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(r.key(9, "session:u1", 0).await.unwrap().length, 1);
        r.edit(
            9,
            "queue:emails",
            &RedisEdit::ListSet {
                index: 0,
                value: "z".into(),
            },
        )
        .await
        .unwrap();
        r.edit(
            9,
            "queue:emails",
            &RedisEdit::ListPush { value: "d".into() },
        )
        .await
        .unwrap();
        assert_eq!(r.key(9, "queue:emails", 0).await.unwrap().length, 4);
        r.edit(
            9,
            "users:online",
            &RedisEdit::SetAdd {
                member: "u3".into(),
            },
        )
        .await
        .unwrap();
        r.edit(
            9,
            "users:online",
            &RedisEdit::SetRemove {
                member: "u1".into(),
            },
        )
        .await
        .unwrap();
        r.edit(
            9,
            "leaderboard:w",
            &RedisEdit::ZAdd {
                member: "u1".into(),
                score: 99.5,
            },
        )
        .await
        .unwrap();
        r.edit(
            9,
            "leaderboard:w",
            &RedisEdit::ZRemove {
                member: "u2".into(),
            },
        )
        .await
        .unwrap();
        // The wrong type, a missing key, a missing entry and a bad score are refused.
        assert!(
            r.edit(
                9,
                "cache:a",
                &RedisEdit::HashSet {
                    field: "a".into(),
                    value: "b".into()
                }
            )
            .await
            .is_err()
        );
        assert!(
            r.edit(9, "nope", &RedisEdit::SetString { value: "x".into() })
                .await
                .is_err()
        );
        assert!(
            r.edit(
                9,
                "users:online",
                &RedisEdit::SetRemove {
                    member: "ghost".into()
                }
            )
            .await
            .is_err()
        );
        assert!(
            r.edit(
                9,
                "leaderboard:w",
                &RedisEdit::ZAdd {
                    member: "u".into(),
                    score: f64::NAN
                }
            )
            .await
            .is_err()
        );
        assert!(
            r.key(9, "nope", 0).await.is_err(),
            "a refused edit must not create the key"
        );
    }

    #[tokio::test]
    async fn live_binary_strings_are_not_edited() {
        let Some(r) = live().await else { return };
        let mut c = r.conn(9).await.unwrap();
        let _: () = redis::cmd("SET")
            .arg("bin")
            .arg(&[0xffu8, 0xfe][..])
            .query_async(&mut c)
            .await
            .unwrap();
        assert!(
            r.edit(9, "bin", &RedisEdit::SetString { value: "x".into() })
                .await
                .is_err()
        );
        let still: Vec<u8> = redis::cmd("GET")
            .arg("bin")
            .query_async(&mut c)
            .await
            .unwrap();
        assert_eq!(still, [0xff, 0xfe]);
    }

    #[tokio::test]
    async fn live_rename_delete_and_ttl() {
        let Some(r) = live().await else { return };
        r.rename(9, "cache:a", "cache:renamed").await.unwrap();
        assert!(r.key(9, "cache:a", 0).await.is_err());
        // It never overwrites a key that exists.
        assert!(r.rename(9, "cache:b", "cache:renamed").await.is_err());
        assert!(r.key(9, "cache:b", 0).await.is_ok());
        r.set_ttl(9, "cache:b", Some(60)).await.unwrap();
        let t = r.key(9, "cache:b", 0).await.unwrap().ttl_ms;
        assert!(t > 0 && t <= 60_000);
        r.set_ttl(9, "cache:b", None).await.unwrap();
        assert_eq!(r.key(9, "cache:b", 0).await.unwrap().ttl_ms, -1);
        assert!(r.set_ttl(9, "cache:b", Some(0)).await.is_err());
        r.delete(9, "cache:b").await.unwrap();
        assert!(r.delete(9, "cache:b").await.is_err());
    }

    #[tokio::test]
    async fn live_console_runs_reads_and_asks_before_destroying() {
        let Some(r) = live().await else { return };
        let get = r.command(9, "GET cache:b", false).await.unwrap();
        assert_eq!(get.text, "\"two\"");
        assert!(!get.changed);
        let hg = r.command(9, "HGETALL session:u1", false).await.unwrap();
        assert!(hg.text.starts_with("1) \"user_id\""), "{}", hg.text);
        let set = r.command(9, "SET cache:c \"a b\"", false).await.unwrap();
        assert_eq!((set.text.as_str(), set.changed), ("OK", true));
        // DEL asks first and does nothing until confirmed.
        let ask = r.command(9, "DEL cache:c", false).await.unwrap();
        assert!(ask.confirm.is_some());
        assert!(r.key(9, "cache:c", 0).await.is_ok());
        let done = r.command(9, "DEL cache:c", true).await.unwrap();
        assert_eq!(done.text, "(integer) 1");
        assert!(r.key(9, "cache:c", 0).await.is_err());
        // Commands that would change the connection or hang are refused.
        for bad in [
            "SELECT 1",
            "MULTI",
            "BLPOP q 1",
            "SUBSCRIBE c",
            "EVAL \"return 1\" 0",
        ] {
            assert!(r.command(9, bad, true).await.is_err(), "{bad}");
        }
        assert!(r.command(9, "GET \"open", false).await.is_err());
        let err = r
            .command(9, "HGET cache:b f", false)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("WRONGTYPE"), "{err}");
    }

    #[tokio::test]
    async fn live_production_asks_before_any_change_but_not_before_reads() {
        let Some(mut cfg) = live_config() else {
            return;
        };
        live().await;
        cfg.advanced.production = true;
        let r = connect(&cfg, password().as_deref(), None).await.unwrap();
        let ask = r.command(9, "SET prod:k v", false).await.unwrap();
        assert!(ask.confirm.is_some() && !ask.changed);
        assert_eq!(
            r.command(9, "GET prod:k", false).await.unwrap().text,
            "(nil)"
        );
        let done = r.command(9, "SET prod:k v", true).await.unwrap();
        assert!(done.confirm.is_none() && done.changed);
        let read = r.command(9, "GET prod:k", false).await.unwrap();
        assert!(read.confirm.is_none());
        r.command(9, "DEL prod:k", true).await.unwrap();
    }

    #[tokio::test]
    async fn live_read_only_refuses_every_change() {
        let Some(mut cfg) = live_config() else { return };
        live().await;
        cfg.advanced.read_only = true;
        let r = connect(&cfg, password().as_deref(), None).await.unwrap();
        assert!(r.command(9, "GET cache:b", false).await.is_ok());
        for w in [
            "SET cache:b x",
            "DEL cache:b",
            "EXPIRE cache:b 5",
            "FLUSHDB",
            "SOMENEWCOMMAND",
        ] {
            assert!(r.command(9, w, true).await.is_err(), "{w}");
        }
        assert!(
            r.edit(9, "cache:b", &RedisEdit::SetString { value: "x".into() })
                .await
                .is_err()
        );
        assert!(r.rename(9, "cache:b", "z").await.is_err());
        assert!(r.delete(9, "cache:b").await.is_err());
        assert!(r.set_ttl(9, "cache:b", Some(5)).await.is_err());
        assert!(r.key(9, "cache:b", 0).await.is_ok());
    }
}
