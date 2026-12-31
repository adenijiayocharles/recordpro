//! The commands as the window calls them, with a real store and history in a
//! scratch folder, a memory secret store, and the built-in sample database.

use std::sync::Arc;

use tauri::{Manager, State, test};

use super::connections::*;
use super::query::*;
use super::schema::apply_changes;
use super::schema_export::password_for;
use super::*;
use crate::connection::config::AdvancedConfig;
use crate::storage::history::History;
use crate::storage::secrets::{MemoryStore, SecretStore, db_account};
use crate::storage::store::ConnectionStore;

struct Harness {
    app: tauri::App<test::MockRuntime>,
    secrets: Arc<MemoryStore>,
    dir: std::path::PathBuf,
}

impl Harness {
    async fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("rp-cmd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let secrets = Arc::new(MemoryStore::default());
        let app = test::mock_app();
        app.manage(AppState {
            log: crate::storage::errorlog::ErrorLog::new(dir.join("errors.log"), "0".into()),
            store: Arc::new(ConnectionStore::new(dir.join("connections.json"))),
            secrets: secrets.clone(),
            history: History::open_memory().await.unwrap(),
            history_set_aside: None,
            conns: Default::default(),
            exports: Default::default(),
            dir: dir.clone(),
        });
        Self { app, secrets, dir }
    }

