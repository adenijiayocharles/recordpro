//! Work out where in a statement an error is. PostgreSQL says so itself; MySQL
//! and SQLite only quote the text near the error, so the position is found by
//! looking for that text in the statement.

/// UTF-16 offset of the character at `char_index`, because the editor counts
/// in UTF-16 units while databases count characters.
pub fn utf16_offset(sql: &str, char_index: usize) -> usize {
    sql.chars().take(char_index).map(char::len_utf16).sum()
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// UTF-16 offset of the first place `needle` appears in `sql` as a whole word
/// (or as a quoted/dotted name), ignoring case.
pub fn locate(sql: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let hay = sql.to_lowercase();
    let n = needle.to_lowercase();
    // Lowercasing can change byte lengths for a few scripts; fall back to the
    // original if the two strings no longer line up.
    let (hay, n) = if hay.len() == sql.len() {
        (hay, n)
    } else {
        (sql.to_string(), needle.to_string())
    };
    let mut from = 0;
    while let Some(rel) = hay[from..].find(&n) {
        let start = from + rel;
        let end = start + n.len();
        let before_ok = hay[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_word_char(c));
        let after_ok = hay[end..].chars().next().is_none_or(|c| !is_word_char(c));
        if (before_ok && after_ok) || !n.chars().next().is_some_and(is_word_char) {
            return Some(utf16_len(&sql[..start]));
        }
        from = start + n.chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// SQLite: `near "NUL": syntax error`, `no such table: x`, `no such column: x`.
pub fn sqlite_position(message: &str, sql: &str) -> Option<usize> {
    if let Some(rest) = message.strip_prefix("near \"") {
        let token = rest.split("\":").next()?;
        return locate(sql, token);
    }
    for prefix in [
        "no such table: ",
        "no such column: ",
        "no such function: ",
        "no such index: ",
    ] {
        if let Some(name) = message.strip_prefix(prefix) {
            // `main.x` is reported with its schema; the statement may not repeat it.
            let bare = name.rsplit('.').next().unwrap_or(name);
            return locate(sql, bare);
        }
    }
    if message.starts_with("incomplete input") {
        return Some(utf16_len(sql.trim_end()));
    }
    None
}

/// MySQL: `... near 'NUL' at line 4`, `Unknown column 'x' in 'field list'`,
/// `Table 'db.t' doesn't exist`.
pub fn mysql_position(message: &str, sql: &str) -> Option<usize> {
    if let Some(start) = message.find("near '") {
        let after = &message[start + "near '".len()..];
        let end = after.rfind("' at line ")?;
        let near = &after[..end];
        let line: usize = after[end + "' at line ".len()..]
            .trim()
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()?;
        if near.is_empty() {
            return Some(utf16_len(sql.trim_end()));
        }
        // Several places may match; the right one is on the reported line.
        let mut from = 0;
        let mut first = None;
        while let Some(rel) = sql[from..].find(near) {
            let at = from + rel;
            first.get_or_insert(at);
            if sql[..at].matches('\n').count() + 1 == line {
                return Some(utf16_len(&sql[..at]));
            }
            from = at + near.chars().next().map_or(1, char::len_utf8);
        }
        return first.map(|at| utf16_len(&sql[..at]));
    }
    for prefix in ["Unknown column '", "Table '"] {
        if let Some(rest) = message.strip_prefix(prefix) {
            let name = rest.split('\'').next()?;
            let bare = name.rsplit('.').next().unwrap_or(name);
            return locate(sql, bare);
        }
    }
    None
}

#[cfg(test)]
#[path = "../../tests/unit/db/query_error.rs"]
mod tests;
