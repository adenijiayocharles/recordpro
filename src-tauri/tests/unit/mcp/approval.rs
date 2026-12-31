use super::*;
use crate::mcp::service::{Activity, ApprovalRequest, Approver, Decision, Status};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn broker() -> (Arc<Broker>, Arc<AtomicUsize>) {
    let changes = Arc::new(AtomicUsize::new(0));
    let seen = changes.clone();
    let broker = Broker::new(Box::new(move || {
        seen.fetch_add(1, Ordering::SeqCst);
    }));
    (Arc::new(broker), changes)
}

fn request(session: &str, source: &str, production: bool) -> ApprovalRequest {
    ApprovalRequest {
        session: session.into(),
        client: "claude-code".into(),
        source_id: source.into(),
        source: source.into(),
        production,
        sql: "SELECT 1".into(),
        settings: "as saved".into(),
    }
}

/// Ask, and wait until the request shows as waiting.
async fn ask(broker: &Arc<Broker>, what: ApprovalRequest) -> tokio::task::JoinHandle<Decision> {
    let theirs = broker.clone();
    let before = broker.waiting().len();
    let asking = tokio::spawn(async move { theirs.approve(what).await });
    while broker.waiting().len() == before && !asking.is_finished() {
        tokio::task::yield_now().await;
    }
    asking
}

fn first(broker: &Broker) -> String {
    broker.waiting()[0].id.clone()
}

#[tokio::test]
async fn an_answer_decides_and_the_window_is_told() {
    let (broker, changes) = broker();
    let asking = ask(&broker, request("a", "shop", false)).await;
    assert_eq!(broker.waiting()[0].sql, "SELECT 1");
    assert!(changes.load(Ordering::SeqCst) > 0);
    broker.decide(&first(&broker), Answer::Once);
    assert_eq!(asking.await.unwrap(), Decision::Run);
    assert!(broker.waiting().is_empty());

    let asking = ask(&broker, request("a", "shop", false)).await;
    broker.decide(&first(&broker), Answer::Refuse);
    assert_eq!(asking.await.unwrap(), Decision::Refuse);
}

#[tokio::test(start_paused = true)]
async fn unanswered_after_60_s_is_refused() {
    let (broker, _) = broker();
    let started = tokio::time::Instant::now();
    let asking = ask(&broker, request("a", "shop", false)).await;
    assert_eq!(asking.await.unwrap(), Decision::Refuse);
    assert_eq!(started.elapsed().as_secs(), 60);
    assert!(broker.waiting().is_empty());
}

#[tokio::test]
async fn session_allows_the_same_assistant_and_source_only() {
    let (broker, _) = broker();
    let asking = ask(&broker, request("a", "shop", false)).await;
    broker.decide(&first(&broker), Answer::Session);
    assert_eq!(asking.await.unwrap(), Decision::Run);
    assert_eq!(
        broker.approve(request("a", "shop", false)).await,
        Decision::Run
    );
    for other in [request("b", "shop", false), request("a", "crm", false)] {
        let asking = ask(&broker, other).await;
        assert!(!asking.is_finished());
        broker.decide(&first(&broker), Answer::Refuse);
        asking.await.unwrap();
    }
}

#[tokio::test]
async fn production_never_gets_a_session_grant() {
    let (broker, _) = broker();
    let asking = ask(&broker, request("a", "shop", true)).await;
    broker.decide(&first(&broker), Answer::Session);
    assert_eq!(asking.await.unwrap(), Decision::Run);
    let again = ask(&broker, request("a", "shop", true)).await;
    assert!(!again.is_finished());
    broker.decide(&first(&broker), Answer::Refuse);
    again.await.unwrap();

    // Nor is one given before the source was marked production.
    let asking = ask(&broker, request("a", "crm", false)).await;
    broker.decide(&first(&broker), Answer::Session);
    asking.await.unwrap();
    let marked = ask(&broker, request("a", "crm", true)).await;
    assert!(!marked.is_finished());
}

#[tokio::test]
async fn a_grant_and_a_waiting_request_end_when_the_connection_closes() {
    let (broker, _) = broker();
    let asking = ask(&broker, request("a", "shop", false)).await;
    broker.decide(&first(&broker), Answer::Session);
    asking.await.unwrap();
    let waiting = ask(&broker, request("a", "crm", false)).await;
    broker.session_ended("a");
    assert_eq!(waiting.await.unwrap(), Decision::Refuse);
    let again = ask(&broker, request("a", "shop", false)).await;
    assert!(!again.is_finished());
}

#[tokio::test]
async fn stopping_refuses_what_waits_and_forgets_grants() {
    let (broker, _) = broker();
    let asking = ask(&broker, request("a", "shop", false)).await;
    broker.decide(&first(&broker), Answer::Session);
    asking.await.unwrap();
    let waiting = ask(&broker, request("a", "crm", false)).await;
    broker.refuse_all();
    assert_eq!(waiting.await.unwrap(), Decision::Refuse);
    let again = ask(&broker, request("a", "shop", false)).await;
    assert!(!again.is_finished());
}

#[tokio::test]
async fn a_flood_of_requests_is_not_all_kept() {
    let (broker, _) = broker();
    for _ in 0..MAX_WAITING {
        ask(&broker, request("a", "shop", false)).await;
    }
    assert_eq!(
        broker.approve(request("a", "shop", false)).await,
        Decision::Refuse
    );
    assert_eq!(broker.waiting().len(), MAX_WAITING);
}

fn entry(id: &str, status: Status) -> Activity {
    Activity {
        id: id.into(),
        at_ms: 1,
        client: "claude-code".into(),
        source_id: "s".into(),
        source: "shop".into(),
        action: "run_query".into(),
        table: None,
        sql: Some("SELECT 1".into()),
        status,
        duration_ms: None,
    }
}

#[test]
fn activity_keeps_the_latest_200_and_one_line_per_request() {
    let (broker, _) = broker();
    broker.activity(entry("q", Status::Running));
    assert_eq!(broker.running(), [("s".to_string(), "q".to_string())]);
    broker.activity(entry("q", Status::Ok));
    assert_eq!(broker.history().len(), 1);
    assert!(broker.running().is_empty());
    for i in 0..300 {
        broker.activity(entry(&i.to_string(), Status::Ok));
    }
    let kept = broker.history();
    assert_eq!(kept.len(), 200);
    assert_eq!(kept.last().unwrap().id, "299");
    let _ = Duration::ZERO;
}

#[test]
fn a_running_query_is_never_pushed_off_the_list() {
    let (broker, _) = broker();
    broker.activity(entry("long", Status::Running));
    for i in 0..300 {
        broker.activity(entry(&i.to_string(), Status::Ok));
    }
    assert_eq!(broker.running(), [("s".to_string(), "long".to_string())]);
    assert_eq!(broker.history().len(), 200);
}

#[tokio::test]
async fn a_request_given_up_on_leaves_the_list() {
    let (broker, _) = broker();
    let asking = ask(&broker, request("a", "shop", false)).await;
    asking.abort();
    let _ = asking.await;
    assert!(broker.waiting().is_empty());
}

#[tokio::test]
async fn a_session_grant_ends_when_the_source_changes() {
    let (broker, _) = broker();
    let asking = ask(&broker, request("a", "shop", false)).await;
    broker.decide(&first(&broker), Answer::Session);
    asking.await.unwrap();
    let mut moved = request("a", "shop", false);
    moved.settings = "elsewhere".into();
    let again = ask(&broker, moved).await;
    assert!(!again.is_finished());
}
