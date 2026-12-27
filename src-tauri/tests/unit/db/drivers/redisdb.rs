use super::*;

#[test]
fn database_numbers() {
    assert_eq!(parse_db("").unwrap(), 0);
    assert_eq!(parse_db(" 3 ").unwrap(), 3);
    assert!(parse_db("-1").is_err());
    assert!(parse_db("256").is_err());
    assert!(parse_db("cache").is_err());
}

#[test]
fn info_fields_are_read_by_name() {
    let info = "# Server\r\nredis_version:7.2.4\r\nredis_mode:standalone\r\n";
    assert_eq!(info_field(info, "redis_version").as_deref(), Some("7.2.4"));
    assert_eq!(info_field(info, "redis"), None);
    assert_eq!(info_field(info, "missing"), None);
}

#[test]
fn binary_values_are_flagged() {
    assert_eq!(lossy(b"hi"), ("hi".to_string(), false));
    let (text, binary) = lossy(&[0xff, b'a']);
    assert!(binary);
    assert!(text.contains('a'));
}

// The tests below need a real server. Set RECORDPRO_TEST_REDIS_HOST (and
// optionally _PORT, _PASSWORD); without it they pass trivially. They use
// database 9 and empty it first, so point them at a scratch server.

fn live_config() -> Option<ConnectionConfig> {
    let host = std::env::var("RECORDPRO_TEST_REDIS_HOST").ok()?;
    let mut c = ConnectionConfig::sqlite("t".into(), "t".into(), String::new());
    c.driver = crate::connection::config::Driver::Redis;
    c.file = None;
    c.host = host;
    c.port = std::env::var("RECORDPRO_TEST_REDIS_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(6379);
    c.database = "9".into();
    Some(c)
}

fn password() -> Option<String> {
    std::env::var("RECORDPRO_TEST_REDIS_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty())
}

async fn live() -> Option<Redis> {
    let cfg = live_config()?;
    let r = connect(&cfg, password().as_deref(), None).await.unwrap();
    let mut c = r.conn(9).await.unwrap();
    let _: () = redis::cmd("FLUSHDB").query_async(&mut c).await.unwrap();
    let cmds: [&[&str]; 8] = [
        &["SET", "cache:a", "{\"id\": 1}"],
        &["SET", "cache:b", "two"],
        &["SET", "rate:1", "17", "EX", "100"],
        &["HSET", "session:u1", "user_id", "1042", "plan", "pro"],
        &["RPUSH", "queue:emails", "a", "b", "c"],
        &["SADD", "users:online", "u1", "u2"],
        &["ZADD", "leaderboard:w", "10", "u1", "20", "u2"],
        &["SET", "plain", "x"],
    ];
    for cmd in cmds {
        let mut q = redis::cmd(cmd[0]);
        for a in &cmd[1..] {
            q.arg(*a);
        }
        let _: () = q.query_async(&mut c).await.unwrap();
    }
    Some(r)
}

#[tokio::test]
async fn live_schema_groups_keys_by_prefix() {
    let Some(r) = live().await else { return };
    let schema = r.schema().await.unwrap();
    assert_eq!(schema.database, "db9");
    let db9 = schema.schemas.iter().find(|s| s.name == "db9").unwrap();
    let cache = db9.tables.iter().find(|t| t.name == "cache:*").unwrap();
    assert_eq!(cache.documents, Some(2));
    assert!(db9.tables.iter().any(|t| t.name == "(no prefix)"));
    assert!(!r.version().await.unwrap().is_empty());
}

#[tokio::test]
async fn live_scan_filters_by_pattern_and_type() {
    let Some(r) = live().await else { return };
    let all = r.scan(9, "*", None, "0", 100).await.unwrap();
    assert_eq!(all.keys.len(), 8);
    assert_eq!(all.db_size, 8);
    assert_eq!(all.cursor, "0");
    let cache = r.scan(9, "cache:*", None, "0", 100).await.unwrap();
    assert_eq!(
        cache
            .keys
            .iter()
            .map(|k| k.name.as_str())
            .collect::<Vec<_>>(),
        ["cache:a", "cache:b"]
    );
    let hashes = r.scan(9, "*", Some("hash"), "0", 100).await.unwrap();
    assert_eq!(hashes.keys.len(), 1);
    assert_eq!(hashes.keys[0].kind, "hash");
    let rate = r.scan(9, "rate:*", None, "0", 100).await.unwrap();
    assert!(rate.keys[0].ttl_ms > 0 && rate.keys[0].ttl_ms <= 100_000);
    assert_eq!(cache.keys[0].ttl_ms, -1);
    assert!(r.scan(9, "*", Some("bogus"), "0", 100).await.is_err());
    assert!(r.scan(9, "*", None, "abc", 100).await.is_err());
}

#[tokio::test]
async fn live_key_values_by_type() {
    let Some(r) = live().await else { return };
    let s = r.key(9, "cache:a", 0).await.unwrap();
    assert_eq!(s.kind, "string");
    assert_eq!(s.length, 9);
    assert!(
        matches!(&s.value, RedisValue::Text { text, binary: false, .. } if text == "{\"id\": 1}")
    );
    let h = r.key(9, "session:u1", 0).await.unwrap();
    assert_eq!(h.length, 2);
    assert!(matches!(&h.value, RedisValue::Table { rows, .. } if rows.len() == 2));
    let l = r.key(9, "queue:emails", 1).await.unwrap();
    assert!(
        matches!(&l.value, RedisValue::Table { rows, .. } if rows[0] == ["1".to_string(), "b".to_string()] && rows.len() == 2)
    );
    let z = r.key(9, "leaderboard:w", 0).await.unwrap();
    assert!(
        matches!(&z.value, RedisValue::Table { rows, .. } if rows[0][0] == "u1" && rows[1][1] == "20")
    );
    let set = r.key(9, "users:online", 0).await.unwrap();
    assert_eq!(set.length, 2);
    assert!(r.key(9, "no-such-key", 0).await.is_err());
}

#[tokio::test]
async fn live_wrong_password_fails_and_pattern_is_not_a_command() {
    let Some(mut cfg) = live_config() else { return };
    cfg.user = "nobody".into();
    assert!(connect(&cfg, Some("wrong"), None).await.is_err());
    // A key pattern is only ever an argument to MATCH.
    let Some(r) = live().await else { return };
    let odd = r.scan(9, "*\r\nFLUSHALL\r\n", None, "0", 10).await.unwrap();
    assert!(odd.keys.is_empty());
    assert_eq!(r.scan(9, "*", None, "0", 100).await.unwrap().keys.len(), 8);
}

#[tokio::test]
async fn live_edits_change_one_entry_and_check_the_type() {
    let Some(r) = live().await else { return };
    r.edit(
        9,
        "cache:b",
        &RedisEdit::SetString {
            value: "three".into(),
        },
    )
    .await
    .unwrap();
    let v = r.key(9, "cache:b", 0).await.unwrap();
    assert!(matches!(&v.value, RedisValue::Text { text, .. } if text == "three"));
    // Editing a string keeps its expiry.
    r.edit(9, "rate:1", &RedisEdit::SetString { value: "18".into() })
        .await
        .unwrap();
    assert!(r.key(9, "rate:1", 0).await.unwrap().ttl_ms > 0);
    r.edit(
        9,
        "session:u1",
        &RedisEdit::HashSet {
            field: "plan".into(),
            value: "free".into(),
        },
    )
    .await
    .unwrap();
    r.edit(
        9,
        "session:u1",
        &RedisEdit::HashDelete {
            field: "user_id".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(r.key(9, "session:u1", 0).await.unwrap().length, 1);
    r.edit(
        9,
        "queue:emails",
        &RedisEdit::ListSet {
            index: 0,
            value: "z".into(),
        },
    )
    .await
    .unwrap();
    r.edit(
        9,
        "queue:emails",
        &RedisEdit::ListPush { value: "d".into() },
    )
    .await
    .unwrap();
    assert_eq!(r.key(9, "queue:emails", 0).await.unwrap().length, 4);
    r.edit(
        9,
        "users:online",
        &RedisEdit::SetAdd {
            member: "u3".into(),
        },
    )
    .await
    .unwrap();
    r.edit(
        9,
        "users:online",
        &RedisEdit::SetRemove {
            member: "u1".into(),
        },
    )
    .await
    .unwrap();
    r.edit(
        9,
        "leaderboard:w",
        &RedisEdit::ZAdd {
            member: "u1".into(),
            score: 99.5,
        },
    )
    .await
    .unwrap();
    r.edit(
        9,
        "leaderboard:w",
        &RedisEdit::ZRemove {
            member: "u2".into(),
        },
    )
    .await
    .unwrap();
    // The wrong type, a missing key, a missing entry and a bad score are refused.
    assert!(
        r.edit(
            9,
            "cache:a",
            &RedisEdit::HashSet {
                field: "a".into(),
                value: "b".into()
            }
        )
        .await
        .is_err()
    );
    assert!(
        r.edit(9, "nope", &RedisEdit::SetString { value: "x".into() })
            .await
            .is_err()
    );
    assert!(
        r.edit(
            9,
            "users:online",
            &RedisEdit::SetRemove {
                member: "ghost".into()
            }
        )
        .await
        .is_err()
    );
    assert!(
        r.edit(
            9,
            "leaderboard:w",
            &RedisEdit::ZAdd {
                member: "u".into(),
                score: f64::NAN
            }
        )
        .await
        .is_err()
    );
    assert!(
        r.key(9, "nope", 0).await.is_err(),
        "a refused edit must not create the key"
    );
}

#[tokio::test]
async fn live_binary_strings_are_not_edited() {
    let Some(r) = live().await else { return };
    let mut c = r.conn(9).await.unwrap();
    let _: () = redis::cmd("SET")
        .arg("bin")
        .arg(&[0xffu8, 0xfe][..])
        .query_async(&mut c)
        .await
        .unwrap();
    assert!(
        r.edit(9, "bin", &RedisEdit::SetString { value: "x".into() })
            .await
            .is_err()
    );
    let still: Vec<u8> = redis::cmd("GET")
        .arg("bin")
        .query_async(&mut c)
        .await
        .unwrap();
    assert_eq!(still, [0xff, 0xfe]);
}

#[tokio::test]
async fn live_rename_delete_and_ttl() {
    let Some(r) = live().await else { return };
    r.rename(9, "cache:a", "cache:renamed").await.unwrap();
    assert!(r.key(9, "cache:a", 0).await.is_err());
    // It never overwrites a key that exists.
    assert!(r.rename(9, "cache:b", "cache:renamed").await.is_err());
    assert!(r.key(9, "cache:b", 0).await.is_ok());
    r.set_ttl(9, "cache:b", Some(60)).await.unwrap();
    let t = r.key(9, "cache:b", 0).await.unwrap().ttl_ms;
    assert!(t > 0 && t <= 60_000);
    r.set_ttl(9, "cache:b", None).await.unwrap();
    assert_eq!(r.key(9, "cache:b", 0).await.unwrap().ttl_ms, -1);
    assert!(r.set_ttl(9, "cache:b", Some(0)).await.is_err());
    r.delete(9, "cache:b").await.unwrap();
    assert!(r.delete(9, "cache:b").await.is_err());
}

#[tokio::test]
async fn live_console_runs_reads_and_asks_before_destroying() {
    let Some(r) = live().await else { return };
    let get = r.command(9, "GET cache:b", false).await.unwrap();
    assert_eq!(get.text, "\"two\"");
    assert!(!get.changed);
    let hg = r.command(9, "HGETALL session:u1", false).await.unwrap();
    assert!(hg.text.starts_with("1) \"user_id\""), "{}", hg.text);
    let set = r.command(9, "SET cache:c \"a b\"", false).await.unwrap();
    assert_eq!((set.text.as_str(), set.changed), ("OK", true));
    // DEL asks first and does nothing until confirmed.
    let ask = r.command(9, "DEL cache:c", false).await.unwrap();
    assert!(ask.confirm.is_some());
    assert!(r.key(9, "cache:c", 0).await.is_ok());
    let done = r.command(9, "DEL cache:c", true).await.unwrap();
    assert_eq!(done.text, "(integer) 1");
    assert!(r.key(9, "cache:c", 0).await.is_err());
    // Commands that would change the connection or hang are refused.
    for bad in [
        "SELECT 1",
        "MULTI",
        "BLPOP q 1",
        "SUBSCRIBE c",
        "EVAL \"return 1\" 0",
    ] {
        assert!(r.command(9, bad, true).await.is_err(), "{bad}");
    }
    assert!(r.command(9, "GET \"open", false).await.is_err());
    let err = r
        .command(9, "HGET cache:b f", false)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("WRONGTYPE"), "{err}");
}

#[tokio::test]
async fn live_production_asks_before_any_change_but_not_before_reads() {
    let Some(mut cfg) = live_config() else {
        return;
    };
    live().await;
    cfg.advanced.production = true;
    let r = connect(&cfg, password().as_deref(), None).await.unwrap();
    let ask = r.command(9, "SET prod:k v", false).await.unwrap();
    assert!(ask.confirm.is_some() && !ask.changed);
    assert_eq!(
        r.command(9, "GET prod:k", false).await.unwrap().text,
        "(nil)"
    );
    let done = r.command(9, "SET prod:k v", true).await.unwrap();
    assert!(done.confirm.is_none() && done.changed);
    let read = r.command(9, "GET prod:k", false).await.unwrap();
    assert!(read.confirm.is_none());
    r.command(9, "DEL prod:k", true).await.unwrap();
}

#[tokio::test]
async fn live_read_only_refuses_every_change() {
    let Some(mut cfg) = live_config() else { return };
    live().await;
    cfg.advanced.read_only = true;
    let r = connect(&cfg, password().as_deref(), None).await.unwrap();
    assert!(r.command(9, "GET cache:b", false).await.is_ok());
    for w in [
        "SET cache:b x",
        "DEL cache:b",
        "EXPIRE cache:b 5",
        "FLUSHDB",
        "SOMENEWCOMMAND",
    ] {
        assert!(r.command(9, w, true).await.is_err(), "{w}");
    }
    assert!(
        r.edit(9, "cache:b", &RedisEdit::SetString { value: "x".into() })
            .await
            .is_err()
    );
    assert!(r.rename(9, "cache:b", "z").await.is_err());
    assert!(r.delete(9, "cache:b").await.is_err());
    assert!(r.set_ttl(9, "cache:b", Some(5)).await.is_err());
    assert!(r.key(9, "cache:b", 0).await.is_ok());
}

#[tokio::test]
async fn live_a_name_that_is_not_text_is_not_added_a_second_time() {
    let Some(r) = live().await else { return };
    let mut c = r.conn(9).await.unwrap();
    let raw = &[0x66u8, 0xff][..];
    let _: () = redis::cmd("HSET")
        .arg("h")
        .arg(raw)
        .arg("old")
        .query_async(&mut c)
        .await
        .unwrap();
    let _: () = redis::cmd("ZADD")
        .arg("z")
        .arg(1)
        .arg(raw)
        .query_async(&mut c)
        .await
        .unwrap();
    let _: () = redis::cmd("HSET")
        .arg("h")
        .arg("blob")
        .arg(raw)
        .query_async(&mut c)
        .await
        .unwrap();
    // The name and value as the window shows them.
    let shown = String::from_utf8_lossy(raw).into_owned();

    let set = |field: &str, value: &str| RedisEdit::HashSet {
        field: field.into(),
        value: value.into(),
    };
    assert!(r.edit(9, "h", &set(&shown, "new")).await.is_err());
    assert!(
        r.edit(
            9,
            "z",
            &RedisEdit::ZAdd {
                member: shown.clone(),
                score: 2.0
            }
        )
        .await
        .is_err()
    );
    // Saving a value that is not text, as shown, would rewrite its bytes.
    assert!(r.edit(9, "h", &set("blob", &shown)).await.is_err());
    r.edit(9, "h", &set("blob", "replaced")).await.unwrap();

    let fields: i64 = redis::cmd("HLEN")
        .arg("h")
        .query_async(&mut c)
        .await
        .unwrap();
    let members: i64 = redis::cmd("ZCARD")
        .arg("z")
        .query_async(&mut c)
        .await
        .unwrap();
    assert_eq!((fields, members), (2, 1));
}

#[tokio::test]
async fn live_a_closed_client_never_connects_again() {
    let Some(r) = live().await else { return };
    r.close().await;
    assert!(r.version().await.is_err(), "it opened a new connection");
}

#[tokio::test]
async fn live_a_dropped_connection_is_dialled_again() {
    let Some(r) = live().await else { return };
    // Kill only this data source's own connection, from a second one.
    let mut own = r.conn(r.default_db).await.unwrap();
    let id: i64 = redis::cmd("CLIENT")
        .arg("ID")
        .query_async(&mut own)
        .await
        .unwrap();
    let other = connect(&live_config().unwrap(), password().as_deref(), None)
        .await
        .unwrap();
    let mut killer = other.conn(other.default_db).await.unwrap();
    let killed: i64 = redis::cmd("CLIENT")
        .arg("KILL")
        .arg("ID")
        .arg(id)
        .query_async(&mut killer)
        .await
        .unwrap();
    assert_eq!(killed, 1);
    r.ping().await.unwrap();
}

#[test]
fn a_scan_the_login_may_not_run_is_empty_and_any_other_failure_is_told() {
    let denied = AppError::Invalid("Redis: NOPERM: no permissions to run 'scan'".into());
    assert!(listing_failure(denied).unwrap().is_empty());
    let other = AppError::Invalid("Redis: broken pipe".into());
    assert!(listing_failure(other).is_err());
}
