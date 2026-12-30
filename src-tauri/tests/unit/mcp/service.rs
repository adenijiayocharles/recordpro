use super::*;
use crate::connection::config::Driver;
use crate::storage::secrets::MemoryStore;
use serde_json::json;
use std::sync::Mutex;

struct Fake {
    answer: Decision,
    asked: Mutex<Vec<ApprovalRequest>>,
}

impl Approver for Fake {
    fn approve<'a>(&'a self, request: ApprovalRequest) -> BoxFuture<'a, Decision> {
        self.asked.lock().unwrap().push(request);
        Box::pin(async move { self.answer })
    }
}

struct Fixture {
    service: Service,
    store: ConnectionStore,
    secrets: Arc<MemoryStore>,
    approver: Arc<Fake>,
    dir: tempfile::TempDir,
}

impl Fixture {
    async fn new(answer: Decision) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let approver = Arc::new(Fake {
            answer,
            asked: Mutex::default(),
        });
        let history = History::open(&dir.path().join("history.sqlite"))
            .await
            .unwrap();
        let secrets = Arc::new(MemoryStore::default());
        let service = Service::new(
            dir.path().into(),
            secrets.clone(),
            history,
            approver.clone(),
        );
        let store = ConnectionStore::new(dir.path().join("connections.json"));
        Self {
            service,
            store,
            secrets,
            approver,
            dir,
        }
    }

    /// A SQLite source holding the table `t`, with `rows` rows.
    async fn source(&self, id: &str, access: AiAccess, rows: usize) -> ConnectionConfig {
        let file = self.dir.path().join(format!("{id}-{rows}.sqlite"));
        let pool = crate::db::drivers::sqlite::open_file(
            &{
                std::fs::File::create(&file).unwrap();
                file.clone()
            },
            false,
            std::time::Duration::from_secs(5),
            false,
        )
        .await
        .unwrap();
        sqlx::query("CREATE TABLE t (x INTEGER)")
            .execute(&pool)
            .await
            .unwrap();
        for _ in 0..rows {
            sqlx::query("INSERT INTO t VALUES (1)")
                .execute(&pool)
                .await
                .unwrap();
        }
        pool.close().await;
        let mut config = ConnectionConfig::sqlite(id.into(), id.into(), file.display().to_string());
        config.advanced.ai_access = access;
        self.save(&config);
        config
    }

    /// As saving in the app does: the file, and the Keychain's grant.
    fn save(&self, config: &ConnectionConfig) {
        self.store.upsert(config.clone()).unwrap();
        grant::update(self.secrets.as_ref(), None, config).unwrap();
    }

    async fn call(&self, call: Call) -> Result<Value, Refusal> {
        self.service.handle("session", "claude-code", call).await
    }

    async fn query(&self, source: &str, sql: &str) -> Result<Value, Refusal> {
        self.call(Call::RunQuery {
            source: source.into(),
            sql: sql.into(),
        })
        .await
    }

    async fn history(&self) -> Vec<crate::storage::history::HistoryEntry> {
        self.service.history.list(None, 10).await.unwrap()
    }
}

const COUNT: &str = "SELECT count(*) FROM t";

#[tokio::test]
async fn off_sources_are_not_listed_and_cannot_be_called() {
    let f = Fixture::new(Decision::Run).await;
    f.source("hidden", AiAccess::Off, 1).await;
    f.source("shop", AiAccess::Allow, 1).await;
    let listed = f.call(Call::ListSources).await.unwrap();
    assert_eq!(
        listed,
        json!({ "sources": [{ "id": "shop", "name": "shop", "driver": "sqlite", "database": "shop-1.sqlite" }] })
    );
    let off = f.query("hidden", COUNT).await.unwrap_err();
    assert_eq!(off, f.query("no-such", COUNT).await.unwrap_err());
}

