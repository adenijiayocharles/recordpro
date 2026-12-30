use super::*;
use crate::mcp::server::{Handler, Local};
use crate::mcp::service::{ApprovalRequest, Approver, Call, Decision, Service};
use crate::storage::history::History;
use crate::storage::secrets::MemoryStore;
use crate::storage::store::ConnectionStore;
use serde_json::json;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Holds every approval until the connection asking for it is gone.
#[derive(Default)]
struct Slow {
    ended: Mutex<Vec<String>>,
    released: tokio::sync::Notify,
}

impl Approver for Slow {
    fn approve<'a>(&'a self, _: ApprovalRequest) -> BoxFuture<'a, Decision> {
        Box::pin(async {
            self.released.notified().await;
            Decision::Refuse
        })
    }

    fn session_ended(&self, session: &str) {
        self.ended.lock().unwrap().push(session.into());
    }
}

struct App {
    dir: tempfile::TempDir,
    slow: Arc<Slow>,
    secrets: Arc<MemoryStore>,
}

/// A data folder with one source that asks before each query.
async fn folder() -> App {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("t.sqlite");
    std::fs::File::create(&file).unwrap();
    let mut config = crate::connection::config::ConnectionConfig::sqlite(
        "s".into(),
        "shop".into(),
        file.display().to_string(),
    );
    config.advanced.ai_access = crate::connection::config::AiAccess::Ask;
    ConnectionStore::new(dir.path().join("connections.json"))
        .upsert(config.clone())
        .unwrap();
    let secrets = Arc::new(MemoryStore::default());
    crate::mcp::grant::update(secrets.as_ref(), None, &config).unwrap();
    App {
        secrets,
        dir,
        slow: Arc::new(Slow::default()),
    }
}

async fn service(app: &App, approver: Arc<dyn Approver>) -> Arc<Service> {
    let history = History::open(&app.dir.path().join("history.sqlite"))
        .await
        .unwrap();
    Arc::new(Service::new(
        app.dir.path().into(),
        app.secrets.clone(),
        history,
        approver,
    ))
}

fn run_query() -> Call {
    Call::RunQuery {
        source: "s".into(),
        sql: "SELECT 1".into(),
    }
}

#[tokio::test]
async fn a_call_goes_through_and_back_and_a_slow_one_does_not_hold_up_the_rest() {
    let app = folder().await;
    listen(app.dir.path(), service(&app, app.slow.clone()).await)
        .await
        .unwrap();
    let forwarder = Arc::new(connect(app.dir.path()).await.unwrap());
    let waiting = {
        let forwarder = forwarder.clone();
        tokio::spawn(async move { forwarder.call("claude-code", run_query()).await })
    };
    let listed = tokio::time::timeout(
        Duration::from_secs(5),
        forwarder.call("claude-code", Call::ListSources),
    )
    .await
    .expect("held up")
    .unwrap();
    assert_eq!(listed["sources"][0]["id"], json!("s"));
    app.slow.released.notify_one();
    assert_eq!(
        waiting.await.unwrap().unwrap_err().0,
        "The user did not allow this query"
    );
}

