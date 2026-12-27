use super::*;

#[test]
fn a_long_value_keeps_only_its_length() {
    assert_eq!(
        cell(&[1, 171], Some(2)),
        json!({"$binary": 2, "$hex": "01AB"})
    );
    let cut = cell(&[1, 171], Some(1));
    assert_eq!(parts(&cut), Some((2, None)));
    assert_eq!(cut, cell(&[1, 171], Some(1)));
    assert_ne!(
        cut,
        cell(&[1, 172], Some(1)),
        "other bytes of the same length"
    );
    assert_eq!(parts(&json!({"$binary": 2})), Some((2, None)));
    assert_eq!(parts(&json!("<binary 2 bytes>")), None);
}

#[test]
fn only_whole_hex_becomes_a_literal() {
    assert_eq!(literal(Driver::Mysql, "01ab").unwrap(), "X'01ab'");
    assert_eq!(literal(Driver::Sqlite, "").unwrap(), "X''");
    for bad in ["1", "0g", "00'; DROP TABLE t; --", "é"] {
        assert_eq!(literal(Driver::Sqlite, bad), None, "{bad}");
    }
    assert_eq!(literal(Driver::Postgres, "00"), None);
}

#[test]
fn a_page_within_the_budget_is_left_alone() {
    let mut rows = vec![vec![json!("x".repeat(2_000_000)), json!(1)]];
    let before = rows.clone();
    cut_to_fit(&mut rows, 3_000_000);
    assert_eq!(rows, before);
}

#[test]
fn a_page_over_the_budget_loses_only_its_largest_values() {
    let large = "é".repeat(1_000_000);
    let bytes = cell(&[7u8; 5_000], None);
    let mut rows = vec![vec![json!(large), json!("short"), bytes.clone()]; 3];
    cut_to_fit(&mut rows, 100_000);
    for row in &rows {
        assert_eq!(row[0]["$binary"], json!(2_000_000));
        assert_eq!(row[0]["$text"], json!(true));
        assert_eq!(parts(&row[0]), Some((2_000_000, None)));
        assert_eq!(row[1], json!("short"));
        assert_eq!(row[2], bytes);
    }
}

#[test]
fn a_cut_value_is_known_again_and_a_changed_one_is_not() {
    let mut rows = vec![vec![json!("a".repeat(5_000)), cell(&[1u8; 5_000], None)]];
    cut_to_fit(&mut rows, 100);
    let (text, bytes) = (&rows[0][0], &rows[0][1]);
    assert!(unchanged(text, &json!("a".repeat(5_000))));
    assert!(!unchanged(text, &json!("b".repeat(5_000))));
    assert!(unchanged(bytes, &cell(&[1u8; 5_000], None)));
    assert!(!unchanged(bytes, &cell(&[2u8; 5_000], None)));
}
