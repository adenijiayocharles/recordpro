//! The redis-cli console: reading a typed line, deciding whether it may run,
//! and printing the reply the way `redis-cli` does. No network in here.

use redis::Value;

/// What a typed command may do on this data source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Class {
    /// Never runs from the console, with the reason.
    Blocked(&'static str),
    /// Only reads.
    Read,
    /// Changes data.
    Write,
    /// Removes data for good; asks first.
    Destructive(&'static str),
}

/// Split a line into arguments the way `redis-cli` does: spaces separate
/// them, double quotes allow `\n \r \t \b \a \\ \" \xHH`, single quotes allow
/// `\'`. Arguments are bytes, since `\xHH` can write any byte.
pub fn split_args(line: &str) -> Result<Vec<Vec<u8>>, String> {
    let b = line.as_bytes();
    let mut args = Vec::new();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let mut cur = Vec::new();
        match b[i] {
            b'"' => {
                i += 1;
                loop {
                    let Some(&c) = b.get(i) else {
                        return Err("Unbalanced quotes in the command".into());
                    };
                    match c {
                        b'"' => {
                            i += 1;
                            // A closing quote must be followed by a space or the end.
                            if b.get(i).is_some_and(|n| !n.is_ascii_whitespace()) {
                                return Err("Unbalanced quotes in the command".into());
                            }
                            break;
                        }
                        b'\\' => {
                            let Some(&n) = b.get(i + 1) else {
                                return Err("Unbalanced quotes in the command".into());
                            };
                            let hex = |d: u8| (d as char).to_digit(16).map(|v| v as u8);
                            if n == b'x'
                                && let (Some(h), Some(l)) = (
                                    b.get(i + 2).and_then(|d| hex(*d)),
                                    b.get(i + 3).and_then(|d| hex(*d)),
                                )
                            {
                                cur.push(h * 16 + l);
                                i += 4;
                                continue;
                            }
                            cur.push(match n {
                                b'n' => b'\n',
                                b'r' => b'\r',
                                b't' => b'\t',
                                b'b' => 8,
                                b'a' => 7,
                                other => other,
                            });
                            i += 2;
                        }
                        other => {
                            cur.push(other);
                            i += 1;
                        }
                    }
                }
            }
            b'\'' => {
                i += 1;
                loop {
                    let Some(&c) = b.get(i) else {
                        return Err("Unbalanced quotes in the command".into());
                    };
                    match c {
                        b'\'' => {
                            i += 1;
                            if b.get(i).is_some_and(|n| !n.is_ascii_whitespace()) {
                                return Err("Unbalanced quotes in the command".into());
                            }
                            break;
                        }
                        b'\\' if b.get(i + 1) == Some(&b'\'') => {
                            cur.push(b'\'');
                            i += 2;
                        }
                        other => {
                            cur.push(other);
                            i += 1;
                        }
                    }
                }
            }
            _ => {
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    cur.push(b[i]);
                    i += 1;
                }
            }
        }
        args.push(cur);
    }
    Ok(args)
}

const READ: &[&str] = &[
    "GET",
    "MGET",
    "EXISTS",
    "TTL",
    "PTTL",
    "EXPIRETIME",
    "PEXPIRETIME",
    "TYPE",
    "STRLEN",
    "GETRANGE",
    "HGET",
    "HMGET",
    "HGETALL",
    "HKEYS",
    "HVALS",
    "HLEN",
    "HEXISTS",
    "HSTRLEN",
    "HSCAN",
    "LRANGE",
    "LLEN",
    "LINDEX",
    "LPOS",
    "SMEMBERS",
    "SCARD",
    "SISMEMBER",
    "SMISMEMBER",
    "SRANDMEMBER",
    "SSCAN",
    "SINTER",
    "SUNION",
    "SDIFF",
    "ZRANGE",
    "ZRANGEBYSCORE",
    "ZRANGEBYLEX",
    "ZREVRANGE",
    "ZREVRANGEBYSCORE",
    "ZSCORE",
    "ZMSCORE",
    "ZCARD",
    "ZRANK",
    "ZREVRANK",
    "ZCOUNT",
    "ZLEXCOUNT",
    "ZSCAN",
    "XLEN",
    "XRANGE",
    "XREVRANGE",
    "XINFO",
    "SCAN",
    "KEYS",
    "RANDOMKEY",
    "DBSIZE",
    "INFO",
    "PING",
    "ECHO",
    "TIME",
    "LASTSAVE",
    "BITCOUNT",
    "BITPOS",
    "GETBIT",
    "PFCOUNT",
    "GEOPOS",
    "GEODIST",
    "GEOHASH",
    "GEOSEARCH",
    "SUBSTR",
    "LOLWUT",
];

/// Commands with a second word that decides what they do.
fn sub(args: &[Vec<u8>]) -> String {
    args.get(1)
        .map(|a| String::from_utf8_lossy(a).to_ascii_uppercase())
        .unwrap_or_default()
}

