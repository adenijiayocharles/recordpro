use std::ops::Range;

use super::RoutineKind;
use crate::db::drivers::mysql::quote_ident;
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

/// The header of `sql`, which must be one statement that creates a routine,
/// read the way a session in `sql_mode` reads it.
///
/// sqlx runs several statements sent together, and a routine body is full of
/// `;`, so this is what keeps text after the routine from running with it. When
/// in doubt it refuses.
pub fn check_routine(sql: &str, sql_mode: &str) -> AppResult<Header> {
    // The server may run or skip these by its version, so they cannot be read.
    if sql.contains("/*!") || sql.contains("/*M!") {
        return Err(refused(
            "Remove the /*! */ comment: what it holds cannot be checked",
        ));
    }
    let mode = |name: &str| {
        sql_mode
            .split(',')
            .any(|m| m.trim().eq_ignore_ascii_case(name))
    };
    // MariaDB's Oracle mode writes blocks in another way altogether.
    if mode("ORACLE") {
        return Err(refused(
            "Routines written in ORACLE mode cannot be saved here",
        ));
    }
    let single = !mode("NO_BACKSLASH_ESCAPES");
    let double = single && !mode("ANSI_QUOTES") && !mode("ANSI");
    let tokens = tokens(sql, single, double)?;
    let mut r = Reader {
        tokens: &tokens,
        at: 0,
    };
    let header = header(&mut r)?;
    body(&tokens[r.at..])?;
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

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Word,
    /// A string or a quoted name.
    Quoted,
    Symbol(char),
}

#[derive(Debug)]
struct Token {
    kind: Kind,
    /// As written, without the quotes.
    text: String,
    span: Range<usize>,
}

impl Token {
    fn is(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.text.eq_ignore_ascii_case(word)
    }

    fn one_of(&self, words: &[&str]) -> bool {
        words.iter().any(|w| self.is(w))
    }
}

/// `sql` as words, quoted text and symbols, comments left out. `single` and
/// `double` say whether a backslash escapes inside `'…'` and `"…"`.
fn tokens(sql: &str, single: bool, double: bool) -> AppResult<Vec<Token>> {
    let unclosed = || refused("A quote or comment is not closed");
    // MySQL takes every character past ASCII, spaces among them, as part of a name.
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$' || !c.is_ascii();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = sql[at..].chars().next() {
        let rest = &sql[at..];
        let line_comment = c == '#'
            || (rest.starts_with("--")
                && rest[2..]
                    .chars()
                    .next()
                    .is_none_or(|c| c <= ' ' || c == '\u{7f}'));
        if line_comment {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if let Some(comment) = rest.strip_prefix("/*") {
            at += comment.find("*/").ok_or_else(unclosed)? + 4;
        } else if matches!(c, '`' | '\'' | '"') {
            let escapes = match c {
                '\'' => single,
                '"' => double,
                _ => false,
            };
            let mut text = String::new();
            let mut chars = rest.char_indices().skip(1).peekable();
            let end = loop {
                let (i, inner) = chars.next().ok_or_else(unclosed)?;
                if escapes && inner == '\\' {
                    text.push(chars.next().ok_or_else(unclosed)?.1);
                } else if inner != c {
                    text.push(inner);
                } else if chars.peek().is_some_and(|(_, next)| *next == c) {
                    chars.next();
                    text.push(c);
                } else {
                    break i + 1;
                }
            };
            out.push(Token {
                kind: Kind::Quoted,
                text,
                span: at..at + end,
            });
            at += end;
        } else if is_word(c) {
            let length = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
            out.push(Token {
                kind: Kind::Word,
                text: rest[..length].to_string(),
                span: at..at + length,
            });
            at += length;
        } else {
            // A vertical tab is a space to the server too.
            if !(c.is_ascii_whitespace() || c == '\u{b}') {
                out.push(Token {
                    kind: Kind::Symbol(c),
                    text: c.to_string(),
                    span: at..at + c.len_utf8(),
                });
            }
            at += c.len_utf8();
        }
    }
    Ok(out)
}

