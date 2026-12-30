use super::*;
use crate::mcp::service::{ApprovalRequest, Approver, Decision};

fn hub(dir: &std::path::Path) -> AiHub {
    AiHub::new(dir.into(), Arc::new(Broker::new(Box::new(|| {}))))
}

#[tokio::test]
async fn stopping_refuses_what_waits_and_stays_until_turned_back_on() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(dir.path());
    assert!(!hub.state().stopped);
    let broker = hub.broker.clone();
    let asking = tokio::spawn(async move {
        broker
            .approve(ApprovalRequest {
                session: "a".into(),
                client: "c".into(),
                source_id: "s".into(),
                source: "shop".into(),
                production: false,
                sql: "SELECT 1".into(),
            })
            .await
    });
    while hub.state().waiting.is_empty() {
        tokio::task::yield_now().await;
    }
    hub.stop(true).await.unwrap();
    assert_eq!(asking.await.unwrap(), Decision::Refuse);
    assert!(hub.state().stopped);
    assert!(crate::mcp::paths::stopped(dir.path()));
    hub.stop(false).await.unwrap();
    // Twice is not an error.
    hub.stop(false).await.unwrap();
    assert!(!hub.state().stopped);
}
