use serde_json::Value;

/// The window may open and save files through the system dialog, call the
/// app's own commands, and check for, install and restart into an update
/// (the updater checks the download's signature itself); nothing else (no
/// shell, fs, opener, http).
#[test]
fn the_window_gets_only_the_permissions_it_uses() {
    let cap: Value = serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap();
    let granted: Vec<&str> = cap["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(
        granted,
        [
            "core:default",
            // Closing the window after asking about unsaved work.
            "core:window:allow-destroy",
            // The Interface size setting and the View menu's zoom.
            "core:webview:allow-set-webview-zoom",
            "dialog:allow-open",
            "dialog:allow-save",
            "updater:allow-check",
            // Apart, so that on Windows the installer waits for the unsaved-work question.
            "updater:allow-download",
            "updater:allow-install",
            "updater:allow-download-and-install",
            "process:allow-restart",
        ]
    );
}
