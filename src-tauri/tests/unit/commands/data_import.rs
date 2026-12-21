use super::*;

/// A file in a fresh folder whose name does not start with a dot, which the readers refuse.
struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn csv_file(name: &str, bytes: &[u8]) -> (Scratch, String) {
    let dir = std::env::temp_dir().join(format!("rp-cmd-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    (Scratch(dir), path.to_string_lossy().into_owned())
}

#[test]
fn a_delimiter_must_be_one_character_and_a_backslash_t_means_tab() {
    let (_d, path) = csv_file("a.csv", b"x\ty\n1\t2\n");
    let tab = read_csv_now(&path, Some("\\t")).unwrap();
    assert_eq!(tab.delimiter, '\t');
    assert_eq!(tab.headers, ["x", "y"]);
    // Blank means "work it out from the file".
    assert_eq!(read_csv_now(&path, Some("")).unwrap().delimiter, '\t');
    assert_eq!(read_csv_now(&path, None).unwrap().delimiter, '\t');
    assert!(read_csv_now(&path, Some(";;")).is_err());
    assert!(read_csv_now(&path, Some("é")).is_err());
}

#[test]
fn a_file_that_is_not_a_data_file_is_refused_before_it_is_read() {
    let (_d, path) = csv_file("key.pem", b"-----BEGIN PRIVATE KEY-----");
    assert!(read_csv_now(&path, None).is_err());
    assert!(read_csv_now("/definitely/not/here.csv", None).is_err());
}

#[tokio::test]
async fn the_csv_reader_runs_through_the_async_wrapper() {
    let (_d, path) = csv_file("b.csv", "name\ncaf\u{e9}\n".as_bytes());
    let parsed = read_csv(path, None).await.unwrap();
    assert_eq!(parsed.rows, [["café"]]);
}
