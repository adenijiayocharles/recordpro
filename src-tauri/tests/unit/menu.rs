use super::*;

#[test]
fn the_app_is_always_named_recordpro_with_those_capitals() {
    assert_eq!(APP_NAME, "RecordPro");
}

#[test]
fn menu_ids_are_distinct_and_plain() {
    let mut seen = std::collections::HashSet::new();
    for id in IDS {
        assert!(seen.insert(id), "{id} is listed twice");
        assert!(
            id.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
            "{id}"
        );
    }
}

#[test]
fn the_product_name_in_the_config_matches() {
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    assert_eq!(conf["productName"], APP_NAME);
}
