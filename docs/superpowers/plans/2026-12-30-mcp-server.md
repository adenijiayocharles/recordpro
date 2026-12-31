# MCP Server Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** AI assistants can read schemas and run read-only queries through RecordPro, with approval and a live log when the app is open.

**Architecture:** `recordpro --mcp` speaks MCP over stdio. All deciding and querying is one `mcp::Service`, with approval behind an `Approver` trait. With the app closed the process runs its own `Service`; with the app open it forwards each call over a local socket to the app's `Service`.

**Tech Stack:** Rust (`rmcp`, `sqlx`, `tokio`), Tauri 2, React, TypeScript, vitest.

**Spec:** `docs/superpowers/specs/2026-12-30-mcp-server-design.md`

## Global Constraints

- PostgreSQL, MySQL and SQLite only. Read-only only. No network port.
- AI access is Off, Ask or Allow; Off by default; production is never Allow.
- At most 100 rows and 256 KB per query. Approval times out after 60 s. Explain never uses Analyze.
- No password, host or user name in anything RecordPro itself says to the assistant.
- Rust tests live in `src-tauri/tests/unit/<same path>.rs`, linked with `#[path]`.
- Only `lib/api.ts` calls `invoke`. Colours are existing tokens or `--k-*` variables.
- Branch `feat/mcp-server` off `development`. Commit prefixes `feat:`/`fix:`/`chore:`/`build:`, never mentioning stages or tasks. No push, PR or merge unless asked.
- After adding a dependency run `node scripts/third-party-notices.mjs`.

## Review Focus

1. A database error that names the login (MySQL: `denied to user 'u'@'h'`) reaches the assistant with it removed (Task 3).
2. Access turned Off, or the source edited, while `--mcp` holds a connection: the next call obeys the new settings (Task 3).
3. A slow query (`SELECT pg_sleep(1000)`) stops at the source's time limit, on the server too (Task 2).
4. One enormous cell does not break the 256 KB limit (Task 2).
5. A socket file left by a crash does not stop the app listening, or make `--mcp` hang (Task 6).

## Files

| Path | Holds |
|---|---|
| `src-tauri/src/mcp/mod.rs` | `Refusal`, module list |
| `src-tauri/src/mcp/query.rs` | The read-only run and explain |
| `src-tauri/src/mcp/service.rs` | Access rules, tools, redaction, records |
| `src-tauri/src/mcp/server.rs` | MCP protocol over stdio |
| `src-tauri/src/mcp/paths.rs` | Data folder without Tauri, stop-all flag |
| `src-tauri/src/mcp/socket.rs` | App listens, `--mcp` forwards |
| `src-tauri/src/mcp/approval.rs` | Waiting requests, grants, activity |
| `src-tauri/src/commands/ai.rs` | Window commands |
| `src/components/layout/AiPanel.tsx`, `src/lib/hooks/useAiActivity.ts` | The panel |

---

## Part 1: works with the app closed

### Task 1: AI access setting

**Files:** Modify `src-tauri/src/connection/config.rs`, `src/lib/types.ts`, `src/components/dialogs/ConnectDialog.tsx`, `src/components/dialogs/connect/GeneralTab.tsx`. Test `src-tauri/tests/unit/connection/config.rs`, `src/tests/components/dialogs/connect/GeneralTab.test.tsx`.

**Produces:** `enum AiAccess { Off, Ask, Allow }` (serde lowercase, default `Off`); `AdvancedConfig.ai_access`; `ConnectionConfig::effective_ai_access(&self) -> AiAccess`; TS `ai_access: "off" | "ask" | "allow"`.

- [ ] Write failing tests:

```rust
#[test]
fn ai_access_is_off_by_default_and_production_is_never_allow() {
    let old: AdvancedConfig = serde_json::from_str("{}").unwrap();
    assert_eq!(old.ai_access, AiAccess::Off);
    let mut c = ConnectionConfig::sqlite("1".into(), "a".into(), "/tmp/a".into());
    c.advanced.ai_access = AiAccess::Allow;
    c.advanced.production = true;
    assert_eq!(c.effective_ai_access(), AiAccess::Ask);
    c.driver = Driver::Redis;
    assert_eq!(c.effective_ai_access(), AiAccess::Off);
}
```

