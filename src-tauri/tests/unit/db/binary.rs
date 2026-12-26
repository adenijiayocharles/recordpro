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
