use super::*;

#[test]
fn data_dir_matches_the_app_identifier() {
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../../../tauri.conf.json")).unwrap();
    let name = data_dir()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    // Tests are a debug build, which keeps its data apart.
    assert_eq!(
        name,
        format!("{}.dev", conf["identifier"].as_str().unwrap())
    );
    assert!(data_dir().is_absolute());
}
