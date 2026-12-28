use super::*;

fn secrets(p: Option<&str>, s: Option<&str>) -> Secrets {
    Secrets {
        password: p.map(|v| Secret::new(v.into())),
        ssh_secret: s.map(|v| Secret::new(v.into())),
    }
}

#[test]
fn save_replaces_keeps_and_removes() {
    let store = MemoryStore::default();
    save(&store, "a", &secrets(Some("pw1"), Some("pp1"))).unwrap();
    assert_eq!(exposed(&store.get("a:db").unwrap()), Some("pw1"));

    // None leaves a slot alone, even while the other changes.
    save(&store, "a", &secrets(None, Some("pp2"))).unwrap();
    assert_eq!(exposed(&store.get("a:db").unwrap()), Some("pw1"));
    assert_eq!(exposed(&store.get("a:ssh").unwrap()), Some("pp2"));

    // Empty removes.
    save(&store, "a", &secrets(Some(""), None)).unwrap();
    assert_eq!(store.get("a:db").unwrap(), None);
    assert!(store.get("a:ssh").unwrap().is_some());
}

#[test]
fn status_reports_presence_without_values() {
    let store = MemoryStore::default();
    assert_eq!(
        status(&store, "a").unwrap(),
        SecretStatus {
            password: false,
            ssh_secret: false
        }
    );
    save(&store, "a", &secrets(Some("x"), None)).unwrap();
    assert_eq!(
        status(&store, "a").unwrap(),
        SecretStatus {
            password: true,
            ssh_secret: false
        }
    );
    // Booleans only: the value "x" never appears.
    let json = serde_json::to_string(&status(&store, "a").unwrap()).unwrap();
    assert_eq!(json, r#"{"password":true,"ssh_secret":false}"#);
}

#[test]
fn resolve_prefers_typed_values_then_stored_ones() {
    let store = MemoryStore::default();
    save(&store, "a", &secrets(Some("stored"), Some("stored-ssh"))).unwrap();
    let (db, ssh) = resolve(&store, "a", &secrets(Some("typed"), None)).unwrap();
    assert_eq!(exposed(&db), Some("typed"));
    assert_eq!(exposed(&ssh), Some("stored-ssh"));
    // An empty typed value means "no password", not "use the stored one".
    let (db, _) = resolve(&store, "a", &secrets(Some(""), None)).unwrap();
    assert_eq!(db, None);
    // An unsaved connection has nothing stored.
    let (db, _) = resolve(&store, "new", &secrets(None, None)).unwrap();
    assert_eq!(db, None);
}

#[test]
fn remove_all_clears_both_slots() {
    let store = MemoryStore::default();
    save(&store, "a", &secrets(Some("x"), Some("y"))).unwrap();
    remove_all(&store, "a").unwrap();
    assert_eq!(status(&store, "a").unwrap(), SecretStatus::default());
}

mod moved {
    use super::*;
    use crate::connection::config::{ConnectionConfig, Driver, SshAuth, SslMode};

    fn server() -> ConnectionConfig {
        let mut c = ConnectionConfig::sqlite("a".into(), "shop".into(), String::new());
        c.driver = Driver::Postgres;
        c.host = "db.example.com".into();
        c.port = 5432;
        c.user = "app".into();
        c
    }

    fn stored() -> MemoryStore {
        let store = MemoryStore::default();
        save(&store, "a", &secrets(Some("pw"), Some("ssh"))).unwrap();
        store
    }

    fn allowed(saved: &ConnectionConfig, now: &ConnectionConfig, typed: &Secrets) -> bool {
        check_password_stays(&stored(), Some(saved), now, typed).is_ok()
    }

    #[test]
    fn a_saved_password_is_not_used_for_another_server_or_user() {
        let saved = server();
        let changes: [fn(&mut ConnectionConfig); 6] = [
            |c| c.host = "evil.example.com".into(),
            |c| c.port = 6432,
            |c| c.user = "admin".into(),
            |c| c.driver = Driver::Mysql,
            |c| c.ssh.enabled = true,
            |c| {
                c.host = "evil.example.com".into();
                c.ssl.enabled = true;
            },
        ];
        for change in changes {
            let mut now = server();
            change(&mut now);
            assert!(!allowed(&saved, &now, &secrets(None, None)), "{now:?}");
        }
    }

    #[test]
    fn it_is_used_when_the_destination_is_the_same() {
        let saved = server();
        let mut now = server();
        now.name = "renamed".into();
        now.database = "other".into();
        now.host = " DB.Example.com ".into();
        now.advanced.read_only = true;
        assert!(allowed(&saved, &now, &secrets(None, None)));
    }

    #[test]
    fn a_retyped_or_removed_password_may_go_anywhere() {
        let saved = server();
        let mut now = server();
        now.host = "new.example.com".into();
        assert!(allowed(&saved, &now, &secrets(Some("again"), None)));
        assert!(allowed(&saved, &now, &secrets(Some(""), None)));
    }

    #[test]
    fn with_nothing_stored_or_nothing_saved_there_is_nothing_to_protect() {
        let mut now = server();
        now.host = "new.example.com".into();
        let empty = MemoryStore::default();
        let none = secrets(None, None);
        assert!(check_password_stays(&empty, Some(&server()), &now, &none).is_ok());
        assert!(check_password_stays(&stored(), None, &now, &none).is_ok());
    }

    #[test]
    fn a_saved_password_is_not_used_over_a_weaker_or_different_check_of_the_server() {
        let mut saved = server();
        saved.ssl.enabled = true;
        saved.ssl.mode = SslMode::VerifyFull;
        saved.ssl.ca_cert = Some("/certs/ours.pem".into());
        let changes: [fn(&mut ConnectionConfig); 6] = [
            |c| c.ssl.enabled = false,
            |c| c.ssl.mode = SslMode::Disable,
            |c| c.ssl.mode = SslMode::Prefer,
            |c| c.ssl.mode = SslMode::Require,
            |c| c.ssl.mode = SslMode::VerifyCa,
            |c| c.ssl.ca_cert = Some("/tmp/theirs.pem".into()),
        ];
        for change in changes {
            let mut now = saved.clone();
            change(&mut now);
            assert!(
                !allowed(&saved, &now, &secrets(None, None)),
                "{:?}",
                now.ssl
            );
            assert!(allowed(&saved, &now, &secrets(Some("again"), None)));
        }
        // Checking the server more strictly is no reason to ask.
        let mut loose = server();
        loose.ssl.enabled = true;
        loose.ssl.mode = SslMode::Require;
        assert!(allowed(&loose, &saved, &secrets(None, None)));
        assert!(allowed(&server(), &loose, &secrets(None, None)));
    }

    #[test]
    fn mongodb_and_redis_verify_under_prefer_so_leaving_it_is_a_downgrade() {
        for driver in [Driver::Mongodb, Driver::Redis] {
            let mut saved = server();
            saved.driver = driver;
            saved.ssl.enabled = true;
            saved.ssl.mode = SslMode::Prefer;
            saved.ssl.ca_cert = Some("/certs/ours.pem".into());
            let mut unchecked = saved.clone();
            unchecked.ssl.mode = SslMode::Require;
            assert!(
                !allowed(&saved, &unchecked, &secrets(None, None)),
                "{driver:?}"
            );
            let mut other_ca = saved.clone();
            other_ca.ssl.ca_cert = Some("/tmp/theirs.pem".into());
            assert!(
                !allowed(&saved, &other_ca, &secrets(None, None)),
                "{driver:?}"
            );
            // These all verify the same, so moving between them asks nothing.
            for mode in [SslMode::VerifyCa, SslMode::VerifyFull] {
                let mut same = saved.clone();
                same.ssl.mode = mode;
                assert!(allowed(&saved, &same, &secrets(None, None)), "{driver:?}");
                assert!(allowed(&same, &saved, &secrets(None, None)), "{driver:?}");
            }
        }
    }

    #[test]
    fn a_saved_ssh_password_is_not_used_for_another_ssh_server() {
        let mut saved = server();
        saved.ssh.enabled = true;
        saved.ssh.host = "jump.example.com".into();
        saved.ssh.user = "me".into();
        saved.ssh.auth = SshAuth::Password;
        let check = |now: &ConnectionConfig, typed: &Secrets| {
            check_ssh_secret_stays(&stored(), Some(&saved), now, typed).is_ok()
        };
        assert!(check(&saved.clone(), &secrets(None, None)));
        for change in [
            (|c| c.ssh.host = "evil.example.com".into()) as fn(&mut ConnectionConfig),
            |c| c.ssh.port = 2222,
            |c| c.ssh.user = "root".into(),
        ] {
            let mut now = saved.clone();
            change(&mut now);
            assert!(!check(&now, &secrets(None, None)), "{now:?}");
            assert!(check(&now, &secrets(None, Some("again"))));
        }
        // A key passphrase turned into a password would be sent to the server.
        let mut keyed = saved.clone();
        keyed.ssh.auth = SshAuth::Key;
        assert!(
            check_ssh_secret_stays(&stored(), Some(&keyed), &saved, &secrets(None, None)).is_err()
        );
        // A passphrase only unlocks a file on this machine and is never sent.
        let mut moved = keyed.clone();
        moved.ssh.host = "other.example.com".into();
        assert!(
            check_ssh_secret_stays(&stored(), Some(&keyed), &moved, &secrets(None, None)).is_ok()
        );
    }
}

#[test]
fn a_save_that_fails_leaves_the_secrets_as_they_were() {
    let store = MemoryStore::default();
    let secrets = |p: Option<&str>, s: Option<&str>| Secrets {
        password: p.map(|v| Secret::new(v.into())),
        ssh_secret: s.map(|v| Secret::new(v.into())),
    };
    save(&store, "a", &secrets(Some("old"), None)).unwrap();
    let failed = save_with(&store, "a", &secrets(Some("new"), Some("ssh")), || {
        Err(AppError::Invalid("disk full".into()))
    });
    assert!(failed.is_err());
    let now = status(&store, "a").unwrap();
    assert!(now.password && !now.ssh_secret);
    let (password, _) = resolve(&store, "a", &Secrets::default()).unwrap();
    assert_eq!(password.unwrap().as_str(), "old");
}

/// The one test that uses the real Keychain, so it only runs when asked for:
/// `cargo test keychain_round_trip -- --ignored`. It removes what it writes.
#[test]
#[ignore = "writes to the real macOS Keychain"]
fn keychain_round_trip() {
    let account = format!("test-{}", uuid::Uuid::new_v4());
    let keychain = Keychain;
    keychain.set(&account, "first").unwrap();
    keychain.set(&account, "second").unwrap();
    let read = keychain
        .get(&account)
        .map(|s| s.map(|s| exposed(&Some(s)).map(str::to_string)));
    keychain.delete(&account).unwrap();
    assert_eq!(read.unwrap(), Some(Some("second".to_string())));
    assert!(keychain.get(&account).unwrap().is_none());
}