    fn state(&self) -> State<'_, AppState> {
        self.app.state()
    }

    /// The sample database, opened with these settings.
    async fn open(&self, advanced: AdvancedConfig) -> String {
        let mut config = ConnectionConfig::sqlite("s".into(), "s".into(), String::new());
        config.advanced = advanced;
        let conn = OpenConn::new(Db::Sqlite(sample::open().await.unwrap()), config);
        self.state().conns.insert("s".into(), conn).await;
        "s".into()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn server(host: &str) -> ConnectionConfig {
    let mut config = ConnectionConfig::sqlite(String::new(), "db".into(), String::new());
    config.driver = Driver::Postgres;
    config.host = host.into();
    config.port = 5432;
    config.user = "me".into();
    config.database = "shop".into();
    config
}

fn typed(password: &str) -> Secrets {
    Secrets {
        password: Some(crate::storage::secrets::Secret::new(password.into())),
        ssh_secret: None,
    }
}

#[tokio::test]
async fn a_saved_password_goes_to_the_secret_store_and_never_to_the_file() {
    let h = Harness::new().await;
    let saved = save_connection(server("localhost"), typed("hunter2-secret"), h.state())
        .await
        .unwrap();
    assert!(!saved.id.is_empty());
    let file = std::fs::read_to_string(h.dir.join("connections.json")).unwrap();
    assert!(!file.contains("hunter2-secret"), "{file}");
    assert!(h.secrets.get(&db_account(&saved.id)).unwrap().is_some());

    remove_connection(saved.id.clone(), h.state())
        .await
        .unwrap();
    assert!(h.secrets.get(&db_account(&saved.id)).unwrap().is_none());
    assert!(list_connections(h.state()).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_saved_password_is_not_carried_to_another_server() {
    let h = Harness::new().await;
    let saved = save_connection(server("localhost"), typed("pw"), h.state())
        .await
        .unwrap();
    let mut moved = saved.clone();
    moved.host = "elsewhere.example.com".into();
    let refused = save_connection(moved.clone(), Secrets::default(), h.state()).await;
    assert!(refused.is_err());
    assert_eq!(h.state().store.get(&saved.id).unwrap().host, "localhost");
    save_connection(moved, typed("pw"), h.state())
        .await
        .unwrap();
}

#[test]
fn a_password_saved_for_another_server_is_not_given_to_an_open_connection() {
    let store = MemoryStore::default();
    let open = server("old.example.com");
    store.set(&db_account(&open.id), "new-secret").unwrap();
    // Saved again for another server, while the connection to the old one stays open.
    let mut saved = open.clone();
    saved.host = "new.example.com".into();
    let refused = password_for(&store, Some(&saved), &open).unwrap_err();
    assert!(refused.to_string().contains("connect again"), "{refused}");
    // The same server under another name or colour is still given it.
    let mut renamed = open.clone();
    renamed.name = "other".into();
    let given = password_for(&store, Some(&renamed), &open).unwrap();
    assert!(given.is_some());
}

#[tokio::test]
async fn a_statement_run_from_the_window_is_recorded_and_a_destructive_one_asks_first() {
    let h = Harness::new().await;
    let id = h.open(AdvancedConfig::default()).await;
    let run =
        |sql: &str, confirmed| run_query(id.clone(), sql.into(), None, None, confirmed, h.state());
    run("SELECT 1", None).await.unwrap();
    let history = history_list(None, 10, h.state()).await.unwrap();
    assert_eq!(history[0].sql, "SELECT 1");

    let count = "SELECT count(*) FROM customers";
    let rows = async || {
        let answer = serde_json::to_value(run(count, None).await.unwrap()).unwrap();
        answer["result"]["rows"].clone()
    };
    let before = rows().await;
    assert!(before.is_array(), "{before}");
    let asked = serde_json::to_value(run("DELETE FROM customers", None).await.unwrap()).unwrap();
    assert!(asked.to_string().contains("needs_confirm"), "{asked}");
    assert_eq!(rows().await, before);
}

#[tokio::test]
async fn changes_are_refused_without_a_yes_on_production_and_always_when_read_only() {
    let changes = || -> Vec<Change> { serde_json::from_str(r#"[{"kind":"drop_table"}]"#).unwrap() };
    let h = Harness::new().await;
    for (production, read_only, confirmed, why) in [
        (true, false, false, "production"),
        (false, true, true, "read-only"),
        (false, false, true, "confirmed first"),
    ] {
        let id = h
            .open(AdvancedConfig {
                production,
                read_only,
                ..AdvancedConfig::default()
            })
            .await;
        let schema = h
            .state()
            .conns
            .get(&id)
            .await
            .unwrap()
            .db
            .schema()
            .await
            .unwrap();
        let schema = schema.schemas[0].name.clone();
        // The last row also leaves `confirm_destructive` off.
        let error = apply_changes(
            id,
            schema,
            "customers".into(),
            changes(),
            true,
            why != "confirmed first",
            confirmed,
            h.state(),
        )
        .await
        .err()
        .unwrap()
        .to_string();
        assert!(error.contains(why), "{error}");
    }
}

#[tokio::test]
async fn a_read_only_source_has_nothing_to_commit() {
    let h = Harness::new().await;
    let id = h
        .open(AdvancedConfig {
            read_only: true,
            ..AdvancedConfig::default()
        })
        .await;
    let refused = console_txn(
        id,
        "tab".into(),
        crate::db::TxnAction::Commit,
        None,
        h.state(),
    )
    .await;
    assert!(refused.unwrap_err().to_string().contains("read-only"));
}

#[tokio::test]
async fn a_failed_connection_is_logged_by_kind_without_its_details() {
    let h = Harness::new().await;
    let mut config = server("127.0.0.1");
    config.port = 1;
    config.user = "someone".into();
    let saved = save_connection(config, typed("hunter2-secret"), h.state())
        .await
        .unwrap();
    assert!(connect(saved.id, h.state()).await.is_err());
    let log = std::fs::read_to_string(h.dir.join("errors.log")).unwrap_or_default();
    assert!(log.contains("connect postgres failed: "), "{log:?}");
    for private in ["127.0.0.1", "someone", "hunter2", "shop"] {
        assert!(!log.contains(private), "{log}");
    }
}

#[tokio::test]
async fn a_count_is_asked_apart_from_the_page_and_follows_the_filter() {
    let h = Harness::new().await;
    let id = h.open(AdvancedConfig::default()).await;
    let count = |filter: Option<&str>| {
        table_count(
            id.clone(),
            "main".into(),
            "customers".into(),
            filter.map(String::from),
            "job".into(),
            h.state(),
        )
    };
    let all = count(None).await.unwrap();
    assert!(all > 1);
    assert_eq!(count(Some("id = 1")).await.unwrap(), 1);
    assert!(count(Some("nonsense =")).await.is_err());
}

#[tokio::test]
async fn saving_with_ai_access_grants_it_and_saving_with_it_off_takes_it_back() {
    let h = Harness::new().await;
    let mut config = server("localhost");
    config.advanced.ai_access = crate::connection::config::AiAccess::Ask;
    let mut saved = save_connection(config, typed("pw"), h.state())
        .await
        .unwrap();
    let grant = crate::mcp::grant::load(h.secrets.as_ref(), &saved).unwrap();
    assert_eq!(grant.password.unwrap().as_str(), "pw");

    saved.advanced.ai_access = crate::connection::config::AiAccess::Off;
    save_connection(saved.clone(), Secrets::default(), h.state())
        .await
        .unwrap();
    let account = crate::storage::secrets::ai_account(&saved.id);
    assert!(h.secrets.get(&account).unwrap().is_none());
}

/// A keychain that, once locked, neither reads nor deletes the AI grant.
#[derive(Default)]
struct Locks {
    inner: MemoryStore,
    locked: std::sync::atomic::AtomicBool,
}

impl Locks {
    fn check(&self, account: &str) -> AppResult<()> {
        let locked = self.locked.load(std::sync::atomic::Ordering::SeqCst);
        if locked && account.ends_with(":ai") {
            return Err(AppError::Invalid("the keychain is locked".into()));
        }
        Ok(())
    }
}

impl SecretStore for Locks {
    fn get(&self, account: &str) -> AppResult<Option<crate::storage::secrets::Secret>> {
        self.check(account)?;
        self.inner.get(account)
    }
    fn set(&self, account: &str, value: &str) -> AppResult<()> {
        self.inner.set(account, value)
    }
    fn delete(&self, account: &str) -> AppResult<()> {
        self.check(account)?;
        self.inner.delete(account)
    }
}

#[tokio::test]
async fn access_is_not_saved_as_off_until_its_grant_is_gone() {
    let h = Harness::new().await;
    let keychain = Arc::new(Locks::default());
    let app = test::mock_app();
    app.manage(AppState {
        log: crate::storage::errorlog::ErrorLog::new(h.dir.join("errors2.log"), "0".into()),
        store: h.state().store.clone(),
        secrets: keychain.clone(),
        history: History::open_memory().await.unwrap(),
        history_set_aside: None,
        conns: Default::default(),
        exports: Default::default(),
        dir: h.dir.clone(),
    });
    let mut config = server("localhost");
    config.advanced.ai_access = crate::connection::config::AiAccess::Allow;
    let saved = save_connection(config, typed("pw"), app.state())
        .await
        .unwrap();
    let mut off = saved.clone();
    off.advanced.ai_access = crate::connection::config::AiAccess::Off;

    keychain
        .locked
        .store(true, std::sync::atomic::Ordering::SeqCst);
    for attempt in 1..=2 {
        let refused = save_connection(off.clone(), Secrets::default(), app.state()).await;
        assert!(refused.is_err(), "attempt {attempt}");
        let kept = h.state().store.get(&saved.id).unwrap();
        assert_eq!(kept.advanced.ai_access, saved.advanced.ai_access);
    }

    keychain
        .locked
        .store(false, std::sync::atomic::Ordering::SeqCst);
    save_connection(off, Secrets::default(), app.state())
        .await
        .unwrap();
    let account = crate::storage::secrets::ai_account(&saved.id);
    assert!(keychain.get(&account).unwrap().is_none());
}

#[tokio::test]
async fn routines_are_only_changed_where_changes_are_allowed() {
    use crate::commands::routines::{drop_routine, run_routine, save_routine};
    use crate::db::routines::RoutineKind;
    let h = Harness::new().await;
    for (production, read_only, schema, confirmed, why) in [
        (true, false, "shop", false, "production"),
        (false, true, "shop", true, "read-only"),
        (false, false, "mysql", true, "server's own"),
        (false, false, "shop", true, "not available"),
    ] {
        let id = h
            .open(AdvancedConfig {
                production,
                read_only,
                ..AdvancedConfig::default()
            })
            .await;
        let saved = save_routine(
            id.clone(),
            schema.into(),
            "CREATE PROCEDURE p() SELECT 1".into(),
            None,
            false,
            confirmed,
            h.state(),
        )
        .await
        .err()
        .unwrap()
        .to_string();
        assert!(saved.contains(why), "{saved}");
        let ran = run_routine(
            id.clone(),
            schema.into(),
            "p".into(),
            RoutineKind::Procedure,
            vec![],
            "routine".into(),
            confirmed,
            h.state(),
        )
        .await
        .err()
        .unwrap()
        .to_string();
        assert!(ran.contains(why), "{ran}");
        let dropped = drop_routine(
            id,
            schema.into(),
            "p".into(),
            RoutineKind::Procedure,
            confirmed,
            h.state(),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(dropped.contains(why), "{dropped}");
    }
}
