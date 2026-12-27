use super::*;

/// The app refuses hidden folders, which `tempdir()` would make.
fn folder() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("rp-export-")
        .tempdir()
        .unwrap()
}

fn files(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn output(dir: &std::path::Path, overwrite: bool, cancel: Arc<AtomicBool>) -> Output {
    let path = dir.join("out.sql");
    Output::create(path.to_str().unwrap(), overwrite, cancel, Box::new(|_| {})).unwrap()
}

#[test]
fn cancel_leaves_nothing() {
    let dir = folder();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut out = output(dir.path(), false, cancel.clone());
    out.write("one").unwrap();
    cancel.store(true, Ordering::SeqCst);
    let err = out.write("two").unwrap_err();
    assert!(err.to_string().contains("Export cancelled"), "{err}");
    drop(out);
    assert!(files(dir.path()).is_empty(), "{:?}", files(dir.path()));
}

#[test]
fn failure_keeps_an_existing_file() {
    let dir = folder();
    std::fs::write(dir.path().join("out.sql"), "old").unwrap();
    let mut out = output(dir.path(), true, Arc::default());
    out.write("new and half done").unwrap();
    drop(out);
    assert_eq!(files(dir.path()), ["out.sql"]);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.sql")).unwrap(),
        "old"
    );
}

#[test]
fn finish_reports_bytes_and_progress_names_the_object() {
    let dir = folder();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let path = dir.path().join("out.sql");
    let mut out = Output::create(
        path.to_str().unwrap(),
        false,
        Arc::default(),
        Box::new(move |p: Progress| log.lock().unwrap().push((p.object, p.bytes))),
    )
    .unwrap();
    out.object("users");
    out.write("héllo").unwrap();
    out.object("orders");
    let (written, bytes) = out.finish().unwrap();
    assert_eq!(bytes, 6);
    assert_eq!(std::fs::read_to_string(written).unwrap(), "héllo");
    assert_eq!(
        *seen.lock().unwrap(),
        [("users".to_string(), 0), ("orders".to_string(), 6)]
    );
}