```tsx
// GeneralTab: a select labelled "AI access" with Off, Ask, Allow
it("does not offer Allow on a production source");      // option "Allow" is disabled
it("moves Allow to Ask when Production is ticked");     // patchAdv gets { production: true, ai_access: "ask" }
it("is absent for MongoDB and Redis");
```

- [ ] Run `cargo test ai_access` and `pnpm test GeneralTab`; expect failures.
- [ ] Implement. Under the select, one line: "Lets AI assistants read this source. Rows they read go to their provider."
- [ ] Run both again and `pnpm exec tsc --noEmit`; expect pass.
- [ ] Commit `feat: add an AI access setting to data sources`.

### Task 2: Read-only run and explain

**Files:** Create `src-tauri/src/mcp/mod.rs`, `mcp/query.rs`, `tests/unit/mcp/query.rs`. Modify `lib.rs` (`mod mcp;`).

**Consumes:** `Connections::{session, cancel, end_session, get}`, `detail::{is_single_statement, read_only_violation}`, `Db::explain`.

**Produces:**

```rust
pub struct Refusal(pub String);
pub const MAX_ROWS: usize = 100;
pub const MAX_BYTES: usize = 256 * 1024;
#[derive(Serialize)]
pub struct Answer { pub columns: Vec<String>, pub rows: Vec<Vec<serde_json::Value>>, pub truncated: bool, pub elapsed_ms: u64 }
pub async fn run_read_only(conns: &Connections, id: &str, job: &str, sql: &str) -> Result<Answer, Refusal>;
pub async fn explain(conns: &Connections, id: &str, sql: &str) -> Result<String, Refusal>;
```

- [ ] Write failing tests on a SQLite file: `writes_are_refused` (each of `DELETE FROM t`, `SELECT 1; DROP TABLE t`, `WITH x AS (DELETE FROM t) SELECT 1`, `SELECT * INTO n FROM t`, `ATTACH 'x' AS y`, `PRAGMA query_only=0`, `SELECT 1 /* x */` is `Err`, and the row count of `t` is unchanged); `rows_are_capped` (250 rows gives 100 and `truncated`); `a_huge_cell_is_cut` (a 1 MB text gives a serialised answer of at most `MAX_BYTES` and `truncated`); `explain_refuses_a_write`.
- [ ] Add live tests for PostgreSQL and MySQL, skipped like the others: a function or `SELECT … INTO OUTFILE` cannot write; `pg_sleep(1000)` / `SLEEP(1000)` with `query_timeout_secs = 1` returns within 5 s and is gone from the server's process list.
- [ ] Run `cargo test mcp::query`; expect failure.
- [ ] Implement in this order: single statement; `read_only_violation`; session named `job`; for PostgreSQL `BEGIN READ ONLY`, MySQL `START TRANSACTION READ ONLY`, then the statement, then `ROLLBACK` (fail closed, as `connection/run.rs` does), whatever the source's Read-only tick says; SQLite relies on the source being opened read-only (Task 3). Time limit and `cancel` as in `run.rs`. Always `end_session`. Trim rows to `MAX_BYTES` after `binary::cut_to_fit`.
- [ ] Run; expect pass. Commit `feat: add a read-only query path for AI access`.

### Task 3: The service

**Files:** Create `mcp/service.rs`, `mcp/paths.rs`, `tests/unit/mcp/service.rs`. Modify `storage/history.rs` and its tests, `src/lib/types.ts`, the History view.

**Consumes:** Task 1, Task 2, `ConnectionStore`, `secrets::resolve`, `connection::state::open`, `History`.

**Produces:**

