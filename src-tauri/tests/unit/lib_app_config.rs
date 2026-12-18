use serde_json::Value;

fn conf() -> Value {
    serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap()
}

fn policy(key: &str) -> String {
    conf()["app"]["security"][key]
        .as_str()
        .unwrap_or_else(|| panic!("app.security.{key} must be a policy string"))
        .to_string()
}

/// The policy is the main defence if script ever reaches the webview, so
/// it must exist and must not allow script from anywhere else.
#[test]
fn the_content_security_policy_is_set_and_strict() {
    for key in ["csp", "devCsp"] {
        let csp = policy(key);
        assert!(csp.contains("default-src 'self'"), "{key}: {csp}");
        assert!(!csp.contains("unsafe-eval"), "{key}: {csp}");
        assert!(
            !csp.contains("https:") && !csp.contains(" *"),
            "{key}: {csp}"
        );
        assert!(csp.contains("object-src 'none'"), "{key}: {csp}");
        assert!(csp.contains("frame-src 'none'"), "{key}: {csp}");
    }
    // Inline script is only for the dev server's refresh preamble.
    let csp = policy("csp");
    let script = csp
        .split(';')
        .find(|d| d.trim().starts_with("script-src"))
        .unwrap();
    assert!(!script.contains("unsafe-inline"), "{script}");
}
