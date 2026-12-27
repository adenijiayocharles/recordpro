# Schema Export Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Export a schema's structure, data or both, with a choice of object kinds, to a file that rebuilds a working copy on another server.

**Architecture:** A new `transfer/schema_export/` module writes to one output (file, progress, cancel). The built-in exporter orders objects by their dependencies and has the server itself write every value as a SQL literal. A second path runs `pg_dump`/`pg_restore` or `mysqldump`.

**Tech Stack:** Rust, sqlx 0.9, Tauri 2 (`ipc::Channel`), React, vitest.

**Spec:** `docs/superpowers/specs/2026-12-26-schema-export-design.md`

## Global Constraints

- PostgreSQL, MySQL, SQLite only. No conversion between them.
- A cancelled or failed export leaves no file (`export::FileSink`).
- Grants and owners are off by default; every other kind is on.
- Passwords never on a command line or in a log. PostgreSQL: child environment. MySQL: 0600 temporary option file, removed afterwards.
- Never weaken a connection's SSL settings. If a tool cannot take one faithfully, use the built-in exporter.
- Never switch exporters silently.
- Dynamic SQL uses `AssertSqlSafe`; names go through `db::quote`.
- Tests live in `src-tauri/tests/unit/<module path>.rs`, linked with `#[path]`; front-end tests in `src/tests/`.
- Work on `feat/schema-export` off `development`. Commit per task; no push or PR unless asked.

## Review Focus

1. Names with capitals, spaces, quotes, dots or reserved words: the script loads and names are unchanged. (Tasks 2, 3, 4, 8)
2. A foreign key, type or view reaching into another schema: listed as not included before saving, never dropped silently. (Task 3)
3. No permission to read a routine body (MySQL returns NULL): the export fails naming the object. (Task 4)
4. Cancel or a full disk mid-data: no file and no `.part` left, and an existing file is untouched. (Task 1)
5. A single row larger than the INSERT batch size: written as its own statement, not cut. (Task 2)

## Testing setup

Use throwaway servers in the scratch directory, never the user's own databases.

- PostgreSQL: `initdb` and `pg_ctl` from `/Applications/Postgres.app/Contents/Versions/18/bin`, port 55432.
- MySQL: `mysqld --initialize-insecure` from `/opt/homebrew/opt/mysql@8.4/bin`, port 33306.
- Set `RECORDPRO_TEST_PG_*` / `RECORDPRO_TEST_MYSQL_*` and run `cargo test schema_export -- --test-threads=1`.

A live test that is skipped does not count as passing.

## Files

In `src-tauri/src/transfer/schema_export/`: `mod.rs` (types, dispatch), `output.rs`, `data.rs` (literals, INSERT batching), `order.rs` (dependency sort), `sqlite.rs`, `postgres.rs`, `mysql.rs`, `tools/{mod,find,postgres,mysql}.rs`. Also `commands/schema_export.rs`, `src/lib/db/exportChoices.ts`, `src/components/dialogs/ExportSchemaDialog.tsx`. `transfer/schema_ddl.rs` and its test are removed in Task 6.

---

### Task 1: Types and output

**Files:** Create `schema_export/{mod,output}.rs`; Test `tests/unit/transfer/schema_export/output.rs`

**Produces:**
```rust
pub enum Contents { StructureAndData, Structure, Data }          // serde snake_case
pub enum ObjectKind { Tables, Views, MaterializedViews, Functions, Triggers, Events, Types, Sequences, Grants } // Ord
pub struct ExportRequest { pub schema: String, pub contents: Contents, pub kinds: BTreeSet<ObjectKind> }
pub struct Progress { pub bytes: u64, pub object: String }
pub struct Output; // wraps FileSink
impl Output {
    pub fn create(path: &str, overwrite: bool, cancel: Arc<AtomicBool>, on_progress: Box<dyn FnMut(Progress) + Send>) -> AppResult<Self>;
    pub fn object(&mut self, name: &str);
    pub fn write(&mut self, text: &str) -> AppResult<()>;   // Err("Export cancelled") once cancel is set
    pub fn finish(self) -> AppResult<(PathBuf, u64)>;
}
```

