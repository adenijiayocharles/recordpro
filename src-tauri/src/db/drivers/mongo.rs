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

use crate::connection::config::{ConnectionConfig, SslMode};
use crate::db::{Schema, SchemaInfo, TableInfo, TableKind};
use crate::error::{AppError, AppResult};
use crate::connection::tunnel::expand_home;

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
    /// Refuses every write: documents and indexes.
    read_only: bool,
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

/// What an aggregation returned.
#[derive(Debug, Clone, Serialize)]
pub struct AggregateResult {
    pub documents: Vec<Value>,
    /// More documents were available than the limit allows.
    pub capped: bool,
    /// The result was cut off because the documents are large.
    pub truncated: bool,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct IndexInfo {
    pub name: String,
    /// Field and direction (`1`, `-1`) or kind (`text`, `2dsphere`, `hashed`).
    pub keys: Vec<(String, String)>,
    pub unique: bool,
    pub sparse: bool,
    pub ttl_seconds: Option<u64>,
    /// Canonical Extended JSON.
    pub partial_filter: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IndexRequest {
    pub database: String,
    pub collection: String,
    /// Extended JSON, such as `{ "user_id": 1, "started_at": -1 }`.
    pub keys: String,
    /// Blank lets the server name it.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub unique: bool,
    #[serde(default)]
    pub sparse: bool,
    pub ttl_seconds: Option<u64>,
    #[serde(default)]
    pub partial_filter: String,
}

/// Which documents an export covers.
#[derive(Debug, Clone, Deserialize)]
pub struct ExportRequest {
    pub database: String,
    pub collection: String,
    #[serde(default)]
    pub filter: String,
    #[serde(default)]
    pub sort: String,
    #[serde(default)]
    pub project: String,
}

/// Most documents one export holds in memory.
pub const MAX_EXPORT_DOCUMENTS: usize = 100_000;
const MAX_EXPORT_BYTES: usize = 128 * 1024 * 1024;
/// Index kinds that are written as text in a key pattern.
const INDEX_KINDS: [&str; 5] = ["text", "2dsphere", "2d", "hashed", "geoHaystack"];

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
        read_only: config.advanced.read_only,
    })
}

/// Parse a document that must be written out, not left blank.
pub fn parse_required(what: &str, text: &str) -> AppResult<Document> {
    if text.trim().is_empty() {
        return Err(AppError::Invalid(format!("{what}: write a document")));
    }
    parse_document(what, text)
}

/// Parse any one value, such as an `_id`.
fn parse_value(what: &str, text: &str) -> AppResult<Bson> {
    let invalid = |why: String| AppError::Invalid(format!("{what}: {why}"));
    let json: Value = serde_json::from_str(text).map_err(|e| invalid(e.to_string()))?;
    Bson::try_from(json).map_err(|e| invalid(e.to_string()))
}

/// A stage that writes to a collection. Reading tools do not run these.
const WRITING_STAGES: [&str; 2] = ["$out", "$merge"];

/// Parse a pipeline: an array of stage documents.
pub fn parse_pipeline(text: &str) -> AppResult<Vec<Document>> {
    let invalid = |why: String| AppError::Invalid(format!("Pipeline: {why}"));
    if text.trim().is_empty() {
        return Err(invalid("write an array of stages".into()));
    }
    let json: Value = serde_json::from_str(text).map_err(|e| invalid(e.to_string()))?;
    let Value::Array(stages) = json else {
        return Err(invalid(
            "write an array, such as [ { \"$match\": { } } ]".into(),
        ));
    };
    let mut pipeline = Vec::with_capacity(stages.len());
    for (i, stage) in stages.into_iter().enumerate() {
        if !stage.is_object() {
            return Err(invalid(format!("stage {} is not a document", i + 1)));
        }
        let Bson::Document(d) = Bson::try_from(stage).map_err(|e| invalid(e.to_string()))? else {
            return Err(invalid(format!("stage {} is not a document", i + 1)));
        };
        if let Some(name) = d.keys().find(|k| WRITING_STAGES.contains(&k.as_str())) {
            return Err(invalid(format!(
                "{name} writes to a collection, so it is not run here"
            )));
        }
        pipeline.push(d);
    }
    Ok(pipeline)
}

