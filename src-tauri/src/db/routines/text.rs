//! Checking the text of a routine before it is sent to the server.

use std::ops::Range;

use super::RoutineKind;
use crate::connection::config::Driver;
use crate::db::drivers::mysql::quote_ident;
use crate::db::words::{self, Token};
use crate::error::{AppError, AppResult};

/// What the first line of a `CREATE PROCEDURE` or `CREATE FUNCTION` says.
#[derive(Debug)]
pub struct Header {
    pub kind: RoutineKind,
    pub schema: Option<String>,
    pub name: String,
    /// Where the name is written, quotes included.
    pub name_span: Range<usize>,
    /// Just past the word CREATE.
    pub create_end: usize,
}

/// The header of `sql`, which must be one statement that creates a routine.
///
/// sqlx runs several statements sent together, and a routine body is full of
/// `;`, so this is what keeps text after the routine from running with it. When
/// in doubt it refuses.
pub fn check_routine(sql: &str) -> AppResult<Header> {
    // The server may run or skip these by its version, so they cannot be read.
    if sql.contains("/*!") || sql.contains("/*M!") {
        return Err(refused(
            "Remove the /*! */ comment: what it holds cannot be checked",
        ));
    }
    let header = header(sql)?;
    one_statement(sql)?;
    Ok(header)
}

/// `sql` with the routine called `name` instead.
pub fn with_name(sql: &str, header: &Header, name: &str) -> String {
    let mut out = sql.to_string();
    out.replace_range(header.name_span.clone(), &quote_ident(name));
    out
}

/// `sql` as `CREATE OR REPLACE`, which MariaDB takes.
pub fn or_replace(sql: &str, header: &Header) -> String {
    let mut out = sql.to_string();
    out.insert_str(header.create_end, " OR REPLACE");
    out
}

fn refused(why: &str) -> AppError {
    AppError::Invalid(why.into())
}

fn one_statement(sql: &str) -> AppResult<()> {
    const ONE: &str = "Only the routine itself can be here. Put a body of several statements between BEGIN and END, and remove anything after it";
    let statements = words::statements(Driver::Mysql, sql);
    let mut depth = 0i32;
    for (i, tokens) in statements.iter().enumerate() {
        let mut ends_block = false;
        for (j, token) in tokens.iter().enumerate() {
            let Token::Word(word) = token else {
                ends_block = false;
                continue;
            };
            match word.as_str() {
                "BEGIN" => depth += 1,
                // `END CASE` names what it closes, and opens nothing.
                "CASE" if !ends_block => depth += 1,
                "END" => {
                    let next = tokens.get(j + 1);
                    let other = matches!(next, Some(Token::Word(w)) if matches!(w.as_str(), "IF" | "LOOP" | "WHILE" | "REPEAT"));
                    if !other {
                        depth -= 1;
                    }
                }
                _ => {}
            }
            ends_block = word == "END";
            if depth < 0 {
                return Err(refused(ONE));
            }
        }
        if depth == 0 && i + 1 < statements.len() {
            return Err(refused(ONE));
        }
    }
    if depth != 0 {
        return Err(refused("A BEGIN or CASE has no matching END"));
    }
    Ok(())
}

/// A word or a quoted name, and where it is written.
struct Part {
    text: String,
    quoted: bool,
    span: Range<usize>,
}

impl Part {
    fn is(&self, word: &str) -> bool {
        !self.quoted && self.text.eq_ignore_ascii_case(word)
    }
}

/// Reads the start of a statement, a part at a time.
struct Reader<'a> {
    sql: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn rest(&self) -> &str {
        &self.sql[self.at..]
    }

    fn skip_blanks(&mut self) {
        loop {
            let rest = self.rest();
            let line = rest.starts_with('#')
                || (rest.starts_with("--") && rest[2..].chars().next().is_none_or(|c| c <= ' '));
            let length = if line {
                rest.find('\n').unwrap_or(rest.len())
            } else if rest.starts_with("/*") {
                rest[2..].find("*/").map_or(rest.len(), |end| end + 4)
            } else {
                rest.len() - rest.trim_start().len()
            };
            if length == 0 {
                return;
            }
            self.at += length;
        }
    }

    fn symbol(&mut self, symbol: char) -> bool {
        self.skip_blanks();
        let found = self.rest().starts_with(symbol);
        if found {
            self.at += symbol.len_utf8();
        }
        found
    }

    fn part(&mut self) -> Option<Part> {
        self.skip_blanks();
        let from = self.at;
        let first = self.rest().chars().next()?;
        if matches!(first, '`' | '\'' | '"') {
            let mut text = String::new();
            let mut chars = self.rest().char_indices().skip(1).peekable();
            while let Some((i, c)) = chars.next() {
                if c != first {
                    text.push(c);
                } else if chars.peek().is_some_and(|(_, next)| *next == first) {
                    chars.next();
                    text.push(c);
                } else {
                    self.at += i + 1;
                    return Some(Part {
                        text,
                        quoted: true,
                        span: from..self.at,
                    });
                }
            }
            return None;
        }
        let length = self
            .rest()
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .unwrap_or(self.rest().len());
        if length == 0 {
            return None;
        }
        self.at += length;
        Some(Part {
            text: self.sql[from..self.at].to_string(),
            quoted: false,
            span: from..self.at,
        })
    }
}

fn header(sql: &str) -> AppResult<Header> {
    let not_one =
        || refused("This has to start with CREATE PROCEDURE or CREATE FUNCTION and a name");
    let mut r = Reader { sql, at: 0 };
    let create = r.part().filter(|p| p.is("CREATE")).ok_or_else(not_one)?;
    let mut word = r.part().ok_or_else(not_one)?;
    if word.is("DEFINER") {
        if !r.symbol('=') {
            return Err(not_one());
        }
        let user = r.part().ok_or_else(not_one)?;
        if r.symbol('@') {
            // A host may be written bare, with dots or `%` in it.
            r.skip_blanks();
            if r.rest().starts_with(['`', '\'', '"']) {
                r.part().ok_or_else(not_one)?;
            } else {
                r.at += r.rest().find(char::is_whitespace).unwrap_or(r.rest().len());
            }
        } else if user.is("CURRENT_USER") && r.symbol('(') && !r.symbol(')') {
            return Err(not_one());
        }
        word = r.part().ok_or_else(not_one)?;
    }
    let kind = if word.is("PROCEDURE") {
        RoutineKind::Procedure
    } else if word.is("FUNCTION") {
        RoutineKind::Function
    } else {
        return Err(not_one());
    };
    let mut name = r.part().ok_or_else(not_one)?;
    let mut schema = None;
    if r.symbol('.') {
        schema = Some(name.text);
        name = r.part().ok_or_else(not_one)?;
    }
    // Also turns away `IF NOT EXISTS`, which would let a save do nothing.
    if !r.symbol('(') {
        return Err(not_one());
    }
    Ok(Header {
        kind,
        schema,
        name: name.text,
        name_span: name.span,
        create_end: create.span.end,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/db/routines/text.rs"]
mod tests;
