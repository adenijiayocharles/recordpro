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
    /// Test a pooled connection before using it, so a dropped one is replaced.
    pub reconnect: bool,
    /// Ping the server every 30 seconds so idle connections are not closed.
    pub keep_alive: bool,
    /// SQL run on every new connection.
    pub on_connect: String,
}

impl Default for AdvancedConfig {
    fn default() -> Self {
        Self {
            connect_timeout_secs: 10,
            query_timeout_secs: 300,
            fetch_size: 500,
            time_zone: None,
            read_only: false,
            reconnect: true,
            keep_alive: false,
            on_connect: String::new(),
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

    /// Reject settings that cannot work, with a message for the dialog.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Give the data source a name".into());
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
        }
        if self.ssh.enabled {
            if self.driver == Driver::Sqlite {
                return Err("SQLite files cannot use an SSH tunnel".into());
            }
            if self.ssh.host.trim().is_empty() {
                return Err("Enter the SSH bastion host".into());
            }
            if self.ssh.user.trim().is_empty() {
                return Err("Enter the SSH user".into());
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
        if self.advanced.fetch_size == 0 {
            return Err("Fetch size must be at least 1".into());
        }
        Ok(())
    }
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
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Secrets {
    pub password: Option<String>,
    pub ssh_secret: Option<String>,
}

/// Which secrets are stored, for the edit dialog. Never the values.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct SecretStatus {
    pub password: bool,
    pub ssh_secret: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