struct Reader<'a> {
    tokens: &'a [Token],
    at: usize,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<&'a Token> {
        let token = self.peek();
        self.at += usize::from(token.is_some());
        token
    }

    fn word(&mut self, word: &str) -> bool {
        let found = self.peek().is_some_and(|t| t.is(word));
        self.at += usize::from(found);
        found
    }

    fn symbol(&mut self, symbol: char) -> bool {
        let found = self.peek().is_some_and(|t| t.kind == Kind::Symbol(symbol));
        self.at += usize::from(found);
        found
    }

    /// A word or a quoted name.
    fn name(&mut self) -> Option<&'a Token> {
        let token = self
            .peek()
            .filter(|t| matches!(t.kind, Kind::Word | Kind::Quoted))?;
        self.at += 1;
        Some(token)
    }

    /// Past a `(…)` here, if there is one.
    fn brackets(&mut self) -> bool {
        if !self.symbol('(') {
            return false;
        }
        let mut depth = 1;
        while depth > 0 {
            match self.next().map(|t| t.kind) {
                Some(Kind::Symbol('(')) => depth += 1,
                Some(Kind::Symbol(')')) => depth -= 1,
                Some(_) => {}
                None => return false,
            }
        }
        true
    }

    /// A host written without quotes: names, dots, `-` and `%` with no gaps.
    fn bare_host(&mut self) {
        let mut end = None;
        while let Some(t) = self.peek() {
            let part = t.kind == Kind::Word || matches!(t.kind, Kind::Symbol('.' | '-' | '%'));
            if !part || end.is_some_and(|end| end != t.span.start) {
                return;
            }
            end = Some(t.span.end);
            self.at += 1;
        }
    }
}

/// Reads up to where the body starts.
fn header(r: &mut Reader) -> AppResult<Header> {
    let not_one =
        || refused("This has to start with CREATE PROCEDURE or CREATE FUNCTION and a name");
    let create = r.next().filter(|t| t.is("CREATE")).ok_or_else(not_one)?;
    if r.word("DEFINER") {
        if !r.symbol('=') {
            return Err(not_one());
        }
        let user = r.name().ok_or_else(not_one)?;
        if r.symbol('@') {
            if r.peek().is_some_and(|t| t.kind == Kind::Quoted) {
                r.next();
            } else {
                r.bare_host();
            }
        } else if user.is("CURRENT_USER") {
            r.brackets();
        }
    }
    let kind = if r.word("PROCEDURE") {
        RoutineKind::Procedure
    } else if r.word("FUNCTION") {
        RoutineKind::Function
    } else {
        return Err(not_one());
    };
    let mut name = r.name().ok_or_else(not_one)?;
    let mut schema = None;
    if r.symbol('.') {
        schema = Some(name.text.clone());
        name = r.name().ok_or_else(not_one)?;
    }
    // Also turns away `IF NOT EXISTS`, which would let a save do nothing.
    if !r.brackets() {
        return Err(not_one());
    }
    if kind == RoutineKind::Function && r.word("RETURNS") {
        returns(r);
    }
    characteristics(r);
    Ok(Header {
        kind,
        schema,
        name: name.text.clone(),
        name_span: name.span.clone(),
        create_end: create.span.end,
    })
}

/// Past the type a function returns.
fn returns(r: &mut Reader) {
    r.name();
    r.word("PRECISION");
    r.brackets();
    loop {
        if [
            "UNSIGNED", "SIGNED", "ZEROFILL", "BINARY", "ASCII", "UNICODE",
        ]
        .iter()
        .any(|w| r.word(w))
        {
            continue;
        }
        if r.word("CHARSET") || r.word("COLLATE") {
            r.name();
        } else if r.word("CHARACTER") {
            r.word("SET");
            r.name();
        } else {
            return;
        }
    }
}

