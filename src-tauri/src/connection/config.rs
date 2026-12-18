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
            reconnect: true,
            keep_alive: false,
            on_connect: String::new(),
            allow_insecure: false,
            auth_source: String::new(),
            record_history: true,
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
mod tests {
    use super::*;

    #[test]
    fn validate_refuses_a_destructive_startup_script() {
        let mut c = pg();
        c.advanced.on_connect = "DELETE FROM sessions".into();
        let e = c.validate().unwrap_err();
        assert!(e.contains("DELETE"), "{e}");
        c.advanced.on_connect = "SET search_path TO app".into();
        assert_eq!(c.validate(), Ok(()));
    }

    fn pg() -> ConnectionConfig {
        ConnectionConfig {
            id: "a".into(),
            name: "prod".into(),
            driver: Driver::Postgres,
            file: None,
            host: "db.example.com".into(),
            port: 5432,
            database: "analytics".into(),
            user: "analyst".into(),
            ssl: SslConfig::default(),
            ssh: SshConfig::default(),
            advanced: AdvancedConfig::default(),
        }
    }

    #[test]
    fn a_complete_server_config_is_valid() {
        assert_eq!(pg().validate(), Ok(()));
    }

    #[test]
    fn missing_fields_are_reported_in_plain_words() {
        let mut c = pg();
        c.host = " ".into();
        assert_eq!(c.validate(), Err("Enter a host".into()));
        let mut c = pg();
        c.name.clear();
        assert!(c.validate().unwrap_err().contains("name"));
        let c = ConnectionConfig::sqlite("b".into(), "local".into(), "".into());
        assert_eq!(c.validate(), Err("Choose a database file".into()));
    }

    #[test]
    fn secrets_never_print_their_values() {
        let s = Secrets {
            password: Some("hunter2".to_string().into()),
            ssh_secret: Some("correct horse".to_string().into()),
        };
        let shown = format!("{s:?}");
        assert!(
            !shown.contains("hunter2") && !shown.contains("horse"),
            "{shown}"
        );
        assert!(shown.contains("***"));
    }

    #[test]
    fn fetch_size_is_bounded() {
        let mut c = pg();
        for (n, ok) in [(0, false), (1, true), (10_000, true), (10_001, false)] {
            c.advanced.fetch_size = n;
            assert_eq!(c.validate().is_ok(), ok, "{n}");
        }
    }

    #[test]
    fn ssh_values_that_ssh_would_read_as_options_are_refused() {
        for bad_user in ["-oProxyCommand=touch /tmp/x", "-v", "a b", "a\nb", "a@b"] {
            let mut c = pg();
            c.ssh.enabled = true;
            c.ssh.host = "bastion".into();
            c.ssh.user = bad_user.into();
            c.ssh.auth = SshAuth::Agent;
            assert!(c.validate().is_err(), "user {bad_user:?} was accepted");
        }
        for bad_host in ["-oProxyCommand=x", "host name", "h;ls", "-J", "a/b"] {
            let mut c = pg();
            c.ssh.enabled = true;
            c.ssh.host = bad_host.into();
            c.ssh.user = "deploy".into();
            c.ssh.auth = SshAuth::Agent;
            assert!(c.validate().is_err(), "host {bad_host:?} was accepted");
        }
        // The database host lands in the -L forward.
        let mut c = pg();
        c.ssh.enabled = true;
        c.ssh.host = "bastion".into();
        c.ssh.user = "deploy".into();
        c.ssh.auth = SshAuth::Agent;
        c.host = "db host".into();
        assert!(c.validate().is_err());
        c.host = "db/x".into();
        assert!(c.validate().is_err());
        c.host = "db.internal".into();
        assert_eq!(c.validate(), Ok(()));
    }

    #[test]
    fn ssh_needs_a_bastion_and_a_key_when_using_key_auth() {
        let mut c = pg();
        c.ssh.enabled = true;
        assert!(c.validate().unwrap_err().contains("bastion"));
        c.ssh.host = "bastion".into();
        c.ssh.user = "deploy".into();
        assert!(c.validate().unwrap_err().contains("key"));
        c.ssh.auth = SshAuth::Agent;
        assert_eq!(c.validate(), Ok(()));
    }

    #[test]
    fn time_zone_names_cannot_smuggle_sql() {
        assert!(valid_time_zone("Europe/London"));
        assert!(valid_time_zone("UTC"));
        assert!(valid_time_zone("Etc/GMT+5"));
        assert!(!valid_time_zone("UTC'; DROP TABLE x; --"));
        assert!(!valid_time_zone(""));
        let mut c = pg();
        c.advanced.time_zone = Some("a b".into());
        assert!(c.validate().is_err());
    }