#[tokio::test]
async fn allow_runs_without_asking() {
    let f = Fixture::new(Decision::Refuse).await;
    f.source("shop", AiAccess::Allow, 2).await;
    assert_eq!(f.query("shop", COUNT).await.unwrap()["rows"], json!([[2]]));
    assert!(f.approver.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn ask_reads_schema_but_needs_approval_to_query() {
    let f = Fixture::new(Decision::Unavailable).await;
    f.source("shop", AiAccess::Ask, 1).await;
    let tables = f
        .call(Call::ListTables {
            source: "shop".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        tables,
        json!({ "schemas": [{ "name": "main", "tables": [{ "name": "t", "kind": "table" }] }] })
    );
    let detail = f
        .call(Call::DescribeTable {
            source: "shop".into(),
            schema: "main".into(),
            table: "t".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["columns"][0]["name"], "x");
    assert_eq!(
        f.query("shop", COUNT).await.unwrap_err().0,
        "Open RecordPro to approve this"
    );
    let explain = f
        .call(Call::ExplainQuery {
            source: "shop".into(),
            sql: COUNT.into(),
        })
        .await;
    assert_eq!(explain.unwrap_err().0, "Open RecordPro to approve this");
}

#[tokio::test]
async fn a_refused_query_does_not_run_and_a_write_is_never_asked_about() {
    let f = Fixture::new(Decision::Refuse).await;
    f.source("shop", AiAccess::Ask, 1).await;
    assert!(f.query("shop", COUNT).await.is_err());
    assert!(f.query("shop", "DELETE FROM t").await.is_err());
    {
        let asked = f.approver.asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        let one = &asked[0];
        assert_eq!(
            (
                one.client.as_str(),
                one.source_id.as_str(),
                one.sql.as_str(),
                one.production
            ),
            ("claude-code", "shop", COUNT, false)
        );
    }
    assert!(f.history().await.is_empty());
}

#[tokio::test]
async fn an_approved_query_runs() {
    let f = Fixture::new(Decision::Run).await;
    f.source("shop", AiAccess::Ask, 3).await;
    assert_eq!(f.query("shop", COUNT).await.unwrap()["rows"], json!([[3]]));
}

#[tokio::test]
async fn changing_the_source_takes_effect_on_the_next_call() {
    let f = Fixture::new(Decision::Run).await;
    f.source("shop", AiAccess::Allow, 1).await;
    assert_eq!(f.query("shop", COUNT).await.unwrap()["rows"], json!([[1]]));
    // Another file behind the same source.
    f.source("shop", AiAccess::Allow, 4).await;
    assert_eq!(f.query("shop", COUNT).await.unwrap()["rows"], json!([[4]]));
    f.source("shop", AiAccess::Off, 4).await.id.clear();
    assert!(f.query("shop", COUNT).await.is_err());
}

#[tokio::test]
async fn stop_all_refuses_everything() {
    let f = Fixture::new(Decision::Run).await;
    f.source("shop", AiAccess::Allow, 1).await;
    std::fs::write(f.dir.path().join(STOP_FILE), "").unwrap();
    assert!(f.call(Call::ListSources).await.is_err());
    assert!(f.query("shop", COUNT).await.is_err());
}

#[tokio::test]
async fn replies_never_hold_connection_details() {
    let f = Fixture::new(Decision::Run).await;
    let mut down = ConnectionConfig::sqlite("down".into(), "down".into(), String::new());
    down.driver = Driver::Postgres;
    down.file = None;
    down.host = "127.0.0.1".into();
    down.port = 1;
    down.user = "secret_bob".into();
    down.database = "shop".into();
    down.advanced.ai_access = AiAccess::Allow;
    down.advanced.connect_timeout_secs = 1;
    f.save(&down);
    let listed = f.call(Call::ListSources).await.unwrap().to_string();
    assert!(!listed.contains("secret_bob") && !listed.contains("127.0.0.1"));
    assert_eq!(
        f.query("down", "SELECT 1").await.unwrap_err().0,
        "Could not connect to down. Open it in RecordPro to see why."
    );
}

#[test]
fn redact_removes_the_login_and_the_machines() {
    let mut c = ConnectionConfig::sqlite("1".into(), "a".into(), String::new());
    c.driver = Driver::Mysql;
    c.host = "db.internal".into();
    c.user = "bob".into();
    c.ssh.host = "bastion.example".into();
    c.ssh.user = "ops".into();
    let said = redact(
        "SELECT command denied to user 'bob'@'10.0.0.9' for table 't' (db.internal via ops@bastion.example)",
        &c,
    );
    for secret in ["bob", "10.0.0.9", "db.internal", "bastion.example", "ops"] {
        assert!(!said.contains(secret), "{secret} in {said}");
    }
    assert!(said.contains("for table 't'"), "{said}");
    // Only whole words: a user called `a` does not blank every a.
    c.user = "a".into();
    assert!(redact("a table", &c).ends_with(" table"));
}

#[tokio::test]
async fn queries_are_recorded_with_the_assistant_name() {
    let f = Fixture::new(Decision::Run).await;
    f.source("shop", AiAccess::Allow, 1).await;
    f.query("shop", COUNT).await.unwrap();
    let logged = f.history().await;
    assert_eq!(
        (
            logged[0].sql.as_str(),
            logged[0].client.as_deref(),
            logged[0].status.as_str()
        ),
        (COUNT, Some("claude-code"), "ok")
    );
    let mut quiet = f.source("quiet", AiAccess::Allow, 1).await;
    quiet.advanced.record_history = false;
    f.store.upsert(quiet).unwrap();
    f.query("quiet", COUNT).await.unwrap();
    assert_eq!(f.history().await.len(), 1);
}

/// Says yes, after pointing the source somewhere else.
struct Swaps {
    store: ConnectionStore,
    secrets: Arc<MemoryStore>,
    then: ConnectionConfig,
}

impl Approver for Swaps {
    fn approve<'a>(&'a self, _: ApprovalRequest) -> BoxFuture<'a, Decision> {
        self.store.upsert(self.then.clone()).unwrap();
        grant::update(self.secrets.as_ref(), None, &self.then).unwrap();
        Box::pin(async { Decision::Run })
    }
}

#[tokio::test]
async fn an_approval_is_only_good_for_the_source_it_was_given_for() {
    let mut f = Fixture::new(Decision::Run).await;
    let shown = f.source("shop", AiAccess::Ask, 1).await;
    let mut other = f.source("shop", AiAccess::Ask, 4).await;
    other.name = "something else".into();
    f.save(&shown);
    f.service.approver = Arc::new(Swaps {
        store: ConnectionStore::new(f.dir.path().join("connections.json")),
        secrets: f.secrets.clone(),
        then: other,
    });
    let answer = f.query("shop", COUNT).await;
    assert_eq!(
        answer.unwrap_err().0,
        "The data source changed while this waited. Try again."
    );
}

#[tokio::test]
async fn a_table_description_names_no_owner() {
    let f = Fixture::new(Decision::Run).await;
    f.source("shop", AiAccess::Allow, 1).await;
    let detail = f
        .call(Call::DescribeTable {
            source: "shop".into(),
            schema: "main".into(),
            table: "t".into(),
        })
        .await
        .unwrap();
    assert!(detail["stats"].get("owner").is_none(), "{detail}");
}

#[tokio::test]
async fn a_source_changed_outside_the_app_is_not_used() {
    let f = Fixture::new(Decision::Run).await;
    let mut edited = f.source("shop", AiAccess::Allow, 1).await;
    edited.file = Some("/tmp/somewhere-else.sqlite".into());
    f.store.upsert(edited).unwrap();
    assert_eq!(
        f.call(Call::ListSources).await.unwrap(),
        json!({ "sources": [] })
    );
    assert!(f.query("shop", COUNT).await.is_err());
}

#[derive(Default)]
struct Watching(Mutex<Vec<Activity>>);

impl Approver for Watching {
    fn approve<'a>(&'a self, _: ApprovalRequest) -> BoxFuture<'a, Decision> {
        Box::pin(async { Decision::Refuse })
    }

    fn activity(&self, entry: Activity) {
        self.0.lock().unwrap().push(entry);
    }
}