#[tokio::test]
async fn the_app_hears_when_an_assistant_goes_away() {
    let app = folder().await;
    listen(app.dir.path(), service(&app, app.slow.clone()).await)
        .await
        .unwrap();
    let forwarder = connect(app.dir.path()).await.unwrap();
    forwarder.call("a", Call::ListSources).await.unwrap();
    drop(forwarder);
    for _ in 0..100 {
        if !app.slow.ended.lock().unwrap().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the session never ended");
}

#[cfg(unix)]
#[tokio::test]
async fn a_stale_socket_file_is_replaced() {
    let app = folder().await;
    std::fs::write(app.dir.path().join("mcp.sock"), "").unwrap();
    let started = Instant::now();
    assert!(connect(app.dir.path()).await.is_none());
    assert!(started.elapsed() < Duration::from_secs(1));
    listen(app.dir.path(), service(&app, app.slow.clone()).await)
        .await
        .unwrap();
    assert!(connect(app.dir.path()).await.is_some());
}

#[cfg(unix)]
#[tokio::test]
async fn the_socket_is_private_and_a_second_listener_does_not_take_it() {
    use std::os::unix::fs::PermissionsExt;
    let app = folder().await;
    listen(app.dir.path(), service(&app, app.slow.clone()).await)
        .await
        .unwrap();
    let mode = std::fs::metadata(app.dir.path().join("mcp.sock"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(
        listen(app.dir.path(), service(&app, app.slow.clone()).await)
            .await
            .is_err()
    );
    assert!(connect(app.dir.path()).await.is_some());
}

#[cfg(unix)]
#[tokio::test]
async fn a_dropped_app_is_an_error_and_nothing_is_run_again() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let app = folder().await;
    let listener = tokio::net::UnixListener::bind(app.dir.path().join("mcp.sock")).unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        // Takes the request and goes away without answering.
        let _ = BufReader::new(stream).lines().next_line().await;
    });
    let relay = Relay::new(
        app.dir.path().into(),
        Local {
            service: service(&app, app.slow.clone()).await,
            session: "s".into(),
        },
    );
    let lost = tokio::time::timeout(Duration::from_secs(5), relay.call("a", Call::ListSources))
        .await
        .expect("hung");
    assert!(lost.unwrap_err().0.contains("closed"));
    // With the app gone, the next call is answered here.
    assert!(relay.call("a", Call::ListSources).await.is_ok());
}

#[tokio::test]
async fn without_the_app_a_call_is_answered_here_and_with_it_there() {
    let app = folder().await;
    let relay = Relay::new(
        app.dir.path().into(),
        Local {
            service: service(&app, Arc::new(crate::mcp::service::Unattended)).await,
            session: "s".into(),
        },
    );
    assert_eq!(
        relay.call("a", run_query()).await.unwrap_err().0,
        "Open RecordPro to approve this"
    );
    listen(app.dir.path(), service(&app, app.slow.clone()).await)
        .await
        .unwrap();
    app.slow.released.notify_one();
    assert_eq!(
        relay.call("a", run_query()).await.unwrap_err().0,
        "The user did not allow this query"
    );
}

#[test]
fn a_pipe_name_cannot_be_guessed_and_is_read_from_the_private_folder() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_pipe_name(dir.path()), None);
    let first = new_pipe_name(dir.path()).unwrap();
    assert_eq!(read_pipe_name(dir.path()), Some(first.clone()));
    assert_ne!(
        first,
        new_pipe_name(dir.path()).unwrap(),
        "each launch has its own"
    );
    std::fs::write(dir.path().join("mcp.pipe"), r"\\elsewhere\pipe\x").unwrap();
    assert_eq!(read_pipe_name(dir.path()), None);
}

#[tokio::test]
async fn cancelling_reaches_the_app_and_so_does_hanging_up() {
    let app = folder().await;
    let broker = Arc::new(crate::mcp::approval::Broker::new(Box::new(|| {})));
    listen(app.dir.path(), service(&app, broker.clone()).await)
        .await
        .unwrap();
    let forwarder = Arc::new(connect(app.dir.path()).await.unwrap());
    let ask = |cancel: CancellationToken| {
        let forwarder = forwarder.clone();
        tokio::spawn(async move { forwarder.call_until("c", run_query(), cancel).await })
    };
    async fn until(what: impl Fn() -> bool) {
        for _ in 0..200 {
            if what() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("it never happened");
    }
    let cancel = CancellationToken::new();
    let asking = ask(cancel.clone());
    until(|| broker.waiting().len() == 1).await;
    cancel.cancel();
    until(|| broker.waiting().is_empty()).await;
    assert!(asking.await.unwrap().is_err());

    let asking = ask(CancellationToken::new());
    until(|| broker.waiting().len() == 1).await;
    asking.abort();
    let _ = asking.await;
    drop(forwarder);
    until(|| broker.waiting().is_empty()).await;
}