    #[test]
    fn missing_json_fields_fall_back_to_defaults() {
        let c: ConnectionConfig = serde_json::from_str(
            r#"{"id":"x","name":"n","driver":"postgres","host":"h","port":1,"user":"u"}"#,
        )
        .unwrap();
        assert_eq!(c.advanced, AdvancedConfig::default());
        assert_eq!(c.ssh.port, 22);
        assert!(!c.ssl.enabled);
    }

    #[test]
    fn config_survives_a_json_round_trip() {
        let mut c = pg();
        c.ssl = SslConfig {
            enabled: true,
            mode: SslMode::VerifyCa,
            ca_cert: Some("/c.pem".into()),
            ..Default::default()
        };
        let back: ConnectionConfig =
            serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
        assert!(serde_json::to_string(&c).unwrap().contains("\"verify-ca\""));
    }

    fn mysql(host: &str) -> ConnectionConfig {
        let mut c = ConnectionConfig::sqlite("i".into(), "n".into(), String::new());
        c.driver = Driver::Mysql;
        c.file = None;
        c.host = host.into();
        c.port = 3306;
        c
    }

    #[test]
    fn local_hosts_are_recognised() {
        for h in [
            "localhost",
            "LOCALHOST",
            "127.0.0.1",
            "127.9.9.9",
            "::1",
            "[::1]",
            " localhost ",
        ] {
            assert!(is_local_host(h), "{h}");
        }
        for h in [
            "db.internal",
            "10.0.0.5",
            "192.168.1.2",
            "127.0.0.1.evil.com",
            "localhost.evil.com",
            "",
        ] {
            assert!(!is_local_host(h), "{h}");
        }
    }

    #[test]
    fn only_unprotected_remote_servers_are_flagged() {
        assert!(mysql("db.internal").is_unprotected_remote());
        assert!(!mysql("localhost").is_unprotected_remote());

        let mut c = mysql("db.internal");
        c.ssh.enabled = true;
        assert!(!c.is_unprotected_remote(), "an SSH tunnel protects it");

        let mut c = mysql("db.internal");
        c.ssl.enabled = true;
        c.ssl.mode = SslMode::Require;
        assert!(!c.is_unprotected_remote());
        c.ssl.mode = SslMode::Prefer;
        assert!(c.is_unprotected_remote(), "prefer can be downgraded");
        c.ssl.mode = SslMode::Disable;
        assert!(c.is_unprotected_remote());
        c.ssl.enabled = false;
        c.ssl.mode = SslMode::VerifyFull;
        assert!(
            c.is_unprotected_remote(),
            "mode is ignored while SSL is unchecked"
        );

        // Every network driver is covered, not only MySQL.
        for driver in [Driver::Postgres, Driver::Mongodb] {
            let mut c = mysql("db.internal");
            c.driver = driver;
            assert!(c.is_unprotected_remote(), "{driver:?}");
            c.host = "localhost".into();
            assert!(!c.is_unprotected_remote(), "{driver:?} on this machine");
            c.host = "db.internal".into();
            c.ssl.enabled = true;
            c.ssl.mode = SslMode::VerifyFull;
            assert!(!c.is_unprotected_remote(), "{driver:?} with TLS");
        }
        let mut lite = mysql("db.internal");
        lite.driver = Driver::Sqlite;
        assert!(!lite.is_unprotected_remote(), "a file has no network");
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[test]
    fn startup_script_refuses_destructive_words() {
        for sql in [
            "DELETE FROM t",
            "delete from t where a = 1",
            "SET x = 1; DROP TABLE t",
            "truncate t",
            "UPDATE t SET a = 1",
            "ALTER TABLE t ADD c int",
            "GRANT ALL ON t TO u",
            "/*! DROP TABLE t */",
        ] {
            assert!(destructive_startup_word(sql).is_some(), "{sql}");
        }
    }

    #[test]
    fn startup_script_allows_settings_and_quoted_text() {
        for sql in [
            "",
            "SET search_path TO app;",
            "SET application_name = 'update the drop';",
            "SELECT 1 -- delete later",
            "SET @x = \"drop\";",
            "SELECT updated_at FROM t",
        ] {
            assert_eq!(destructive_startup_word(sql), None, "{sql}");
        }
    }
}
