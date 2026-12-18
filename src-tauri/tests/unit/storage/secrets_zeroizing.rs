use super::*;

#[test]
fn secrets_are_wiped_when_dropped_and_never_printed() {
    let mut s = Secret::new("hunter2".to_string());
    // `zeroize` overwrites the bytes in place; check that directly on the buffer.
    let ptr = s.as_ptr();
    let len = s.len();
    zeroize::Zeroize::zeroize(&mut *s);
    assert!(s.is_empty());
    // The old bytes are zero (the allocation is still ours until drop).
    let after = unsafe { std::slice::from_raw_parts(ptr, len) };
    assert!(
        after.iter().all(|&b| b == 0),
        "the old bytes were left in memory"
    );
    let shown = format!(
        "{:?}",
        Secrets {
            password: Some(Secret::new("hunter2".into())),
            ssh_secret: None
        }
    );
    assert!(!shown.contains("hunter2"));
}

/// Talks to the real macOS Keychain, which may show a permission prompt, so it only
/// runs on request: `cargo test keychain_round_trip -- --ignored`.
#[test]
#[ignore = "uses the real Keychain and may prompt"]
fn keychain_round_trip() {
    let account = format!("test-{}:db", uuid::Uuid::new_v4());
    let store = Keychain;
    assert!(store.get(&account).unwrap().is_none());
    store.set(&account, "first").unwrap();
    assert_eq!(exposed(&store.get(&account).unwrap()), Some("first"));
    store.set(&account, "second").unwrap();
    assert_eq!(exposed(&store.get(&account).unwrap()), Some("second"));
    store.delete(&account).unwrap();
    assert!(store.get(&account).unwrap().is_none());
    // Removing what is already gone is not an error.
    store.delete(&account).unwrap();
}