/// Decide what a typed command may do.
pub fn classify(args: &[Vec<u8>]) -> Class {
    let Some(first) = args.first() else {
        return Class::Blocked("Type a command");
    };
    let name = String::from_utf8_lossy(first).to_ascii_uppercase();
    match name.as_str() {
        "SELECT" => Class::Blocked(
            "SELECT is not available here, because it would change the database for every tab. Open the database from the explorer instead",
        ),
        "AUTH" | "HELLO" | "RESET" | "QUIT" | "CLIENT" => {
            Class::Blocked("This command changes the connection itself, which RecordPro manages")
        }
        "MULTI" | "EXEC" | "DISCARD" | "WATCH" | "UNWATCH" => Class::Blocked(
            "Transactions need a connection of their own, which the console does not keep",
        ),
        "SUBSCRIBE" | "PSUBSCRIBE" | "SSUBSCRIBE" | "UNSUBSCRIBE" | "PUNSUBSCRIBE"
        | "SUNSUBSCRIBE" | "MONITOR" | "SYNC" | "PSYNC" => {
            Class::Blocked("Commands that stream replies are not supported in the console")
        }
        "BLPOP" | "BRPOP" | "BRPOPLPUSH" | "BLMOVE" | "BLMPOP" | "BZPOPMIN" | "BZPOPMAX"
        | "BZMPOP" | "WAIT" | "WAITAOF" => {
            Class::Blocked("Blocking commands could hang the console, so they are not supported")
        }
        "EVAL" | "EVALSHA" | "EVAL_RO" | "EVALSHA_RO" | "FCALL" | "FCALL_RO" | "SCRIPT"
        | "FUNCTION" => Class::Blocked("Scripts can do anything, so they are not run from here"),
        "SHUTDOWN" | "DEBUG" | "MIGRATE" | "REPLICAOF" | "SLAVEOF" | "FAILOVER" | "SAVE"
        | "BGSAVE" | "BGREWRITEAOF" | "MODULE" | "ACL" | "CLUSTER" | "PSYNC2" => {
            Class::Blocked("This server-level command is not available in the console")
        }
        "CONFIG" if sub(args) == "GET" => Class::Read,
        "CONFIG" => Class::Blocked("Only CONFIG GET is available in the console"),
        "XREAD" | "XREADGROUP" if args.iter().any(|a| a.eq_ignore_ascii_case(b"BLOCK")) => {
            Class::Blocked("Blocking commands could hang the console, so they are not supported")
        }
        "OBJECT" | "MEMORY" | "COMMAND" | "SLOWLOG" | "LATENCY" | "PUBSUB" => {
            if matches!(sub(args).as_str(), "RESET" | "PURGE" | "DOCTOR") {
                Class::Write
            } else {
                Class::Read
            }
        }
        "FLUSHDB" | "FLUSHALL" => {
            Class::Destructive("This removes every key in the database for good")
        }
        "DEL" | "UNLINK" => Class::Destructive("This removes the keys for good"),
        "GETDEL" => Class::Destructive("This returns the value and removes the key for good"),
        "RENAME" | "MOVE" | "SWAPDB" => {
            Class::Destructive("This can replace a key that already exists, losing its value")
        }
        n if READ.contains(&n) => Class::Read,
        _ => Class::Write,
    }
}

fn quoted(bytes: &[u8]) -> String {
    let mut s = String::from("\"");
    if let Ok(text) = std::str::from_utf8(bytes) {
        // UTF-8 text is shown as text; only control characters are escaped.
        for ch in text.chars() {
            match ch {
                '"' => s.push_str("\\\""),
                '\\' => s.push_str("\\\\"),
                '\n' => s.push_str("\\n"),
                '\r' => s.push_str("\\r"),
                '\t' => s.push_str("\\t"),
                c if c.is_control() => s.push_str(&format!("\\x{:02x}", c as u32)),
                c => s.push(c),
            }
        }
    } else {
        for &c in bytes {
            match c {
                b'"' => s.push_str("\\\""),
                b'\\' => s.push_str("\\\\"),
                b'\n' => s.push_str("\\n"),
                b'\r' => s.push_str("\\r"),
                b'\t' => s.push_str("\\t"),
                c if c.is_ascii_graphic() || c == b' ' => s.push(c as char),
                c => s.push_str(&format!("\\x{c:02x}")),
            }
        }
    }
    s.push('"');
    s
}

/// A reply printed like `redis-cli` prints it.
pub fn format_value(v: &Value) -> String {
    let mut out = String::new();
    write_value(v, 0, &mut out);
    out
}

