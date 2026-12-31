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
    let back: ConnectionConfig = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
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

#[test]
fn a_data_source_saved_without_a_colour_has_none_and_one_picked_is_kept() {
    let old: AdvancedConfig = serde_json::from_str(r#"{"production":true}"#).unwrap();
    assert_eq!((old.color.as_str(), old.production), ("", true));
    let mut c = pg();
    c.advanced.color = "red".into();
    let back: ConnectionConfig = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(back.advanced.color, "red");
}

#[test]
fn ai_access_is_off_by_default_and_production_is_never_allow() {
    let old: AdvancedConfig = serde_json::from_str("{}").unwrap();
    assert_eq!(old.ai_access, AiAccess::Off);
    let mut c = pg();
    c.advanced.ai_access = AiAccess::Allow;
    assert_eq!(c.effective_ai_access(), AiAccess::Allow);
    c.advanced.production = true;
    assert_eq!(c.effective_ai_access(), AiAccess::Ask);
    c.driver = Driver::Redis;
    assert_eq!(c.effective_ai_access(), AiAccess::Off);
    let back: AdvancedConfig = serde_json::from_str(r#"{"ai_access":"ask"}"#).unwrap();
    assert_eq!(back.ai_access, AiAccess::Ask);
}
