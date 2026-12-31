//! What a saved data source looks like. Nothing in here is secret: passwords
//! and SSH passphrases live in the Keychain (see `secrets.rs`) and travel
//! separately as `Secrets`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Driver {
    Sqlite,
    Postgres,
    Mysql,
    Mongodb,
    Redis,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SslMode {
    Disable,
    Prefer,
    Require,
    VerifyCa,
    #[default]
    VerifyFull,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct SslConfig {
    pub enabled: bool,
    pub mode: SslMode,
    pub ca_cert: Option<String>,
    pub client_cert: Option<String>,
    pub client_key: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SshAuth {
    #[default]
    Key,
    Password,
    Agent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SshConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    pub key_file: Option<String>,
    pub keepalive_secs: u32,
}

impl Default for SshConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Key,
            key_file: None,
            keepalive_secs: 30,
        }
    }
}

/// What an AI assistant connected through `--mcp` may do with a data source.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AiAccess {
    /// Not even listed to the assistant.
    #[default]
    Off,
    /// The schema is read freely; each query waits for the user.
    Ask,
    /// Read-only queries run without asking.
    Allow,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AdvancedConfig {
    pub connect_timeout_secs: u64,
    pub query_timeout_secs: u64,
    /// Most rows the editor brings back for one statement.
    pub fetch_size: usize,
    /// IANA name such as `Europe/London`; `None` keeps the server default.
    pub time_zone: Option<String>,
    pub read_only: bool,
    /// A production data source: any statement that changes data or structure asks first.
    pub production: bool,
    /// The colour that marks this source in the window; blank for none.
    pub color: String,
    /// Test a pooled connection before using it, so a dropped one is replaced.
    pub reconnect: bool,
    /// Ping the server every 30 seconds so idle connections are not closed.
    pub keep_alive: bool,
    /// SQL run on every new connection.
    pub on_connect: String,
    /// The user accepts sending a MySQL password over an unencrypted, non-local
    /// connection. Off unless they tick the box in the Connect dialog.
    pub allow_insecure: bool,
    /// MongoDB database that holds the user; blank means `admin`.
    pub auth_source: String,
    /// Keep what is run on this data source in the query history.
    pub record_history: bool,
    pub ai_access: AiAccess,
}

