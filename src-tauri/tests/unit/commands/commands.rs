use super::*;

#[tokio::test]
async fn blocking_runs_work_off_the_async_threads_and_passes_errors_on() {
    let thread = blocking(|| Ok(std::thread::current().id())).await.unwrap();
    assert_ne!(thread, std::thread::current().id());
    let err = blocking::<()>(|| Err(AppError::Invalid("nope".into())))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("nope"));
    let panicked = blocking::<()>(|| panic!("boom")).await;
    assert!(panicked.is_err());
}
