//! MongoDB. Collections stand in for tables in the explorer, but documents have
//! their own results view, so nothing here goes through the SQL grid types.
//!
//! Filters, sorts and projections arrive as Extended JSON text, and documents
//! leave as canonical Extended JSON, so an ObjectId, a date or a 64-bit number
//! keeps its type on the way through the front end.

use std::time::Duration;

use mongodb::Client;
use mongodb::bson::{Bson, Document, doc};
use mongodb::options::{ClientOptions, Credential, ServerAddress, Tls, TlsOptions};
use mongodb::results::CollectionType;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{ConnectionConfig, SslMode};
use crate::db::{Schema, SchemaInfo, TableInfo, TableKind};
use crate::error::{AppError, AppResult};
use crate::tunnel::expand_home;

/// Most documents one find returns.
pub const MAX_LIMIT: i64 = 1000;
/// Stop reading once this much BSON has arrived, so large documents cannot
/// exhaust memory.
const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
/// Databases the server keeps for itself.
const SYSTEM_DATABASES: [&str; 3] = ["admin", "config", "local"];

#[derive(Clone)]
pub struct Mongo {
    client: Client,
    /// The one database to show; empty shows every database the login can list.
    database: String,
    query_timeout: Duration,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FindRequest {
    pub database: String,
    pub collection: String,
    /// Extended JSON objects; blank means none.
    #[serde(default)]
    pub filter: String,
    #[serde(default)]
    pub sort: String,
    #[serde(default)]
    pub project: String,
    pub limit: i64,
    #[serde(default)]
    pub skip: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FindResult {
    /// Canonical Extended JSON, fields in the order the server sent them.
    pub documents: Vec<Value>,
    /// Documents that match the filter; `None` if counting took too long.
    pub matched: Option<u64>,
    /// The result was cut off because the documents are large.
    pub truncated: bool,
    pub elapsed_ms: u64,
}

fn failed(e: mongodb::error::Error) -> AppError {
    // The error's own Display adds labels and internal detail.
    AppError::Invalid(e.kind.to_string())
}

fn tls(config: &ConnectionConfig) -> AppResult<Option<Tls>> {
    let ssl = &config.ssl;
    if !ssl.enabled || ssl.mode == SslMode::Disable {
        return Ok(None);
    }
    let path = |p: &Option<String>| {
        p.as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(expand_home)
    };
    let cert = path(&ssl.client_cert);
    let key = path(&ssl.client_key);
    if key.is_some() && key != cert {
        return Err(AppError::Invalid(
            "MongoDB needs the client certificate and key in one PEM file. Choose that file for both."
                .into(),
        ));
    }
    let mut options = TlsOptions::default();
    options.ca_file_path = path(&ssl.ca_cert);
    options.cert_key_file_path = cert;
    // "Require" asks for encryption without checking who is at the other end.
    // Every other mode checks the certificate and the host name.
    if ssl.mode == SslMode::Require {
        options.allow_invalid_certificates = Some(true);
    }
    Ok(Some(Tls::Enabled(options)))
}

/// Connect and log in. The password goes to the driver as a credential, never
/// inside a connection string.
pub async fn connect(
    config: &ConnectionConfig,
    password: Option<&str>,
    tunnel_port: Option<u16>,
) -> AppResult<Mongo> {
    let (host, port) = match tunnel_port {
        Some(p) => ("127.0.0.1".to_string(), p),
        None => (config.host.trim().to_string(), config.port),
    };
    let timeout = Duration::from_secs(config.advanced.connect_timeout_secs.max(1));
    let mut options = ClientOptions::default();
    options.hosts = vec![ServerAddress::Tcp {
        host,
        port: Some(port),
    }];
    // One host is all the dialog takes, so talk to that server and do not
    // follow a replica set to addresses a tunnel cannot reach.
    options.direct_connection = Some(true);
    options.app_name = Some("RecordPro".into());
    options.connect_timeout = Some(timeout);
    options.server_selection_timeout = Some(timeout);
    options.tls = tls(config)?;
    if !config.user.trim().is_empty() {
        let mut credential = Credential::default();
        credential.username = Some(config.user.clone());
        credential.password = password.map(str::to_string);
        let source = config.advanced.auth_source.trim();
        credential.source = Some(if source.is_empty() { "admin" } else { source }.to_string());
        options.credential = Some(credential);
    }
    let client = Client::with_options(options).map_err(failed)?;
    let database = config.database.trim().to_string();
    // The driver connects lazily; a ping makes a bad host or login fail now.
    let check = if database.is_empty() {
        "admin"
    } else {
        &database
    };
    client
        .database(check)
        .run_command(doc! { "ping": 1 })
        .await
        .map_err(failed)?;
    Ok(Mongo {
        client,
        database,
        query_timeout: Duration::from_secs(config.advanced.query_timeout_secs.max(1)),
    })
}

/// Parse one of the query boxes. Blank is an empty document.
pub fn parse_document(what: &str, text: &str) -> AppResult<Document> {
    let invalid = |why: String| AppError::Invalid(format!("{what}: {why}"));
    if text.trim().is_empty() {
        return Ok(Document::new());
    }
    let json: Value = serde_json::from_str(text).map_err(|e| invalid(e.to_string()))?;
    if !json.is_object() {
        return Err(invalid("write a document such as { \"status\": 1 }".into()));
    }
    match Bson::try_from(json).map_err(|e| invalid(e.to_string()))? {
        Bson::Document(d) => Ok(d),
        _ => Err(invalid("write a document, not a single value".into())),
    }
}

impl Mongo {
    pub async fn version(&self) -> AppResult<String> {
        let info = self
            .client
            .database("admin")
            .run_command(doc! { "buildInfo": 1 })
            .await
            .map_err(failed)?;
        Ok(info.get_str("version").unwrap_or("unknown").to_string())
    }

    pub async fn ping(&self) -> AppResult<()> {
        self.client
            .database("admin")
            .run_command(doc! { "ping": 1 })
            .await
            .map(|_| ())
            .map_err(failed)
    }

    pub async fn close(&self) {
        self.client.clone().shutdown().immediate(true).await;
    }

    async fn database_names(&self) -> AppResult<Vec<String>> {
        if !self.database.is_empty() {
            return Ok(vec![self.database.clone()]);
        }
        let mut names = self.client.list_database_names().await.map_err(failed)?;
        names.retain(|n| !SYSTEM_DATABASES.contains(&n.as_str()));
        names.sort();
        Ok(names)
    }

    /// Databases as schemas and collections as tables, with rough counts.
    pub async fn schema(&self) -> AppResult<Schema> {
        let version = self.version().await?;
        let mut schemas = Vec::new();
        for name in self.database_names().await? {
            let db = self.client.database(&name);
            let mut cursor = db.list_collections().await.map_err(failed)?;
            let mut tables = Vec::new();
            while cursor.advance().await.map_err(failed)? {
                let spec = cursor.deserialize_current().map_err(failed)?;
                if spec.name.starts_with("system.") {
                    continue;
                }
                let view = matches!(spec.collection_type, CollectionType::View);
                // A view has no stored count, and a login may lack the right to
                // count: the explorer then shows none.
                let documents = if view {
                    None
                } else {
                    db.collection::<Document>(&spec.name)
                        .estimated_document_count()
                        .await
                        .ok()
                };
                tables.push(TableInfo {
                    name: spec.name,
                    kind: if view {
                        TableKind::View
                    } else {
                        TableKind::Table
                    },
                    columns: Vec::new(),
                    documents,
                });
            }
            tables.sort_by(|a, b| a.name.cmp(&b.name));
            schemas.push(SchemaInfo { name, tables });
        }
        let database = if self.database.is_empty() {
            schemas.first().map(|s| s.name.clone()).unwrap_or_default()
        } else {
            self.database.clone()
        };
        Ok(Schema {
            version,
            database,
            schemas,
        })
    }

    pub async fn find(&self, request: &FindRequest) -> AppResult<FindResult> {
        let filter = parse_document("Filter", &request.filter)?;
        let mut sort = parse_document("Sort", &request.sort)?;
        // Skipping through pages needs a fixed order, and natural order is not one.
        if sort.is_empty() {
            sort.insert("_id", 1_i32);
        }
        let project = parse_document("Project", &request.project)?;
        let started = std::time::Instant::now();
        let collection = self
            .client
            .database(&request.database)
            .collection::<Document>(&request.collection);

        let mut find = collection
            .find(filter.clone())
            .limit(request.limit.clamp(1, MAX_LIMIT))
            .skip(request.skip)
            .max_time(self.query_timeout);
        find = find.sort(sort);
        if !project.is_empty() {
            find = find.projection(project);
        }
        let mut cursor = find.await.map_err(failed)?;
        let mut documents = Vec::new();
        let mut bytes = 0;
        let mut truncated = false;
        while cursor.advance().await.map_err(failed)? {
            bytes += cursor.current().as_bytes().len();
            if bytes > MAX_RESULT_BYTES && !documents.is_empty() {
                truncated = true;
                break;
            }
            let document = cursor.deserialize_current().map_err(failed)?;
            documents.push(Bson::Document(document).into_canonical_extjson());
        }

        // Counting a large collection can be far slower than reading a page of
        // it, so it gets a short limit and its failure is not an error.
        let count_limit = self.query_timeout.min(Duration::from_secs(5));
        let matched = if filter.is_empty() {
            collection.estimated_document_count().await.ok()
        } else {
            collection
                .count_documents(filter)
                .max_time(count_limit)
                .await
                .ok()
        };
        Ok(FindResult {
            documents,
            matched,
            truncated,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Driver;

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
}