impl Default for AdvancedConfig {
    fn default() -> Self {
        Self {
            connect_timeout_secs: 10,
            query_timeout_secs: 300,
            fetch_size: 500,
            time_zone: None,
            read_only: false,
            production: false,
            color: String::new(),
            reconnect: true,
            keep_alive: false,
            on_connect: String::new(),
            allow_insecure: false,
            auth_source: String::new(),
            record_history: true,
            ai_access: AiAccess::Off,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConnectionConfig {
    pub id: String,
    pub name: String,
    pub driver: Driver,
    /// SQLite database file.
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub ssl: SslConfig,
    #[serde(default)]
    pub ssh: SshConfig,
    #[serde(default)]
    pub advanced: AdvancedConfig,
}

impl ConnectionConfig {
    /// A SQLite file with default settings.
    pub fn sqlite(id: String, name: String, file: String) -> Self {
        Self {
            id,
            name,
            driver: Driver::Sqlite,
            file: Some(file),
            host: String::new(),
            port: 0,
            database: String::new(),
            user: String::new(),
            ssl: SslConfig::default(),
            ssh: SshConfig::default(),
            advanced: AdvancedConfig::default(),
        }
    }

    /// The AI access that applies, whatever the file says: only SQL databases
    /// have it, and a production source is never queried without asking.
    pub fn effective_ai_access(&self) -> AiAccess {
        match self.driver {
            Driver::Mongodb | Driver::Redis => AiAccess::Off,
            _ if self.advanced.production && self.advanced.ai_access == AiAccess::Allow => {
                AiAccess::Ask
            }
            _ => self.advanced.ai_access,
        }
    }

    /// A login that would cross a network with nothing protecting it: no SSH
    /// tunnel, TLS off (or only "prefer", which an attacker can strip), and a
    /// host that is not this machine. Everything then travels in the clear,
    /// data included. For MySQL it is worse: without TLS the server's RSA key
    /// for the password arrives over the same open connection, so it can be
    /// swapped.
    pub fn is_unprotected_remote(&self) -> bool {
        let tls = self.ssl.enabled && !matches!(self.ssl.mode, SslMode::Disable | SslMode::Prefer);
        self.driver != Driver::Sqlite && !self.ssh.enabled && !tls && !is_local_host(&self.host)
    }

    /// Reject settings that cannot work, with a message for the dialog.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Give the data source a name".into());
        }
        if let Some(word) = destructive_startup_word(&self.advanced.on_connect) {
            return Err(format!(
                "\"Session setup SQL\" runs every time a connection opens, so it cannot hold {word}. Use it for settings such as SET search_path."
            ));
        }
        match self.driver {
            Driver::Sqlite => {
                if self.file.as_deref().unwrap_or("").trim().is_empty() {
                    return Err("Choose a database file".into());
                }
            }
            Driver::Postgres | Driver::Mysql => {
                if self.host.trim().is_empty() {
                    return Err("Enter a host".into());
                }
                if self.port == 0 {
                    return Err("Enter a port".into());
                }
                if self.user.trim().is_empty() {
                    return Err("Enter a user".into());
                }
            }
            // A MongoDB or Redis server without access control takes no user.
            Driver::Mongodb | Driver::Redis => {
                if self.host.trim().is_empty() {
                    return Err("Enter a host".into());
                }
                if self.port == 0 {
                    return Err("Enter a port".into());
                }
            }
        }
        if self.ssh.enabled {
            if self.driver == Driver::Sqlite {
                return Err("SQLite files cannot use an SSH tunnel".into());
            }
            if self.ssh.host.trim().is_empty() {
                return Err("Enter the SSH bastion host".into());
            }
            if !valid_ssh_host(&self.ssh.host) {
                return Err(
                    "The SSH host can only hold letters, digits, dots, dashes and colons, and cannot start with a dash".into(),
                );
            }
            if self.ssh.user.trim().is_empty() {
                return Err("Enter the SSH user".into());
            }
            if !valid_ssh_user(&self.ssh.user) {
                return Err(
                    "The SSH user can only hold letters, digits, dots, dashes and underscores, and cannot start with a dash".into(),
                );
            }
            // The database host is written into the `-L` forward, so a space
            // or a slash in it would change what is forwarded.
            if self.driver != Driver::Sqlite && !valid_ssh_host(&self.host) {
                return Err(
                    "With an SSH tunnel the database host can only hold letters, digits, dots, dashes and colons".into(),
                );
            }
            if self.ssh.auth == SshAuth::Key
                && self.ssh.key_file.as_deref().unwrap_or("").trim().is_empty()
            {
                return Err("Choose the SSH private key file".into());
            }
        }
        if let Some(tz) = &self.advanced.time_zone
            && !valid_time_zone(tz)
        {
            return Err(format!("“{tz}” is not a valid time zone name"));
        }
        if !(1..=MAX_FETCH_SIZE).contains(&self.advanced.fetch_size) {
            return Err(format!("Fetch size must be between 1 and {MAX_FETCH_SIZE}"));
        }
        Ok(())
    }
}

/// The most rows one statement may bring back at a time.
pub const MAX_FETCH_SIZE: usize = 10_000;

/// Words that change or remove data or access. "Session setup SQL" runs on every
/// connection, so a statement with one of them would run again and again.
const DESTRUCTIVE_WORDS: &[&str] = &[
    "DELETE", "DROP", "TRUNCATE", "UPDATE", "ALTER", "RENAME", "GRANT", "REVOKE",
];

/// The first destructive word in a startup script, ignoring text inside
/// quotes and `--` / `#` comments, or `None`. It reads words, not grammar, so
/// an unquoted column called `update` is refused too. `/* */` comments are
/// read as code, because MySQL runs the inside of `/*! ... */`.
pub fn destructive_startup_word(sql: &str) -> Option<&'static str> {
    let mut clean = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        let skip_to: Option<char> = match c {
            '\'' | '"' | '`' => Some(c),
            '#' => Some('\n'),
            '-' if chars.peek() == Some(&'-') => Some('\n'),
            _ => None,
        };
        match skip_to {
            Some(end) => {
                for d in chars.by_ref() {
                    if d == end {
                        break;
                    }
                }
                clean.push(' ');
            }
            None => clean.push(c),
        }
    }
    clean
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .find_map(|w| {
            DESTRUCTIVE_WORDS
                .iter()
                .copied()
                .find(|d| w.eq_ignore_ascii_case(d))
        })
}

/// A host name or address that is safe to hand to `ssh`: it cannot start with a
/// dash (which `ssh` would read as an option) and holds no spaces or control
/// characters.
pub fn valid_ssh_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

/// A login name that is safe to hand to `ssh` (same reasons as the host).
pub fn valid_ssh_user(user: &str) -> bool {
    !user.is_empty()
        && user.len() <= 128
        && !user.starts_with('-')
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Time zone names go into `SET` statements, so only plain names are allowed.
pub fn valid_time_zone(tz: &str) -> bool {
    !tz.is_empty()
        && tz.len() <= 64
        && tz
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '+' | '-' | ':'))
}

/// Secrets that go to the Keychain. `None` means "leave what is stored alone";
/// an empty string means "remove it".
#[derive(Clone, Default, Deserialize)]
pub struct Secrets {
    pub password: Option<crate::storage::secrets::Secret>,
    pub ssh_secret: Option<crate::storage::secrets::Secret>,
}

/// Prints whether a secret is present, never what it is, so a stray `{:?}`
/// cannot put a password in a log or an error.
impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = |s: &Option<crate::storage::secrets::Secret>| match s {
            None => "unchanged",
            Some(v) if v.is_empty() => "remove",
            Some(_) => "***",
        };
        f.debug_struct("Secrets")
            .field("password", &shown(&self.password))
            .field("ssh_secret", &shown(&self.ssh_secret))
            .finish()
    }
}

/// Which secrets are stored, for the edit dialog. Never the values.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct SecretStatus {
    pub password: bool,
    pub ssh_secret: bool,
}

/// `localhost`, any 127.x.x.x address, or `::1`.
pub fn is_local_host(host: &str) -> bool {
    let h = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    h == "localhost"
        || h == "::1"
        || h.parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
#[path = "../../tests/unit/connection/config.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/connection/config_startup.rs"]
mod startup_tests;
