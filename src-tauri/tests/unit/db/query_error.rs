use super::*;

#[test]
fn utf16_offsets_count_surrogate_pairs() {
    assert_eq!(utf16_offset("abc", 2), 2);
    // An emoji is one character but two UTF-16 units.
    assert_eq!(utf16_offset("a😀b", 2), 3);
    assert_eq!(utf16_offset("ab", 99), 2);
}

#[test]
fn locate_finds_whole_words_only() {
    assert_eq!(locate("SELECT NULL, NUL", "nul"), Some(13));
    assert_eq!(locate("SELECT 1", "x"), None);
    assert_eq!(locate("SELECT 1", ""), None);
    assert_eq!(locate("select ünï from t", "ünï"), Some(7));
    assert_eq!(locate("select 😀 from orders", "orders"), Some(15));
}

#[test]
fn sqlite_syntax_error_points_at_the_near_token() {
    let sql = "SELECT *\nFROM t\nWHERE x IS NUL";
    assert_eq!(
        sqlite_position("near \"NUL\": syntax error", sql),
        Some(sql.rfind("NUL").unwrap())
    );
    assert_eq!(
        sqlite_position("no such table: main.orders", "SELECT * FROM orders"),
        Some(14)
    );
    assert_eq!(
        sqlite_position("no such column: zip", "SELECT zip FROM t"),
        Some(7)
    );
    assert_eq!(
        sqlite_position("incomplete input", "SELECT 1 FROM  "),
        Some(13)
    );
    assert_eq!(sqlite_position("something else", "SELECT 1"), None);
}

#[test]
fn mysql_syntax_error_uses_the_line_to_choose_between_matches() {
    let sql = "SELECT NUL\nFROM t\nWHERE x IS NUL";
    let msg = "You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'NUL' at line 3";
    assert_eq!(mysql_position(msg, sql), Some(sql.rfind("NUL").unwrap()));
    let msg1 = msg.replace("line 3", "line 1");
    assert_eq!(mysql_position(&msg1, sql), Some(7));
}

#[test]
fn mysql_end_of_input_points_past_the_text() {
    let msg = "You have an error in your SQL syntax; ... near '' at line 1";
    assert_eq!(mysql_position(msg, "SELECT * FROM  "), Some(13));
}

#[test]
fn mysql_unknown_names_are_located() {
    assert_eq!(
        mysql_position("Unknown column 'zip' in 'field list'", "SELECT zip FROM t"),
        Some(7)
    );
    assert_eq!(
        mysql_position("Table 'shop.orders' doesn't exist", "SELECT * FROM orders"),
        Some(14)
    );
    assert_eq!(mysql_position("Duplicate entry", "x"), None);
}