```rust
pub enum Call { ListSources, ListTables { source: String }, DescribeTable { source: String, schema: String, table: String },
                RunQuery { source: String, sql: String }, ExplainQuery { source: String, sql: String } }  // Serialize + Deserialize
pub struct ApprovalRequest { pub session: String, pub client: String, pub source_id: String, pub source: String, pub production: bool, pub sql: String }
pub enum Decision { Run, Refuse, Unavailable }
pub trait Approver: Send + Sync { fn approve<'a>(&'a self, r: ApprovalRequest) -> BoxFuture<'a, Decision>; }
pub struct Unattended;  // always Unavailable
impl Service {
    pub fn new(dir: PathBuf, secrets: Arc<dyn SecretStore>, history: History, approver: Arc<dyn Approver>) -> Self;
    pub async fn handle(&self, session: &str, client: &str, call: Call) -> Result<serde_json::Value, Refusal>;
}
pub fn data_dir() -> PathBuf;          // the same folder `lib::data_dir` gives the app
pub fn stopped(dir: &Path) -> bool;    // the file `ai-access-off` exists
// history: column `client TEXT` (NULL = typed by the user); NewEntry and HistoryEntry gain `client: Option<_>`
```

`source` is the data source id, as returned by `list_sources`.

- [ ] Write failing tests with a fake secret store and a fake approver:
  - `off_sources_are_not_listed_and_cannot_be_called` (same refusal as an unknown id)
  - `ask_reads_schema_but_needs_approval_to_query` (`Unattended` gives exactly "Open RecordPro to approve this")
  - `a_refused_query_does_not_run`
  - `changing_the_source_takes_effect_on_the_next_call` (run, set Off, run again is `Err`; change `file`, run reads the new file)
  - `stop_all_refuses_everything`
  - `replies_never_hold_connection_details`: `list_sources` JSON has only `id`, `name`, `driver`, `database`; a connection failure says "Could not connect to <name>. Open it in RecordPro to see why."; `redact("SELECT command denied to user 'bob'@'10.0.0.9' for table 't'", &cfg)` contains neither `bob` nor `10.0.0.9`
  - `queries_are_recorded_with_the_assistant_name`, and not when `record_history` is false
  - `data_dir_matches_the_app_identifier`
- [ ] Run `cargo test mcp::service`; expect failure.
- [ ] Implement. Re-read the store on every call and drop a cached connection whose saved config differs. Open with `advanced.read_only = true` on a copy, which opens SQLite read-only. `run_query` and `explain_query` need approval when the effective access is Ask. Open history with `History::open`, never `open_or_replace` (the app may hold the file). `redact` removes the config's host, user, SSH host and SSH user, and any `'…'@'…'`.
- [ ] Run; expect pass. Commit `feat: add the service that answers AI requests`.

### Task 4: `recordpro --mcp`

**Files:** Create `mcp/server.rs`, `tests/unit/mcp/server.rs`. Modify `main.rs`, `lib.rs`, `Cargo.toml`, `THIRD_PARTY_NOTICES.txt`.

**Produces:** `pub fn recordpro_lib::answer_mcp() -> bool` (true when `--mcp` was given; runs until stdin closes); `server::serve(reader, writer, handler)`, where `handler: Arc<dyn Handler>` has `async fn call(&self, client: &str, call: Call)`.

- [ ] Add `rmcp` with `cargo add rmcp --features server,transport-io`; read its docs for the resolved version.
- [ ] Write a failing test that drives `serve` over `tokio::io::duplex` with JSON-RPC lines: `initialize`, `tools/list` returns exactly `list_sources`, `list_tables`, `describe_table`, `run_query`, `explain_query`; `tools/call` passes `clientInfo.name` to the handler; a `Refusal` comes back as a tool result with `isError: true`.
- [ ] Run `cargo test mcp::server`; expect failure. Implement, with `main` calling `answer_askpass`, then `answer_mcp`, then `run`. Nothing but protocol goes to stdout.
- [ ] Run; expect pass. Commit `feat: run RecordPro as an MCP server`.

### Task 5: Prove it in a signed build