fn index_key_text(v: &Bson) -> String {
    match v {
        Bson::Int32(n) => n.to_string(),
        Bson::Int64(n) => n.to_string(),
        Bson::Double(n) => n.to_string(),
        Bson::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A key pattern must name fields, each with a direction or an index kind.
fn check_index_keys(keys: &Document) -> AppResult<()> {
    if keys.is_empty() {
        return Err(AppError::Invalid(
            "Keys: name at least one field, such as { \"user_id\": 1 }".into(),
        ));
    }
    for (field, kind) in keys {
        let ok = match kind {
            Bson::Int32(n) => *n == 1 || *n == -1,
            Bson::Int64(n) => *n == 1 || *n == -1,
            Bson::Double(n) => *n == 1.0 || *n == -1.0,
            Bson::String(s) => INDEX_KINDS.contains(&s.as_str()),
            _ => false,
        };
        if !ok {
            return Err(AppError::Invalid(format!(
                "Keys: {field} must be 1, -1, or one of {}",
                INDEX_KINDS.join(", ")
            )));
        }
    }
    Ok(())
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
            let mut specs: Vec<(String, bool)> = Vec::new();
            while cursor.advance().await.map_err(failed)? {
                let spec = cursor.deserialize_current().map_err(failed)?;
                if spec.name.starts_with("system.") {
                    continue;
                }
                let view = matches!(spec.collection_type, CollectionType::View);
                specs.push((spec.name, view));
            }
            // Counts are independent round trips, so eight run at a time
            // (in order) instead of one after another. A view has no stored
            // count, and a login may lack the right to count: the explorer
            // then shows none.
            use futures_util::StreamExt;
            let handles: Vec<(mongodb::Collection<Document>, bool)> = specs
                .iter()
                .map(|(name, view)| (db.collection::<Document>(name), *view))
                .collect();
            let counts: Vec<Option<u64>> = futures_util::stream::iter(handles)
                .map(|(collection, view)| async move {
                    if view {
                        None
                    } else {
                        collection.estimated_document_count().await.ok()
                    }
                })
                .buffered(8)
                .collect()
                .await;
            let mut tables: Vec<TableInfo> = specs
                .into_iter()
                .zip(counts)
                .map(|((name, view), documents)| TableInfo {
                    name,
                    kind: if view {
                        TableKind::View
                    } else {
                        TableKind::Table
                    },
                    columns: Vec::new(),
                    documents,
                })
                .collect();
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

    fn writable(&self) -> AppResult<()> {
        if self.read_only {
            return Err(AppError::Invalid(
                "This data source is read-only. Untick Read-only in its settings to change documents or indexes.".into(),
            ));
        }
        Ok(())
    }

    /// The collection to act on. Names go to the driver as values, never into
    /// text, but a blank or system name is still refused for writes.
    fn target(&self, database: &str, collection: &str) -> AppResult<mongodb::Collection<Document>> {
        let bad = database.trim().is_empty()
            || collection.trim().is_empty()
            || collection.starts_with("system.")
            || database.contains('\0')
            || collection.contains('\0');
        if bad {
            return Err(AppError::Invalid("Choose a collection to work on".into()));
        }
        Ok(self
            .client
            .database(database)
            .collection::<Document>(collection))
    }

    /// Add a document. Returns its `_id` as canonical Extended JSON.
    pub async fn insert(
        &self,
        database: &str,
        collection: &str,
        document: &str,
    ) -> AppResult<Value> {
        self.writable()?;
        let document = parse_required("Document", document)?;
        let result = self
            .target(database, collection)?
            .insert_one(document)
            .await
            .map_err(failed)?;
        Ok(result.inserted_id.into_canonical_extjson())
    }

    /// Replace the document whose `_id` is `id` with `document`. The id is
    /// matched with `$eq`, so a value such as `{ "$ne": null }` is compared as
    /// it is written and never read as an operator. The `_id`
    /// cannot change, and the document must still exist.
    pub async fn replace(
        &self,
        database: &str,
        collection: &str,
        id: &str,
        document: &str,
    ) -> AppResult<()> {
        self.writable()?;
        let id = parse_value("_id", id)?;
        let document = parse_required("Document", document)?;
        if let Some(new) = document.get("_id")
            && *new != id
        {
            return Err(AppError::Invalid(
                "The _id of a document cannot be changed. Insert a new document instead.".into(),
            ));
        }
        let result = self
            .target(database, collection)?
            .replace_one(doc! { "_id": { "$eq": id } }, document)
            .await
            .map_err(failed)?;
        if result.matched_count != 1 {
            return Err(AppError::Invalid(
                "That document no longer exists, so nothing was saved.".into(),
            ));
        }
        Ok(())
    }

    /// Delete the document whose `_id` is `id`.
    pub async fn delete(&self, database: &str, collection: &str, id: &str) -> AppResult<()> {
        self.writable()?;
        let id = parse_value("_id", id)?;
        let result = self
            .target(database, collection)?
            .delete_one(doc! { "_id": { "$eq": id } })
            .await
            .map_err(failed)?;
        if result.deleted_count != 1 {
            return Err(AppError::Invalid(
                "That document no longer exists, so nothing was deleted.".into(),
            ));
        }
        Ok(())
    }

    pub async fn indexes(&self, database: &str, collection: &str) -> AppResult<Vec<IndexInfo>> {
        let mut cursor = self
            .client
            .database(database)
            .collection::<Document>(collection)
            .list_indexes()
            .await
            .map_err(failed)?;
        let mut found = Vec::new();
        while cursor.advance().await.map_err(failed)? {
            let model = cursor.deserialize_current().map_err(failed)?;
            let options = model.options.unwrap_or_default();
            found.push(IndexInfo {
                name: options.name.unwrap_or_default(),
                keys: model
                    .keys
                    .iter()
                    .map(|(k, v)| (k.clone(), index_key_text(v)))
                    .collect(),
                unique: options.unique.unwrap_or(false),
                sparse: options.sparse.unwrap_or(false),
                ttl_seconds: options.expire_after.map(|d| d.as_secs()),
                partial_filter: options
                    .partial_filter_expression
                    .map(|d| Bson::Document(d).into_canonical_extjson()),
            });
        }
        Ok(found)
    }

    /// Build an index. Returns the name the server gave it.
    pub async fn create_index(&self, request: &IndexRequest) -> AppResult<String> {
        self.writable()?;
        let keys = parse_document("Keys", &request.keys)?;
        check_index_keys(&keys)?;
        let partial = parse_document("Partial filter", &request.partial_filter)?;
        let mut options = mongodb::options::IndexOptions::default();
        let name = request.name.trim();
        if !name.is_empty() {
            options.name = Some(name.to_string());
        }
        options.unique = request.unique.then_some(true);
        options.sparse = request.sparse.then_some(true);
        options.expire_after = request.ttl_seconds.map(Duration::from_secs);
        if !partial.is_empty() {
            options.partial_filter_expression = Some(partial);
        }
        let mut model = mongodb::IndexModel::default();
        model.keys = keys;
        model.options = Some(options);
        let created = self
            .target(&request.database, &request.collection)?
            .create_index(model)
            .await
            .map_err(failed)?;
        Ok(created.index_name)
    }

    pub async fn drop_index(&self, database: &str, collection: &str, name: &str) -> AppResult<()> {
        self.writable()?;
        if name == "_id_" {
            return Err(AppError::Invalid("The _id index cannot be dropped".into()));
        }
        if name.trim().is_empty() {
            return Err(AppError::Invalid("Choose an index to drop".into()));
        }
        self.target(database, collection)?
            .drop_index(name)
            .await
            .map_err(failed)
    }

    /// Run a read-only pipeline. `$out` and `$merge` are refused.
    pub async fn aggregate(
        &self,
        database: &str,
        collection: &str,
        pipeline: &str,
    ) -> AppResult<AggregateResult> {
        let pipeline = parse_pipeline(pipeline)?;
        let started = std::time::Instant::now();
        let mut cursor = self
            .client
            .database(database)
            .collection::<Document>(collection)
            .aggregate(pipeline)
            .max_time(self.query_timeout)
            .await
            .map_err(failed)?;
        let (mut documents, mut bytes) = (Vec::new(), 0);
        let (mut capped, mut truncated) = (false, false);
        while cursor.advance().await.map_err(failed)? {
            if documents.len() as i64 >= MAX_LIMIT {
                capped = true;
                break;
            }
            bytes += cursor.current().as_bytes().len();
            if bytes > MAX_RESULT_BYTES && !documents.is_empty() {
                truncated = true;
                break;
            }
            let document = cursor.deserialize_current().map_err(failed)?;
            documents.push(Bson::Document(document).into_canonical_extjson());
        }
        Ok(AggregateResult {
            documents,
            capped,
            truncated,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// Every document a query matches, for export. Refuses more than
    /// `MAX_EXPORT_DOCUMENTS` instead of quietly leaving some out.
    pub async fn export_documents(&self, request: &ExportRequest) -> AppResult<Vec<Value>> {
        let filter = parse_document("Filter", &request.filter)?;
        let mut sort = parse_document("Sort", &request.sort)?;
        if sort.is_empty() {
            sort.insert("_id", 1_i32);
        }
        let project = parse_document("Project", &request.project)?;
        let collection = self
            .client
            .database(&request.database)
            .collection::<Document>(&request.collection);
        let mut find = collection.find(filter).sort(sort);
        if !project.is_empty() {
            find = find.projection(project);
        }
        let mut cursor = find.await.map_err(failed)?;
        let (mut documents, mut bytes) = (Vec::new(), 0);
        while cursor.advance().await.map_err(failed)? {
            if documents.len() >= MAX_EXPORT_DOCUMENTS {
                return Err(AppError::Invalid(format!(
                    "More than {MAX_EXPORT_DOCUMENTS} documents match. Narrow the filter and export again."
                )));
            }
            bytes += cursor.current().as_bytes().len();
            if bytes > MAX_EXPORT_BYTES {
                return Err(AppError::Invalid(
                    "The documents are larger than 128 MB. Narrow the filter or project fewer fields.".into(),
                ));
            }
            let document = cursor.deserialize_current().map_err(failed)?;
            documents.push(Bson::Document(document).into_canonical_extjson());
        }
        Ok(documents)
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
        let edited =
            format!(r#"{{ "_id": {id_text}, "name": "a2", "n": {{ "$numberLong": "5" }} }}"#);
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
}
