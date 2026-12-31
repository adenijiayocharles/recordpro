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

/// An assistant chooses what its server is started with, and the folder must
/// not then depend on where it was started.
#[test]
fn data_dir_is_found_without_a_home_variable() {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let kept = std::env::var_os(name);
    // SAFETY: tests run one at a time (`.cargo/config.toml`).
    unsafe { std::env::remove_var(name) };
    let dir = data_dir();
    if let Some(kept) = kept {
        // SAFETY: as above.
        unsafe { std::env::set_var(name, kept) };
    }
    assert!(dir.is_absolute(), "{dir:?}");
}