fn characteristics(r: &mut Reader) {
    loop {
        if r.word("COMMENT") || r.word("LANGUAGE") {
            r.name();
        } else if r.word("SQL") {
            // SQL SECURITY DEFINER or INVOKER.
            r.word("SECURITY");
            r.name();
        } else if r.word("CONTAINS") || r.word("NO") {
            r.word("SQL");
        } else if r.word("READS") || r.word("MODIFIES") {
            r.word("SQL");
            r.word("DATA");
        } else if !(r.word("NOT") || r.word("DETERMINISTIC")) {
            return;
        }
    }
}

/// Words a statement inside a block can start with. A column called `begin`
/// is never followed by one of them.
const STARTERS: &[&str] = &[
    "ALTER",
    "ANALYZE",
    "BEGIN",
    "CALL",
    "CASE",
    "CLOSE",
    "COMMIT",
    "CREATE",
    "DEALLOCATE",
    "DECLARE",
    "DELETE",
    "DO",
    "DROP",
    "END",
    "EXECUTE",
    "FETCH",
    "FLUSH",
    "GET",
    "GRANT",
    "IF",
    "INSERT",
    "ITERATE",
    "KILL",
    "LEAVE",
    "LOCK",
    "LOOP",
    "OPEN",
    "OPTIMIZE",
    "PREPARE",
    "RELEASE",
    "RENAME",
    "REPEAT",
    "REPLACE",
    "RESET",
    "RESIGNAL",
    "RETURN",
    "REVOKE",
    "ROLLBACK",
    "SAVEPOINT",
    "SELECT",
    "SET",
    "SHOW",
    "SIGNAL",
    "START",
    "TRUNCATE",
    "UNLOCK",
    "UPDATE",
    "VALUES",
    "WHILE",
    "WITH",
];

/// Whether `token`, coming after `statement` so far, is followed by a statement
/// of its own: `IF … THEN`, `WHILE … DO` and so on. The same words used in an
/// expression or as names are not.
fn takes_a_statement(statement: &[Token], token: &Token) -> bool {
    let Some(first) = statement.first() else {
        // `ELSE`, `LOOP` and `REPEAT` that are a statement's first word.
        return token.one_of(&["ELSE", "LOOP", "REPEAT"]);
    };
    // CASE expressions the statement has begun and not ended.
    let cases = statement.iter().fold(0i32, |n, t| {
        n + i32::from(t.is("CASE")) - i32::from(t.is("END"))
    });
    if token.is("THEN") {
        first.one_of(&["IF", "ELSEIF", "WHEN"]) && cases == 0 || first.is("CASE") && cases == 1
    } else if token.is("DO") {
        first.one_of(&["WHILE", "FOR"]) && cases == 0
    } else {
        // A label's colon.
        token.kind == Kind::Symbol(':') && statement.len() == 1
    }
}