- [ ] Write tests: `cancel_leaves_nothing` (write, set cancel, next write errors with "Export cancelled", drop; folder is empty), `failure_keeps_an_existing_file` (existing target with `overwrite`, drop before `finish`; old contents intact, no `.part`), `finish_reports_bytes`.
- [ ] Run `cargo test schema_export::output`; expect compile failure.
- [ ] Implement. Report progress at most every 256 KB and on each `object`.
- [ ] Run again; expect 3 passed.
- [ ] Commit `feat: add the output for schema exports`.

### Task 2: Literals, data and SQLite

**Files:** Create `schema_export/{data,sqlite}.rs`; Test `tests/unit/transfer/schema_export/{data,sqlite}.rs`

**Consumes:** `Output`, `ExportRequest`.
**Produces:**
```rust
pub const BATCH_BYTES: usize = 512 * 1024;
pub struct Inserts { /* prefix "INSERT INTO t (cols) [OVERRIDING SYSTEM VALUE] VALUES " */ }
impl Inserts {
    pub fn new(prefix: String) -> Self;
    pub fn row(&mut self, literals: &[String], out: &mut Output) -> AppResult<()>;
    pub fn flush(&mut self, out: &mut Output) -> AppResult<()>;
}
pub async fn sqlite::export(pool: &SqlitePool, req: &ExportRequest, out: &mut Output) -> AppResult<()>;
```

Values are never read through `row_values` (it turns binary into `<binary N bytes>`). Select server-made literals: SQLite `quote("col")`.

