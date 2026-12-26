//! A statement as words and brackets, with comments and quoted text read the
//! way the database reads them, so that a word inside them is never taken for
//! part of the statement. It is not a parser: it only serves questions about
//! which words a statement contains and how deeply they are nested.

use crate::connection::config::Driver;

#[derive(Debug, PartialEq)]
pub enum Token {
    /// Upper-cased. Numbers count as words.
    Word(String),
    Open,
    Close,
    /// A string (including `$tag$ … $tag$`) or a quoted name.
    Quoted,
    /// The start of MySQL's `/*! … */`: the server runs or skips what follows
    /// depending on its version, so neither reading can be relied on.
    Conditional,
    Other,
}

/// The statements of a script, split at the `;` that the database would see.
pub fn statements(driver: Driver, sql: &str) -> Vec<Vec<Token>> {
    let chars: Vec<char> = sql.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mysql = driver == Driver::Mysql;
    let postgres = driver == Driver::Postgres;
    let mut all = Vec::new();
    let mut now = Vec::new();
    let mut i = 0;
    // Inside MySQL's `/*! … */`, which the server runs.
    let mut executable = false;
    while i < chars.len() {
        let c = chars[i];
        let line_comment =
            (c == '-' && at(i + 1) == '-' && (!mysql || at(i + 2) <= ' ')) || (mysql && c == '#');
        if line_comment {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if mysql
            && c == '/'
            && at(i + 1) == '*'
            && (at(i + 2) == '!' || at(i + 2) == 'M' && at(i + 3) == '!')
        {
            executable = true;
            now.push(Token::Conditional);
            i += if at(i + 2) == 'M' { 4 } else { 3 };
            while at(i).is_ascii_digit() {
                i += 1;
            }
        } else if executable && c == '*' && at(i + 1) == '/' {
            executable = false;
            i += 2;
        } else if c == '/' && at(i + 1) == '*' {
            let mut depth = 1;
            i += 2;
            while i < chars.len() && depth > 0 {
                if chars[i] == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    i += 2;
                } else if postgres && chars[i] == '/' && at(i + 1) == '*' {
                    depth += 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if c == '\''
            || c == '"'
            || (c == '`' && !postgres)
            || (c == '[' && driver == Driver::Sqlite)
        {
            let end = if c == '[' { ']' } else { c };
            // PostgreSQL reads backslashes only in E'…'.
            let escapes = (mysql && c != '`')
                || (postgres
                    && c == '\''
                    && i > 0
                    && matches!(chars[i - 1], 'e' | 'E')
                    && (i < 2 || !is_word(chars[i - 2])));
            i += 1;
            while i < chars.len() {
                if escapes && chars[i] == '\\' {
                    i += 2;
                } else if chars[i] != end {
                    i += 1;
                } else if at(i + 1) == end && end != ']' {
                    i += 2;
                } else {
                    i += 1;
                    break;
                }
            }
            now.push(Token::Quoted);
        } else if let Some((tag, body_at)) = (postgres && c == '$')
            .then(|| dollar_tag(&chars, i))
            .flatten()
        {
            let mut end = body_at;
            while end < chars.len() && !chars[end..].starts_with(&tag) {
                end += 1;
            }
            now.push(Token::Quoted);
            i = end + tag.len();
        } else if is_word(c) {
            let from = i;
            while is_word(at(i)) || at(i) == '$' {
                i += 1;
            }
            now.push(Token::Word(
                chars[from..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_uppercase(),
            ));
        } else {
            match c {
                ';' => all.push(std::mem::take(&mut now)),
                '(' => now.push(Token::Open),
                ')' => now.push(Token::Close),
                c if c.is_whitespace() => {}
                _ => now.push(Token::Other),
            }
            i += 1;
        }
    }
    all.push(now);
    all.retain(|s| !s.is_empty());
    all
}

/// The `$tag$` starting at `i`, and where its body begins. `$1` is not one.
fn dollar_tag(chars: &[char], i: usize) -> Option<(Vec<char>, usize)> {
    let mut j = i + 1;
    while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
        if j == i + 1 && chars[j].is_ascii_digit() {
            return None;
        }
        j += 1;
    }
    (chars.get(j) == Some(&'$')).then(|| (chars[i..=j].to_vec(), j + 1))
}
