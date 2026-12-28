use super::*;
use crate::connection::config::Driver;

#[test]
fn query_boxes_take_extended_json_objects_only() {
    assert!(parse_document("Filter", "  ").unwrap().is_empty());
    let d = parse_document(
        "Filter",
        r#"{ "_id": {"$oid": "6571a3c9e1b2f4a8d9c01a21"}, "n": 2 }"#,
    )
    .unwrap();
    assert!(matches!(d.get("_id"), Some(Bson::ObjectId(_))));
    for bad in ["[1]", "3", "{ status: 1 }", r#"{"$oid": "nope"}"#] {
        let e = parse_document("Sort", bad).unwrap_err().to_string();
        assert!(e.starts_with("Sort: "), "{bad}: {e}");
    }
}

#[test]
fn sort_keys_keep_the_order_they_were_typed_in() {
    let d = parse_document("Sort", r#"{ "zeta": 1, "alpha": -1 }"#).unwrap();
    assert_eq!(d.keys().collect::<Vec<_>>(), ["zeta", "alpha"]);
}

/// Runs only when a server is named; creates and drops `rp_test`.
fn live_config() -> Option<ConnectionConfig> {
    let host = std::env::var("RECORDPRO_TEST_MONGO_HOST").ok()?;
    let mut c = ConnectionConfig::sqlite("m".into(), "m".into(), String::new());
    c.driver = Driver::Mongodb;
    c.file = None;
    c.host = host;
    c.port = std::env::var("RECORDPRO_TEST_MONGO_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(27017);
    c.user = std::env::var("RECORDPRO_TEST_MONGO_USER").unwrap_or_default();
    c.database = "rp_test".into();
    Some(c)
}

#[tokio::test]
async fn live_lists_collections_and_finds_documents() {
    let Some(config) = live_config() else {
        return;
    };
    let password = std::env::var("RECORDPRO_TEST_MONGO_PASSWORD").ok();
    let mongo = connect(&config, password.as_deref(), None).await.unwrap();
    let db = mongo.client.database("rp_test");
    db.drop().await.unwrap();
    db.collection::<Document>("sessions")
        .insert_many([
            doc! { "user_id": 1_i32, "status": "active", "n": 9_000_000_000_i64 },
            doc! { "user_id": 2_i32, "status": "active", "n": 1_i64 },
            doc! { "user_id": 3_i32, "status": "closed", "n": 2_i64 },
        ])
        .await
        .unwrap();

    let schema = mongo.schema().await.unwrap();
    assert_eq!(schema.schemas.len(), 1);
    let table = &schema.schemas[0].tables[0];
    assert_eq!(
        (table.name.as_str(), table.documents),
        ("sessions", Some(3))
    );

    let request = FindRequest {
        database: "rp_test".into(),
        collection: "sessions".into(),
        filter: r#"{ "status": "active" }"#.into(),
        sort: r#"{ "user_id": -1 }"#.into(),
        project: r#"{ "_id": 0 }"#.into(),
        limit: 1,
        skip: 0,
    };
    let found = mongo.find(&request).await.unwrap();
    assert_eq!(found.matched, Some(2));
    assert_eq!(
        serde_json::to_string(&found.documents).unwrap(),
        r#"[{"user_id":{"$numberInt":"2"},"status":"active","n":{"$numberLong":"1"}}]"#
    );
    // Pages follow on from each other, in `_id` order when none is given.
    let page = |skip| FindRequest {
        filter: String::new(),
        sort: String::new(),
        limit: 2,
        skip,
        ..request.clone()
    };
    let mut seen = Vec::new();
    for skip in [0, 2] {
        for d in mongo.find(&page(skip)).await.unwrap().documents {
            seen.push(d["user_id"]["$numberInt"].as_str().unwrap().to_string());
        }
    }
    assert_eq!(seen, ["1", "2", "3"]);
    db.drop().await.unwrap();
}

#[test]
fn pipelines_are_arrays_of_stage_documents() {
    let stages = parse_pipeline(r#"[ { "$match": { "n": 1 } }, { "$limit": 5 } ]"#).unwrap();
    assert_eq!(stages.len(), 2);
    for bad in ["", "{}", "[1]", r#"[ { "$match": } ]"#, "[[]]"] {
        let e = parse_pipeline(bad).unwrap_err().to_string();
        assert!(e.starts_with("Pipeline: "), "{bad}: {e}");
    }
}

#[test]
fn pipelines_that_write_are_refused() {
    for stage in ["$out", "$merge"] {
        let text = format!(r#"[ {{ "$match": {{}} }}, {{ "{stage}": "other" }} ]"#);
        let e = parse_pipeline(&text).unwrap_err().to_string();
        assert!(e.contains(stage) && e.contains("writes"), "{e}");
    }
}

#[test]
fn index_keys_need_a_direction_or_a_known_kind() {
    let ok = |t: &str| check_index_keys(&parse_document("Keys", t).unwrap());
    assert!(ok(r#"{ "a": 1, "b": -1 }"#).is_ok());
    assert!(ok(r#"{ "body": "text" }"#).is_ok());
    assert!(ok(r#"{ "loc": "2dsphere" }"#).is_ok());
    for bad in [
        "{}",
        r#"{ "a": 2 }"#,
        r#"{ "a": 0 }"#,
        r#"{ "a": "up" }"#,
        r#"{ "a": true }"#,
    ] {
        assert!(ok(bad).is_err(), "{bad}");
    }
}

#[tokio::test]
async fn a_read_only_source_refuses_every_write() {
    // The driver connects lazily, so nothing here needs a server.
    let mut options = ClientOptions::default();
    options.hosts = vec![ServerAddress::Tcp {
        host: "127.0.0.1".into(),
        port: Some(1),
    }];
    let mongo = Mongo {
        client: Client::with_options(options).unwrap(),
        database: String::new(),
        query_timeout: Duration::from_secs(1),
        read_only: true,
    };
    let refused = |e: AppError| e.to_string().contains("read-only");
    assert!(refused(mongo.insert("d", "c", "{}").await.unwrap_err()));
    assert!(refused(
        mongo.replace("d", "c", "1", "{}").await.unwrap_err()
    ));
    assert!(refused(mongo.delete("d", "c", "1").await.unwrap_err()));
    assert!(refused(
        mongo.drop_index("d", "c", "x_1").await.unwrap_err()
    ));
    let request = IndexRequest {
        database: "d".into(),
        collection: "c".into(),
        keys: r#"{ "a": 1 }"#.into(),
        name: String::new(),
        unique: false,
        sparse: false,
        ttl_seconds: None,
        partial_filter: String::new(),
    };
    assert!(refused(mongo.create_index(&request).await.unwrap_err()));
}

#[tokio::test]
async fn writes_to_a_blank_or_system_collection_are_refused() {
    let mut options = ClientOptions::default();
    options.hosts = vec![ServerAddress::Tcp {
        host: "127.0.0.1".into(),
        port: Some(1),
    }];
    let mongo = Mongo {
        client: Client::with_options(options).unwrap(),
        database: String::new(),
        query_timeout: Duration::from_secs(1),
        read_only: false,
    };
    for (d, c) in [("", "c"), ("d", ""), ("d", "system.users")] {
        let e = mongo.insert(d, c, "{}").await.unwrap_err().to_string();
        assert!(e.contains("Choose a collection"), "{d}.{c}: {e}");
    }
    // The _id index is never dropped, even before any network call.
    let e = mongo
        .drop_index("d", "c", "_id_")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("_id index"), "{e}");
}

/// Runs only when a server is named; creates and drops `rp_edit`.
#[tokio::test]
async fn live_edits_documents_and_indexes_and_aggregates() {
    let Some(mut config) = live_config() else {
        return;
    };
    config.database = "rp_edit".into();
    let password = std::env::var("RECORDPRO_TEST_MONGO_PASSWORD").ok();
    let mongo = connect(&config, password.as_deref(), None).await.unwrap();
    mongo.client.database("rp_edit").drop().await.unwrap();

    // Insert: the server's own _id comes back as Extended JSON.
    let id = mongo
        .insert(
            "rp_edit",
            "things",
            r#"{ "name": "a", "n": { "$numberLong": "5" } }"#,
        )
        .await
        .unwrap();
    assert!(id["$oid"].is_string(), "{id}");
    let id_text = id.to_string();
    mongo
        .insert("rp_edit", "things", r#"{ "name": "b", "n": 2 }"#)
        .await
        .unwrap();

    // Replace keeps the type of a field the editor left alone.
    let edited = format!(r#"{{ "_id": {id_text}, "name": "a2", "n": {{ "$numberLong": "5" }} }}"#);
    mongo
        .replace("rp_edit", "things", &id_text, &edited)
        .await
        .unwrap();
    let found = |filter: &str| FindRequest {
        database: "rp_edit".into(),
        collection: "things".into(),
        filter: filter.into(),
        sort: String::new(),
        project: String::new(),
        limit: 10,
        skip: 0,
    };
    let one = mongo.find(&found(r#"{ "name": "a2" }"#)).await.unwrap();
    assert_eq!(one.documents.len(), 1);
    assert_eq!(one.documents[0]["n"]["$numberLong"], "5");

    // The _id cannot change, and a missing document is reported.
    let other = r#"{ "_id": { "$oid": "6571a3c9e1b2f4a8d9c01a21" }, "name": "x" }"#;
    let e = mongo
        .replace("rp_edit", "things", &id_text, other)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("cannot be changed"), "{e}");
    let gone = r#"{ "$oid": "6571a3c9e1b2f4a8d9c01a21" }"#;
    let e = mongo
        .replace("rp_edit", "things", gone, r#"{ "name": "x" }"#)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("no longer exists"), "{e}");
    let e = mongo.delete("rp_edit", "things", gone).await.unwrap_err();
    assert!(e.to_string().contains("no longer exists"), "{e}");

    // Indexes: create, list, refuse a duplicate name's drop of _id, drop.
    let request = IndexRequest {
        database: "rp_edit".into(),
        collection: "things".into(),
        keys: r#"{ "name": 1 }"#.into(),
        name: "by_name".into(),
        unique: true,
        sparse: false,
        ttl_seconds: None,
        partial_filter: r#"{ "n": { "$gt": 0 } }"#.into(),
    };
    assert_eq!(mongo.create_index(&request).await.unwrap(), "by_name");
    let listed = mongo.indexes("rp_edit", "things").await.unwrap();
    let names: Vec<&str> = listed.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["_id_", "by_name"]);
    let by_name = &listed[1];
    assert_eq!(by_name.keys, [("name".to_string(), "1".to_string())]);
    assert!(by_name.unique && by_name.partial_filter.is_some());
    mongo
        .drop_index("rp_edit", "things", "by_name")
        .await
        .unwrap();
    assert_eq!(mongo.indexes("rp_edit", "things").await.unwrap().len(), 1);

    // Aggregate reads; a writing stage never reaches the server.
    let result = mongo
        .aggregate(
            "rp_edit",
            "things",
            r#"[ { "$group": { "_id": null, "total": { "$sum": "$n" } } } ]"#,
        )
        .await
        .unwrap();
    assert_eq!(result.documents.len(), 1);
    assert!(!result.capped && !result.truncated);
    assert!(
        mongo
            .aggregate("rp_edit", "things", r#"[ { "$out": "x" } ]"#)
            .await
            .is_err()
    );

    // Export reads every match, in _id order.
    let request = ExportRequest {
        database: "rp_edit".into(),
        collection: "things".into(),
        filter: String::new(),
        sort: String::new(),
        project: r#"{ "_id": 0, "name": 1 }"#.into(),
    };
    let docs = mongo.export_documents(&request).await.unwrap();
    assert_eq!(docs.len(), 2);

    // An _id written like an operator is refused and removes nothing.
    let operator = r#"{ "$ne": null }"#;
    assert!(mongo.delete("rp_edit", "things", operator).await.is_err());
    assert!(
        mongo
            .replace("rp_edit", "things", operator, r#"{ "name": "x" }"#)
            .await
            .is_err()
    );
    assert_eq!(mongo.find(&found("")).await.unwrap().documents.len(), 2);

    // Delete removes exactly one.
    mongo.delete("rp_edit", "things", &id_text).await.unwrap();
    assert_eq!(mongo.find(&found("")).await.unwrap().documents.len(), 1);
    mongo.client.database("rp_edit").drop().await.unwrap();
}

/// Each document makes the server sleep, so this query runs for 20 s unless it is stopped.
#[tokio::test]
async fn live_a_stopped_query_is_ended_on_the_server() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let Some(mut config) = live_config() else {
        return;
    };
    config.database = "rp_stop".into();
    let password = std::env::var("RECORDPRO_TEST_MONGO_PASSWORD").ok();
    let mongo = connect(&config, password.as_deref(), None).await.unwrap();
    let db = mongo.client.database("rp_stop");
    db.drop().await.unwrap();
    db.collection::<Document>("slow")
        .insert_many((0..200).map(|n| doc! { "n": n }))
        .await
        .unwrap();
    let slow = r#"{"$where": "sleep(100) || true"}"#;
    let request: FindRequest = serde_json::from_value(serde_json::json!({
        "database": "rp_stop", "collection": "slow", "filter": slow,
        "sort": "", "project": "", "limit": 1000, "skip": 0,
    }))
    .unwrap();
    let pipeline = r#"[{"$set": {"x": {"$function": {"body": "function() { sleep(100); return 1; }", "args": [], "lang": "js"}}}}]"#;

    for aggregate in [false, true] {
        let stop = AtomicBool::new(false);
        let started = Instant::now();
        let press = async {
            tokio::time::sleep(Duration::from_millis(700)).await;
            stop.store(true, Ordering::SeqCst);
        };
        let error = if aggregate {
            let work = mongo.aggregate_watched("rp_stop", "slow", pipeline, &stop);
            tokio::join!(work, press).0.err()
        } else {
            tokio::join!(mongo.find_watched(&request, &stop), press)
                .0
                .err()
        };
        assert_eq!(error.map(|e| e.to_string()), Some("Stopped".to_string()));
        assert!(started.elapsed() < Duration::from_secs(5), "{aggregate}");

        tokio::time::sleep(Duration::from_millis(500)).await;
        let running = mongo
            .client
            .database("admin")
            .run_command(doc! { "currentOp": 1, "$ownOps": true, "ns": "rp_stop.slow" })
            .await
            .unwrap();
        assert!(running.get_array("inprog").unwrap().is_empty(), "{running}");
    }
    db.drop().await.unwrap();
}