- [ ] Test `a_row_bigger_than_a_batch_is_its_own_statement`: rows of 10 bytes, 2×`BATCH_BYTES`, 10 bytes give 3 statements and the big literal is whole.
- [ ] Test `sqlite_round_trip` with two in-memory databases: a table `"Order.Items"` with a reserved-word column, text holding `'`, `\`, newline and NUL, a blob `X'00FF'`, `i64::MAX`, `0.1`, NULL, a generated column, an AUTOINCREMENT table, an index, a view reading a view, a trigger, and a child that sorts before its parent. Assert every `SELECT quote(col)` matches, object names match, and the trigger did not fire during load (its log table is equal).
- [ ] Test `sqlite_contents_and_kinds`: `Structure` has no `INSERT`; `Data` has no `CREATE`; unticking `Views` leaves no `CREATE VIEW`.
- [ ] Run; expect failure. Implement: header, `PRAGMA foreign_keys=OFF; BEGIN;`, tables, data, `sqlite_sequence`, indexes, views (move `in_dependency_order` here), triggers, `COMMIT;`. Read all on one connection inside a transaction.
- [ ] Run; expect pass. Commit `feat: export SQLite structure and data`.

### Task 3: Built-in PostgreSQL

**Files:** Create `schema_export/{order,postgres}.rs`; Modify `db/detail.rs` (`DdlOptions`), `db/detail/postgres.rs` (`DdlParts`); Test `tests/unit/transfer/schema_export/{order,postgres}.rs`

**Produces:**
```rust
pub fn order::sort(nodes: &[String], edges: &[(usize, usize)] /* (needs, needed) */) -> Vec<usize>; // stable; cycles keep input order
pub async fn postgres::export(pool: &PgPool, req: &ExportRequest, out: &mut Output) -> AppResult<()>;
pub async fn postgres::unsupported(pool: &PgPool, schema: &str) -> AppResult<Vec<String>>;
```
`DdlOptions` gains `keep_sequences: bool` (skip `serial_form`; default false). `DdlParts` gains `indexes: String`, split from `create`; `table_ddl` still concatenates to today's text.

Script order: preamble (`SET standard_conforming_strings = on; SET check_function_bodies = off; SET client_encoding = 'UTF8';`), schema, then types, sequences, functions, tables and views **in one dependency order from `pg_depend`**, data, `setval`, `ALTER SEQUENCE … OWNED BY`, indexes, foreign keys, `REFRESH MATERIALIZED VIEW`, triggers, comments, grants. This replaces the spec's fixed kind order, which cannot express a table default calling a function or a function returning a table type.

Data literals: `quote_nullable(col::text)` on one `REPEATABLE READ` connection with `DateStyle=ISO`, `IntervalStyle=postgres`, `bytea_output=hex`, `extra_float_digits=1`. Generated columns omitted; identity ALWAYS adds `OVERRIDING SYSTEM VALUE`. For `Data` only, order tables by foreign keys and put a header warning on cycles and on triggers firing in the target.

- [ ] Test `order::sort`: chain, diamond, cycle, and unrelated nodes keep input order.
- [ ] Test `live_postgres_round_trip`: schema `"Rp Exp"` holding an enum, domain, composite type, standalone and serial and identity sequences, a function used by a default and a check, a function returning a table type, a procedure, a materialized view, a view on a view, a trigger, a circular FK pair, and rows with arrays, `jsonb`, `bytea`, `numeric` of 40 digits, `NaN`, `-Infinity`, a BC date, `timestamptz`, backslashes and quotes. Export, `DROP SCHEMA … CASCADE`, replay with `raw_sql`, then compare a per-table ordered `row::text` dump, the object list from `pg_class`/`pg_proc`/`pg_type`, and the next value of each sequence.
- [ ] Test `live_postgres_lists_what_it_leaves_out`: an aggregate, a partitioned table, a row security policy and a FK into another schema each appear in `unsupported` and in the script header.
- [ ] Run; expect failure. Implement. Keep `ddl` tests in `db::detail` passing.
- [ ] Run; expect pass. Commit `feat: export PostgreSQL structure and data`.

### Task 4: Built-in MySQL

**Files:** Create `schema_export/mysql.rs`; Test `tests/unit/transfer/schema_export/mysql.rs`

**Produces:** `pub async fn mysql::export(pool: &MySqlPool, req, out)`, `mysql::unsupported(pool, schema)`, `pub fn strip_definer(sql: &str) -> String`.

Preamble: `SET NAMES utf8mb4; SET time_zone = '+00:00'; SET sql_mode = 'NO_AUTO_VALUE_ON_ZERO'; SET FOREIGN_KEY_CHECKS = 0;`. The reading connection uses the same time zone and `START TRANSACTION WITH CONSISTENT SNAPSHOT`. Literals: `QUOTE(col)`; binary, blob and geometry `IF(col IS NULL,'NULL',CONCAT('X''',HEX(col),''''))`; `BIT` as `b'…'`. Routines, triggers and events are wrapped in `DELIMITER ;;`, each with its own recorded `sql_mode`.

- [ ] Test `strip_definer`: ``CREATE DEFINER=`a`@`%` PROCEDURE`` and the view form lose the clause; the same text inside a string literal is untouched.
- [ ] Test `live_mysql_round_trip`: database `Rp Exp` with a procedure, function, trigger, event, views, AUTO_INCREMENT with a 0 value, generated column, `BIT`, `VARBINARY`, `FLOAT`, `DECIMAL(40,10)`, `JSON`, `ENUM`, `SET`, geometry, zero date, `TIMESTAMP`, a 4-byte emoji. Export, drop, load with the `mysql` client, compare `CHECKSUM TABLE`, per-column `HEX` dumps and object lists.
- [ ] Test `live_mysql_unreadable_routine_is_an_error`: a user with SELECT but no routine rights gets an `Err` naming the procedure.
- [ ] Run; expect failure. Implement. A `FLOAT` mismatch means selecting it as `CAST(col AS DOUBLE)`.
- [ ] Run; expect pass. Commit `feat: export MySQL structure and data`.

### Task 5: Info and commands

**Files:** Create `commands/schema_export.rs`; Modify `lib.rs`, `connection/state.rs`, `schema_export/mod.rs`; Test `tests/unit/transfer/schema_export/info.rs`

**Produces:**
```rust
pub struct KindCount { pub kind: ObjectKind, pub count: u64 }
pub struct ExportInfo { pub kinds: Vec<KindCount>, pub needs: Vec<(ObjectKind, ObjectKind)>, pub not_included: Vec<String> }
pub struct ExportReport { pub path: String, pub bytes: u64, pub exporter: String }
// commands
schema_export_info(id, schema) -> ExportInfo
schema_export(id, job: String, request: ExportRequest, path, overwrite, on_progress: Channel<Progress>) -> ExportReport
cancel_export(job: String)
```
`AppState` gains `exports: Mutex<HashMap<String, Arc<AtomicBool>>>`; the entry is removed however the export ends.

- [ ] Test on SQLite: kinds with count 0 are absent; a view yields `needs` `(Views, Tables)`.
- [ ] Test: MongoDB and Redis return `db::not_sql()`.
- [ ] Run; expect failure. Implement. Read-only sources are allowed.
- [ ] Run `cargo test && cargo clippy --all-targets`; expect clean. Commit `feat: add schema export commands`.

### Task 6: The dialog

**Files:** Create `src/lib/db/exportChoices.ts`; Modify `ExportSchemaDialog.tsx`, `lib/api.ts`; Delete `transfer/schema_ddl.rs`, its test and command; Test `src/tests/lib/db/exportChoices.test.ts`, `src/tests/components/dialogs/ExportSchemaDialog.test.tsx` (rewrite)

**Produces:**
```ts
export function initialKinds(info: ExportInfo): Set<ObjectKind>            // all but "grants"
export function enabledKinds(info, contents: Contents): Set<ObjectKind>    // data: tables, sequences
export function missingNeeds(info, chosen: Set<ObjectKind>): string[]      // "Views use Tables, which are not ticked"
api.schemaExportInfo, api.schemaExport(id, job, request, path, overwrite, onProgress), api.cancelExport(job), api.schemaPreview(id, request): Promise<string>
```
`schema_preview` is a new command for `Structure` only: it runs the export to a temporary file and returns it, or errors past 2 MB.

- [ ] Tests for the three helpers with those exact rules.
- [ ] Dialog tests: only reported kinds are shown; preview appears for Structure only; Save calls `schemaExport` with the ticked kinds; progress bytes show; Cancel calls `cancelExport`; `not_included` is listed; nothing ticked disables Save.
- [ ] Run `pnpm test`; expect failure. Implement with the shared `Dialog`, theme variables only.
- [ ] Run `pnpm test && pnpm exec tsc --noEmit && pnpm lint`; expect clean.
- [ ] Update the "Export schema" bullet in `CLAUDE.md`. Commit `feat: choose what a schema export contains`.

### Task 7: Finding the tools

**Files:** Create `schema_export/tools/{mod,find}.rs`; Modify `lib/app/settings.ts`, `SettingsDialog.tsx`; Test `tests/unit/transfer/schema_export/tools/find.rs`

**Produces:**
```rust
pub struct Tool { pub path: PathBuf, pub major: u32, pub mariadb: bool }
pub fn find(name: &str, extra: Option<&Path>, dirs: &[PathBuf]) -> Option<Tool>;
pub fn default_dirs() -> Vec<PathBuf>; // PATH, /opt/homebrew/{bin,opt/*/bin}, /usr/local/{bin,mysql/bin}, Postgres.app Versions/*/bin
pub fn parse_version(output: &str) -> Option<(u32, bool)>;
pub enum ToolStatus { Ready { label: String }, Unavailable { reason: String } }
```
Settings gains `toolsDir: string` (Query execution section, "Database tools folder"), passed to info and export.

- [ ] Tests: `parse_version` on `pg_dump (PostgreSQL) 18.1 (Postgres.app)`, `mysqldump  Ver 8.4.13 for macos…`, a MariaDB line; the settings folder wins over `dirs`; among several, the newest major wins.
- [ ] Test: `pg_dump` older than the server gives `Unavailable` with "pg_dump 15 is older than the server (17)".
- [ ] Run; fail; implement; pass. Commit `feat: find the database dump tools`.

### Task 8: pg_dump path

**Files:** Create `schema_export/tools/postgres.rs`; Modify `connection/state.rs` (`pub fn tunnel_port(&self) -> Option<u16>`); Test `tests/unit/transfer/schema_export/tools/postgres.rs`

**Produces:**
```rust
pub fn env(config: &ConnectionConfig, password: Option<&str>, tunnel_port: Option<u16>) -> Result<Vec<(String, String)>, String /* why not */>;
pub fn filter_list(list: &str, kinds: &BTreeSet<ObjectKind>, contents: Contents) -> String;
pub async fn export(tools: (&Tool, &Tool), env, req, out: &mut Output) -> AppResult<()>;
```
Dump with `-Fc -n "<schema>"` (quoted pattern) plus `--no-owner --no-privileges` unless grants; restore with `-L list -f tmp.sql`; stream that into `Output`. Temporary files are 0600 and removed. Tunnel: `PGHOST` = real host, `PGHOSTADDR=127.0.0.1`. Verify mode with no CA: `PGSSLROOTCERT=system` for verify-full on pg_dump ≥16, otherwise unavailable. Cancel kills the child. Header says to load with `psql`.

- [ ] Tests for `env`: each `SslMode`, tunnel, password absent from any argument, the unavailable case.
- [ ] Test `filter_list` on a real `pg_restore -l` fixture: unticking Functions drops `FUNCTION`, `PROCEDURE` and their `COMMENT`/`ACL` lines; Views does not drop materialized views; Data keeps only `TABLE DATA` and `SEQUENCE SET`.
- [ ] Test `live_pg_dump_round_trip`: the Task 3 schema, loaded with `psql -v ON_ERROR_STOP=1`, same comparisons.
- [ ] Run; fail; implement; pass. Commit `feat: export PostgreSQL with pg_dump`.

### Task 9: mysqldump path

**Files:** Create `schema_export/tools/mysql.rs`; Test `tests/unit/transfer/schema_export/tools/mysql.rs`

**Produces:**
```rust
pub fn args(config, option_file: &Path, req, views: &[String], tables: &[String], tool: &Tool, tunnel_port) -> Result<Vec<String>, String>;
pub fn option_file(password: &str) -> String;
pub async fn export(tool: &Tool, ..., out: &mut Output) -> AppResult<()>;
```
`--defaults-extra-file` comes first. Always `--single-transaction --hex-blob --no-tablespaces`, `--set-gtid-purged=OFF` unless MariaDB. Data only: `--no-create-info --skip-triggers`. Write our own `CREATE DATABASE IF NOT EXISTS` and `USE`. `DEFINER` stripped with `strip_definer`, line by line, never on `INSERT` lines. Verify modes without a CA, or identity checks through a tunnel: unavailable.

- [ ] Tests: the flag sets above per contents and kinds; `option_file` escapes `"`, `\` and `#`; the password is not in `args`.
- [ ] Test `live_mysqldump_round_trip`: the Task 4 schema, same comparisons.
- [ ] Run; fail; implement; pass. Commit `feat: export MySQL with mysqldump`.

### Task 10: Choose the exporter

**Files:** Modify `schema_export/mod.rs`, `commands/schema_export.rs`, `ExportSchemaDialog.tsx`, `CLAUDE.md`; Test both dialog and info tests

**Produces:** `ExportRequest.engine: Engine { Tool, BuiltIn }`, `ExportInfo.tool: ToolStatus`.

- [ ] Tests: `Ready` shows "Using pg_dump 18" and sends `tool`; `Unavailable` shows the reason and sends `built_in`; a tool failure shows its error and a "Use the built-in exporter" button, and nothing is retried until it is pressed.
- [ ] Test: SQLite is always `built_in`.
- [ ] Run; fail; implement; pass.
- [ ] Run everything: `pnpm test`, `tsc`, `lint`, `cargo test` with both live servers, `cargo clippy --all-targets`.
- [ ] Commit `feat: use the dump tools for schema export when installed`.
