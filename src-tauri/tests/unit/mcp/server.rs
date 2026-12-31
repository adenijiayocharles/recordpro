use super::*;
use crate::mcp::service::Call;
use futures_util::future::BoxFuture;
use serde_json::json;
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};

#[derive(Default)]
struct Echo(Mutex<Vec<(String, Call)>>);

impl Handler for Echo {
    fn call<'a>(&'a self, client: &'a str, call: Call) -> BoxFuture<'a, Result<Value, Refusal>> {
        self.0.lock().unwrap().push((client.into(), call.clone()));
        Box::pin(async move {
            match call {
                Call::RunQuery { .. } => Err(Refusal::new("The user did not allow this query")),
                _ => Ok(json!({ "sources": [] })),
            }
        })
    }
}

struct Client {
    to: tokio::io::DuplexStream,
    from: Lines<BufReader<tokio::io::DuplexStream>>,
}

impl Client {
    async fn send(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.to.write_all(line.as_bytes()).await.unwrap();
    }

    async fn ask(&mut self, id: u32, method: &str, params: Value) -> Value {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await;
        let line = tokio::time::timeout(Duration::from_secs(5), self.from.next_line())
            .await
            .expect("no reply")
            .unwrap()
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }
}

#[tokio::test]
async fn the_protocol_lists_five_tools_and_passes_calls_on() {
    let handler = Arc::new(Echo::default());
    let (to, their_in) = tokio::io::duplex(1 << 16);
    let (their_out, from) = tokio::io::duplex(1 << 16);
    let server = tokio::spawn(serve(their_in, their_out, handler.clone()));
    let mut client = Client {
        to,
        from: BufReader::new(from).lines(),
    };

    let hello = client
        .ask(
            1,
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "1" } }),
        )
        .await;
    assert_eq!(hello["result"]["serverInfo"]["name"], "recordpro");
    client
        .send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await;

    let listed = client.ask(2, "tools/list", json!({})).await;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "list_sources",
            "list_tables",
            "describe_table",
            "run_query",
            "explain_query"
        ]
    );

    let ok = client
        .ask(3, "tools/call", json!({ "name": "list_sources" }))
        .await;
    assert_eq!(ok["result"]["structuredContent"], json!({ "sources": [] }));

    let refused = client
        .ask(
            4,
            "tools/call",
            json!({ "name": "run_query", "arguments": { "source": "s", "sql": "SELECT 1" } }),
        )
        .await;
    assert_eq!(refused["result"]["isError"], true);
    assert_eq!(
        refused["result"]["content"][0]["text"],
        "The user did not allow this query"
    );

    let short = client
        .ask(
            5,
            "tools/call",
            json!({ "name": "run_query", "arguments": {} }),
        )
        .await;
    assert_eq!(short["result"]["isError"], true);
    let unknown = client
        .ask(6, "tools/call", json!({ "name": "drop_everything" }))
        .await;
    assert!(unknown["error"].is_object(), "{unknown}");

    let calls = handler.0.lock().unwrap().clone();
    assert_eq!(
        calls,
        [
            ("claude-code".to_string(), Call::ListSources),
            (
                "claude-code".to_string(),
                Call::RunQuery {
                    source: "s".into(),
                    sql: "SELECT 1".into()
                }
            ),
        ]
    );

    // The assistant going away ends the server.
    drop(client);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("still serving")
        .unwrap()
        .unwrap();
}