- [ ] Build with `pnpm package`. Set a PostgreSQL source with a saved password to Allow, then `claude mcp add recordpro -- <app>/Contents/MacOS/recordpro --mcp` and run a query. Expect rows and no Keychain prompt. If macOS prompts, stop and report it before Part 2.
- [ ] Windows: CI has no MCP client, so add a test in `src-tauri/tests/mcp_stdio.rs` that starts the built binary with `--mcp` and gets an `initialize` reply; it runs in the existing Windows job.
- [ ] Commit `build: check the MCP server answers from the built program`.

## Part 2: visible in the app

### Task 6: Socket

**Files:** Create `mcp/socket.rs`, `tests/unit/mcp/socket.rs`. Modify `lib.rs`.

**Produces:** `pub async fn listen(dir: &Path, service: Arc<Service>) -> AppResult<()>`; `pub async fn connect(dir: &Path) -> Option<Forwarder>`, `Forwarder: Handler`. One JSON object per line: `{client, call}` and `{ok}` or `{err}`. Each connection is one `session`.

- [ ] Failing tests: `a_call_goes_through_and_back`; `a_stale_socket_file_is_replaced` (a leftover file: `connect` gives `None` within 1 s, `listen` still works); `the_socket_is_private` (mode 0600, Unix); `a_dropped_app_is_an_error_not_a_rerun`.
- [ ] Implement: `dir/mcp.sock` on Unix; on Windows a named pipe whose name includes a hash of `dir`, with `first_pipe_instance(true)` and remote clients rejected. `--mcp` tries `connect` on each call and answers itself only when there is no app. A path too long for a Unix socket is logged to `errors.log` and the app carries on.
- [ ] Run `cargo test mcp::socket`; expect pass. Commit `feat: pass AI requests to the open app`.

### Task 7: Approval and activity

**Files:** Create `mcp/approval.rs`, `commands/ai.rs`, tests for both. Modify `lib.rs`, `lib/api.ts`.

**Consumes:** `Approver`, `ApprovalRequest`, `Decision`.

**Produces:** `Broker: Approver`; commands `ai_state() -> {stopped, waiting: [..], activity: [..]}`, `ai_decide(request: String, answer: "once" | "session" | "refuse")`, `ai_cancel(request: String)`, `ai_stop(stopped: bool)`; event `ai-changed`; TS `api.aiState/aiDecide/aiCancel/aiStop`. Activity keeps the last 200 entries in memory.

- [ ] Failing tests (paused tokio time): `unanswered_after_60_s_is_refused`; `session_allows_the_same_assistant_and_source_only`; `production_never_gets_a_session_grant`; `a_grant_ends_when_the_connection_closes`; `stop_refuses_what_is_waiting_and_cancels_what_is_running`. `commands.test.ts` covers the new commands.
- [ ] Run `cargo test mcp::approval` (fail), implement, run again with `pnpm test commands` (pass).
- [ ] Commit `feat: ask before an assistant runs a query`.

### Task 8: The panel and Settings

**Files:** Create `AiPanel.tsx`, `useAiActivity.ts`, tests. Modify `App.tsx`, `StatusBar.tsx`, `SettingsDialog.tsx`, `styles.css`, `CLAUDE.md`, `README.md`.

**Consumes:** Task 7's `api` calls and event.

- [ ] Failing component tests: a waiting request opens the panel and shows the whole statement with "Run once", "Allow until it disconnects" and "Refuse"; the middle button is absent on production; "Open" opens a console holding the statement without running it; control characters in the statement and assistant name are shown escaped; "Stop all AI access" calls `aiStop(true)` and becomes "Turn AI access back on".
- [ ] Implement. The status bar says "AI waiting for approval" while one waits. Settings gets an "AI access" section: the `claude mcp add recordpro -- <this program's path> --mcp` command and the JSON form for other clients, each with Copy (path from a new `ai_command` command), plus the three risks from the spec and the advice to use a read-only database user.
- [ ] Run `pnpm test`, `pnpm lint`, `pnpm exec tsc --noEmit`, `cargo test`, `cargo clippy --all-targets`, `cargo fmt --check`; expect all to pass.
- [ ] Check by hand in the built app: one Ask source and one Allow source from Claude Code.
- [ ] Commit `feat: show AI activity in the app`.
