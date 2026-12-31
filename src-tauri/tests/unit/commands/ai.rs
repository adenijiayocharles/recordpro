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
                settings: String::new(),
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

#[tokio::test]
async fn the_window_hears_of_both_switches_and_stopping_works_without_the_file() {
    let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = changes.clone();
    let broker = Arc::new(Broker::new(Box::new(move || {
        seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    })));
    let dir = tempfile::tempdir().unwrap();
    let hub = AiHub::new(dir.path().into(), broker.clone());
    hub.stop(false).await.unwrap();
    assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 1);

    // The flag cannot be written here; what waits is refused all the same.
    let hub = AiHub::new(dir.path().join("missing"), broker.clone());
    let asking = tokio::spawn(async move {
        broker
            .approve(ApprovalRequest {
                session: "a".into(),
                client: "c".into(),
                source_id: "s".into(),
                source: "shop".into(),
                production: false,
                sql: "SELECT 1".into(),
                settings: String::new(),
            })
            .await
    });
    while hub.state().waiting.is_empty() {
        tokio::task::yield_now().await;
    }
    assert!(hub.stop(true).await.is_err());
    assert_eq!(asking.await.unwrap(), Decision::Refuse);
}

#[test]
fn a_temporary_copy_of_the_app_gives_no_path_to_set_up() {
    let temporary =
        "/private/var/folders/x/T/AppTranslocation/1A2B/d/RecordPro.app/Contents/MacOS/recordpro";
    let why = lasting(std::path::Path::new(temporary))
        .unwrap_err()
        .to_string();
    assert!(why.contains("Applications"), "{why}");
    for kept in [
        "/Applications/RecordPro.app/Contents/MacOS/recordpro",
        "/Volumes/Tools/RecordPro.app/Contents/MacOS/recordpro",
        r"C:\Program Files\RecordPro\recordpro.exe",
    ] {
        assert_eq!(lasting(std::path::Path::new(kept)).unwrap(), kept);
    }
}
