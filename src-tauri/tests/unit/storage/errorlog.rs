use super::*;

fn written(run: impl FnOnce(&ErrorLog)) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("errors.log");
    run(&ErrorLog::new(path.clone(), "9.8.7".into()));
    std::fs::read_to_string(&path).unwrap()
}

#[test]
fn a_cause_is_named_but_the_message_is_not_kept() {
    let text = written(|log| {
        let error = AppError::Tunnel("bob@db.internal: Permission denied (publickey).".into());
        log.connection_failed("connect", Driver::Redis, &error);
    });
    assert!(
        text.ends_with("RecordPro 9.8.7 connect redis failed: SSH tunnel, sign-in\n"),
        "{text}"
    );
    assert!(
        !text.contains("bob") && !text.contains("internal"),
        "{text}"
    );
}

#[test]
fn what_the_page_sends_is_checked_before_it_is_written() {
    let text = written(|log| {
        log.screen_failed("draw", "TypeError", "index-abc.js:40:1234");
        log.screen_failed(
            "anything\nelse",
            "no such row: bob@example.com",
            "a b\nforged line",
        );
    });
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].ends_with("draw error: TypeError at index-abc.js:40:1234"));
    assert!(
        lines[1].ends_with("screen error: Error at unknown place"),
        "{text}"
    );
}