fn write_value(v: &Value, indent: usize, out: &mut String) {
    match v {
        Value::Nil => out.push_str("(nil)"),
        Value::Int(n) => out.push_str(&format!("(integer) {n}")),
        Value::SimpleString(s) => out.push_str(s),
        Value::Okay => out.push_str("OK"),
        Value::BulkString(b) => out.push_str(&quoted(b)),
        Value::Double(d) => out.push_str(&format!("(double) {d}")),
        Value::Boolean(b) => out.push_str(if *b { "(true)" } else { "(false)" }),
        Value::BigNumber(n) => {
            out.push_str(&format!("(big number) {}", String::from_utf8_lossy(n)))
        }
        Value::VerbatimString { text, .. } => out.push_str(text),
        Value::Array(items) | Value::Set(items) => {
            if items.is_empty() {
                out.push_str("(empty array)");
                return;
            }
            let width = items.len().to_string().len() + 2;
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                    out.push_str(&" ".repeat(indent));
                }
                let label = format!("{}) ", i + 1);
                out.push_str(&format!("{label:<width$}"));
                write_value(item, indent + width, out);
            }
        }
        Value::Map(pairs) => {
            if pairs.is_empty() {
                out.push_str("(empty hash)");
                return;
            }
            let width = pairs.len().to_string().len() + 2;
            for (i, (k, val)) in pairs.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                    out.push_str(&" ".repeat(indent));
                }
                let label = format!("{}# ", i + 1);
                out.push_str(&format!("{label:<width$}"));
                write_value(k, indent + width, out);
                out.push_str(" => ");
                write_value(val, indent + width, out);
            }
        }
        other => out.push_str(&format!("{other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        split_args(line)
            .unwrap()
            .into_iter()
            .map(|a| String::from_utf8_lossy(&a).into_owned())
            .collect()
    }

    #[test]
    fn lines_split_like_redis_cli() {
        assert_eq!(args("GET  session:u1"), ["GET", "session:u1"]);
        assert_eq!(args(r#"SET k "a b""#), ["SET", "k", "a b"]);
        assert_eq!(
            args(r#"SET k "line\nnext \"q\"""#),
            ["SET", "k", "line\nnext \"q\""]
        );
        assert_eq!(args("SET k 'it\\'s'"), ["SET", "k", "it's"]);
        assert_eq!(split_args(r#"SET k "\x41\xff""#).unwrap()[2], [0x41, 0xff]);
        assert_eq!(args("   "), Vec::<String>::new());
        assert!(split_args(r#"SET k "open"#).is_err());
        assert!(split_args(r#"SET k "a"b"#).is_err());
        // Single quotes do not process escapes other than \'.
        assert_eq!(args(r"SET k 'a\nb'"), ["SET", "k", r"a\nb"]);
    }

    fn class(line: &str) -> Class {
        classify(&split_args(line).unwrap())
    }

    #[test]
    fn commands_are_classified() {
        assert_eq!(class("get a"), Class::Read);
        assert_eq!(class("HGETALL h"), Class::Read);
        assert_eq!(class("CONFIG GET maxmemory"), Class::Read);
        assert_eq!(class("OBJECT ENCODING k"), Class::Read);
        assert_eq!(class("SET a 1"), Class::Write);
        assert_eq!(class("expire a 10"), Class::Write);
        assert_eq!(class("SOMETHINGNEW x"), Class::Write);
        assert!(matches!(class("DEL a"), Class::Destructive(_)));
        assert!(matches!(class("flushdb"), Class::Destructive(_)));
        assert!(matches!(class("RENAME a b"), Class::Destructive(_)));
        for blocked in [
            "SELECT 3",
            "AUTH x",
            "MULTI",
            "SUBSCRIBE c",
            "MONITOR",
            "BLPOP q 0",
            "EVAL 'return 1' 0",
            "SHUTDOWN",
            "CONFIG SET maxmemory 1",
            "CLIENT KILL x",
            "XREAD BLOCK 0 STREAMS s $",
            "DEBUG SLEEP 5",
            "ACL SETUSER x",
            "REPLICAOF no one",
        ] {
            assert!(matches!(class(blocked), Class::Blocked(_)), "{blocked}");
        }
        assert!(matches!(classify(&[]), Class::Blocked(_)));
    }

    #[test]
    fn replies_print_like_redis_cli() {
        let f = |v: Value| format_value(&v);
        assert_eq!(f(Value::Nil), "(nil)");
        assert_eq!(f(Value::Int(5)), "(integer) 5");
        assert_eq!(f(Value::Okay), "OK");
        assert_eq!(f(Value::BulkString(b"pro".to_vec())), "\"pro\"");
        assert_eq!(
            f(Value::BulkString("héllo".as_bytes().to_vec())),
            "\"héllo\""
        );
        assert_eq!(f(Value::BulkString(vec![0xff, b'a'])), "\"\\xffa\"");
        assert_eq!(f(Value::BulkString(b"a\"b\n".to_vec())), "\"a\\\"b\\n\"");
        assert_eq!(f(Value::Array(vec![])), "(empty array)");
        assert_eq!(
            f(Value::Array(vec![
                Value::BulkString(b"a".to_vec()),
                Value::Int(2)
            ])),
            "1) \"a\"\n2) (integer) 2"
        );
        assert_eq!(
            f(Value::Array(vec![
                Value::Array(vec![Value::Int(1), Value::Int(2)]),
                Value::Nil
            ])),
            "1) 1) (integer) 1\n   2) (integer) 2\n2) (nil)"
        );
    }
}
