use serde_json::Value;

/// The window may open and save files through the system dialog and call
/// the app's own commands; nothing else (no shell, fs, opener, http).
#[test]
fn the_window_gets_only_the_permissions_it_uses() {
    let cap: Value =
        serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap();
    let granted: Vec<&str> = cap["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(
        granted,
        ["core:default", "dialog:allow-open", "dialog:allow-save"]
    );
}