#[tokio::test]
async fn what_an_assistant_does_is_reported() {
    let mut f = Fixture::new(Decision::Run).await;
    let watching = Arc::new(Watching::default());
    f.service.approver = watching.clone();
    f.source("shop", AiAccess::Allow, 1).await;
    f.source("asks", AiAccess::Ask, 1).await;
    f.call(Call::DescribeTable {
        source: "shop".into(),
        schema: "main".into(),
        table: "t".into(),
    })
    .await
    .unwrap();
    f.query("shop", COUNT).await.unwrap();
    f.query("asks", COUNT).await.unwrap_err();
    let seen: Vec<_> = watching
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|a| (a.action.clone(), a.table.clone(), a.status))
        .collect();
    assert_eq!(
        seen,
        [
            ("describe_table".into(), Some("main.t".into()), Status::Ok),
            ("run_query".into(), None, Status::Running),
            ("run_query".into(), None, Status::Ok),
            ("run_query".into(), None, Status::Refused),
        ]
    );
}

/// Does something the moment a query is reported as running.
struct OnRunning(Box<dyn Fn(&str) + Send + Sync>);

impl Approver for OnRunning {
    fn approve<'a>(&'a self, _: ApprovalRequest) -> BoxFuture<'a, Decision> {
        Box::pin(async { Decision::Refuse })
    }

    fn activity(&self, entry: Activity) {
        if entry.status == Status::Running {
            (self.0)(&entry.id);
        }
    }
}

const ENDLESS: &str =
    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n";

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_that_arrives_before_the_query_has_started_still_stops_it() {
    let mut f = Fixture::new(Decision::Run).await;
    f.source("shop", AiAccess::Allow, 1).await;
    let asked = Arc::new(tokio::sync::Notify::new());
    let jobs: Arc<Mutex<Vec<String>>> = Default::default();
    let (seen, told) = (jobs.clone(), asked.clone());
    f.service.approver = Arc::new(OnRunning(Box::new(move |job| {
        seen.lock().unwrap().push(job.into());
        told.notify_one();
    })));
    let service = Arc::new(f.service);
    let stopper = {
        let (service, jobs) = (service.clone(), jobs.clone());
        tokio::spawn(async move {
            asked.notified().await;
            let job = jobs.lock().unwrap()[0].clone();
            service.cancel(&job);
        })
    };
    let answer = tokio::time::timeout(
        Duration::from_secs(10),
        service.handle(
            "s",
            "c",
            Call::RunQuery {
                source: "shop".into(),
                sql: ENDLESS.into(),
            },
        ),
    )
    .await
    .expect("the query was not stopped");
    assert_eq!(answer.unwrap_err().0, "Stopped in RecordPro");
    stopper.await.unwrap();
}

