use super::*;

#[test]
fn a_crash_is_recorded_with_its_place_and_the_log_stays_small() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crash.log");
    record(&path, "9.8.7", "src/a.rs:1:2").unwrap();
    record(&path, "9.8.7", "src/b.rs:3:4").unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].ends_with("src/a.rs:1:2") && lines[0].contains("RecordPro 9.8.7 "));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    for _ in 0..3000 {
        record(&path, "9.8.7", "src/c.rs:5:6").unwrap();
    }
    assert!(std::fs::metadata(&path).unwrap().len() <= MAX_BYTES + 200);
}

#[test]
fn a_panic_writes_the_place_and_not_the_message() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crash.log");
    install(path.clone(), "9.8.7".into());
    let _ = std::panic::catch_unwind(|| panic!("password=hunter2"));
    let _ = std::panic::take_hook();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("crashlog.rs:"), "{text}");
    assert!(!text.contains("hunter2"), "{text}");
}
