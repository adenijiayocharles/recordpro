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