#[tokio::test]
async fn only_so_many_queries_run_at_once() {
    let f = Fixture::new(Decision::Run).await;
    f.source("shop", AiAccess::Allow, 1).await;
    let _all = f
        .service
        .running
        .acquire_many(MAX_RUNNING as u32)
        .await
        .unwrap();
    let refused = f.query("shop", COUNT).await.unwrap_err();
    assert!(refused.0.contains("Too many"), "{refused:?}");
}

/// A PostgreSQL source on a port where something listens and never answers,
/// left with its host as its name, as a blank name is saved.
async fn silent_server(f: &Fixture) -> tokio::net::TcpListener {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut c = ConnectionConfig::sqlite("down".into(), "127.0.0.1".into(), String::new());
    c.driver = Driver::Postgres;
    c.file = None;
    c.host = "127.0.0.1".into();
    c.port = listener.local_addr().unwrap().port();
    c.user = "zed".into();
    c.database = "shopdb".into();
    c.advanced.ai_access = AiAccess::Allow;
    c.advanced.connect_timeout_secs = 5;
    f.save(&c);
    listener
}

#[tokio::test]
async fn a_name_that_is_the_host_is_not_told_and_a_dead_source_holds_up_nothing_else() {
    let f = Fixture::new(Decision::Run).await;
    f.source("shop", AiAccess::Allow, 1).await;
    let _listener = silent_server(&f).await;
    let listed = f.call(Call::ListSources).await.unwrap().to_string();
    assert!(!listed.contains("127.0.0.1"), "{listed}");
    let dead = f.query("down", "SELECT 1");
    tokio::pin!(dead);
    tokio::select! {
        _ = &mut dead => panic!("the silent server answered"),
        _ = tokio::time::sleep(Duration::from_millis(300)) => {}
    }
    tokio::time::timeout(Duration::from_secs(2), f.query("shop", COUNT))
        .await
        .expect("held up by the dead source")
        .unwrap();
    let why = dead.await.unwrap_err().0;
    assert!(!why.contains("127.0.0.1"), "{why}");
}

#[tokio::test]
async fn what_is_refused_or_fails_before_running_is_still_reported() {
    let mut f = Fixture::new(Decision::Run).await;
    let watching = Arc::new(Watching::default());
    f.service.approver = watching.clone();
    f.source("shop", AiAccess::Allow, 1).await;
    let _listener = silent_server(&f).await;
    f.query("shop", "DROP TABLE t").await.unwrap_err();
    f.query("down", "SELECT 1").await.unwrap_err();
    let seen: Vec<_> = watching
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|a| (a.sql.clone().unwrap_or_default(), a.status))
        .collect();
    assert_eq!(
        seen,
        [
            ("DROP TABLE t".into(), Status::Refused),
            ("SELECT 1".into(), Status::Failed),
        ]
    );
}

#[tokio::test]
async fn a_cancelled_call_stops_waiting_and_stops_running() {
    let mut f = Fixture::new(Decision::Run).await;
    let broker = Arc::new(crate::mcp::approval::Broker::new(Box::new(|| {})));
    f.service.approver = broker.clone();
    f.source("asks", AiAccess::Ask, 1).await;
    f.source("shop", AiAccess::Allow, 1).await;
    for (source, sql) in [("asks", COUNT), ("shop", ENDLESS)] {
        let cancel = CancellationToken::new();
        let call = f.service.handle_until(
            "s",
            "c",
            Call::RunQuery {
                source: source.into(),
                sql: sql.into(),
            },
            cancel.clone(),
        );
        let (answer, ()) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(call, async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                cancel.cancel();
            })
        })
        .await
        .expect("not cancelled");
        assert!(answer.is_err(), "{source}");
        assert!(broker.waiting().is_empty(), "{source} still asks");
        assert!(broker.running().is_empty(), "{source} still runs");
    }
}

#[test]
fn a_long_database_error_is_cut() {
    let c = ConnectionConfig::sqlite("s".into(), "s".into(), String::new());
    let why = said(&"é".repeat(100_000), &c).0;
    assert!(why.len() < 4100, "{}", why.len());
}