/// Whether `statement` is a handler declaration with all its conditions read, so
/// that what comes next is what handles them.
fn handles(statement: &[Token]) -> bool {
    let [declare, action, handler, on, conditions @ ..] = statement else {
        return false;
    };
    if !(declare.is("DECLARE")
        && action.one_of(&["CONTINUE", "EXIT", "UNDO"])
        && handler.is("HANDLER")
        && on.is("FOR"))
    {
        return false;
    }
    let mut left = conditions.iter();
    loop {
        let read = match left.next() {
            Some(t) if t.is("SQLSTATE") => {
                let mut code = left.next();
                if code.is_some_and(|t| t.is("VALUE")) {
                    code = left.next();
                }
                code.is_some_and(|t| t.kind == Kind::Quoted)
            }
            Some(t) if t.is("NOT") => left.next().is_some_and(|t| t.is("FOUND")),
            // A number, `SQLWARNING`, `SQLEXCEPTION` or a condition's name.
            Some(t) => matches!(t.kind, Kind::Word | Kind::Quoted) && !t.one_of(STARTERS),
            None => false,
        };
        if !read {
            return false;
        }
        match left.next() {
            None => return true,
            Some(t) if t.kind == Kind::Symbol(',') => {}
            Some(_) => return false,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Block,
    Case,
}

/// Holds the body to being all there is. A body is a `BEGIN … END` block, which
/// nothing but `;` may follow, or one statement with no `;` inside it.
fn body(tokens: &[Token]) -> AppResult<()> {
    const ONE: &str = "Only the routine itself can be here. Put a body of several statements between BEGIN and END, and remove anything after it";
    let semicolon = |t: &Token| t.kind == Kind::Symbol(';');
    let labelled = tokens.first().is_some_and(|t| t.kind != Kind::Symbol(';'))
        && tokens.get(1).is_some_and(|t| t.kind == Kind::Symbol(':'));
    let begin = if labelled { 2 } else { 0 };
    if !tokens.get(begin).is_some_and(|t| t.is("BEGIN")) {
        let end = tokens.iter().position(semicolon).unwrap_or(tokens.len());
        let stray = tokens.first().is_none_or(|t| t.is("END"));
        return if stray || !tokens[end..].iter().all(semicolon) {
            Err(refused(ONE))
        } else {
            Ok(())
        };
    }

    let mut open = vec![Open::Block];
    // Just past the last `;`, and where the statement being read began, which
    // may also be after a word such as THEN that takes a statement.
    let mut start = begin + 1;
    let mut head = begin + 1;
    let mut i = begin + 1;
    while i < tokens.len() {
        let token = &tokens[i];
        let before = &tokens[i - 1];
        let next = tokens.get(i + 1);
        let first = i == start || semicolon(before);
        // A handler's statement follows the last of its conditions.
        if token.kind != Kind::Symbol(',') && handles(&tokens[head.min(i)..i]) {
            head = i;
        }
        if semicolon(token) {
            start = i + 1;
            head = i + 1;
        } else if takes_a_statement(&tokens[head.min(i)..i], token) {
            head = i + 1;
        } else if token.is("BEGIN") {
            let followed = next.is_some_and(|t| {
                t.one_of(STARTERS)
                    || tokens
                        .get(i + 2)
                        .is_some_and(|t| t.kind == Kind::Symbol(':'))
            });
            if head != i || !followed {
                return Err(refused(
                    "BEGIN is used where no block can start. Put a name called begin in backticks",
                ));
            }
            open.push(Open::Block);
            head = i + 1;
        } else if token.is("CASE") {
            open.push(Open::Case);
        } else if token.is("END") {
            let top = open.last().copied();
            if next.is_some_and(|t| t.one_of(&["IF", "LOOP", "WHILE", "REPEAT"])) {
                // `UNTIL … END REPEAT` is the one that does not start a statement.
                if !first && !next.is_some_and(|t| t.is("REPEAT")) {
                    return Err(refused(ONE));
                }
                i += 2;
                continue;
            }
            if next.is_some_and(|t| t.is("CASE")) {
                if !first || top != Some(Open::Case) {
                    return Err(refused(ONE));
                }
                open.pop();
                i += 2;
                continue;
            }
            // A block's END starts a statement, or closes an empty block. Any
            // other END closes a CASE expression.
            let closes = match top {
                Some(Open::Block) => first || before.is("BEGIN"),
                Some(Open::Case) => !first,
                None => false,
            };
            if !closes {
                return Err(refused(
                    "END is used where nothing ends. Put a name called end in backticks",
                ));
            }
            open.pop();
            if open.is_empty() {
                let mut rest = &tokens[i + 1..];
                if labelled && rest.first().is_some_and(|t| !semicolon(t)) {
                    rest = &rest[1..];
                }
                return if rest.iter().all(semicolon) {
                    Ok(())
                } else {
                    Err(refused(ONE))
                };
            }
        }
        i += 1;
    }
    Err(refused("A BEGIN or CASE has no matching END"))
}

#[cfg(test)]
#[path = "../../../tests/unit/db/routines/text.rs"]
mod tests;
