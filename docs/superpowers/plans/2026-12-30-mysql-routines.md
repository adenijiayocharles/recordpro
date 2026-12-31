# MySQL and MariaDB routines Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Browse, read, edit, run, create and drop functions and stored procedures on MySQL and MariaDB.

**Architecture:** A new `db/routines` module holds the statement checks and the MySQL queries; `commands/routines.rs` exposes them. The window gets two Explorer folders and a `routine` tab. Routine code is always sent as one statement on its own connection.

**Tech Stack:** Tauri 2, sqlx 0.9 (`raw_sql`, text protocol), React, CodeMirror 6.

**Spec:** docs/superpowers/specs/2026-12-30-mysql-routines-design.md

## Global Constraints

- MySQL and MariaDB only. Other drivers get `db::not_sql()`.
- Read-only sources: viewing only. Save, drop and run are refused in Rust.
- Production sources: save, drop and run take `confirmed` and call `OpenConn::may_change`.
- MySQL's own databases (`is_system`): viewing only.
- Names are checked against the server's list, then quoted with `quote_ident`. Values use `db::quote::literal`.
- A failed save never leaves a routine missing without the user being told and given the old code.
- Commits use `feat:`/`fix:`/`chore:`, never mention tasks or phases. No push, PR or merge.

## Review Focus

- Text after the routine's `END` (`… END; DROP TABLE x`): refused before anything is sent. sqlx allows several statements in one `raw_sql` call, so this check is the only guard.
- A function on a server with binary logging that the user may not create: the trial fails and the original is untouched.
- A procedure returning many or huge results: every result is read to the end, extra rows are thrown away. Stopping early would abort the procedure half way.
- Names with backticks, quotes or spaces, and a body holding `;`, `END` or `BEGIN` inside strings and comments: saved unchanged.
- A tab left open while the routine changed or was dropped elsewhere: save is refused and says why.

## Shared types (used by every task)

`src-tauri/src/db/routines/mod.rs`, serialised `snake_case`/camelCase as the other db types are:

```rust
pub enum RoutineKind { Function, Procedure }
pub struct RoutineInfo { pub name: String, pub kind: RoutineKind }
pub enum ParamMode { In, Out, Inout }
pub struct Parameter { pub name: String, pub mode: ParamMode, pub data_type: String, pub type_label: String }
pub struct RoutineDetail {
    pub definition: Option<String>, // None when the server hides it
    pub sql_mode: String, pub charset: String, pub collation: String,
    pub parameters: Vec<Parameter>, pub returns: Option<String>,
}
pub struct SavePlan { pub statements: Vec<String>, pub grants: Vec<String>, pub grants_unknown: bool }
pub enum SaveOutcome {
    Saved { warnings: Vec<String> },          // grants that could not be restored
    Restored { error: String },               // new code failed, old code is back
    Lost { error: String, definition: String } // both failed
}
```

`definition`, `sql_mode`, `charset` and `collation` travel back with a save as `original: Option<RoutineDetail>`; `None` means a new routine.

---

### Task 1: Checking routine text

**Files:** Create `src-tauri/src/db/routines/{mod,text}.rs`; test `src-tauri/tests/unit/db/routines/text.rs`; modify `src-tauri/src/db/mod.rs`.

**Produces:**
- `pub struct Header { pub kind: RoutineKind, pub schema: Option<String>, pub name: String, pub name_span: std::ops::Range<usize>, pub create_end: usize }`
- `pub fn check_routine(sql: &str) -> AppResult<Header>`: one `CREATE [DEFINER=…] PROCEDURE|FUNCTION name …` statement.
- `pub fn with_name(sql: &str, header: &Header, name: &str) -> String`, `pub fn or_replace(sql: &str, header: &Header) -> String`

Depth rule for "one statement": `BEGIN` and `CASE` open, a plain `END` or `END CASE` closes, `END IF|LOOP|WHILE|REPEAT` neither. A `;` at depth 0 may be followed only by blanks and comments, and the depth must end at 0. Build on `words::statements(Driver::Mysql, …)`.

- [ ] **Step 1: Write the failing tests**
  - `accepts_a_body_with_semicolons`: `CREATE PROCEDURE p() BEGIN SELECT 1; SELECT ';END;'; END` is `Ok`, name `p`; with a trailing `;` too.
  - `accepts_nested_blocks`: `BEGIN IF 1 THEN SELECT IF(1,2,3); END IF; CASE WHEN 1 THEN SELECT 1; END CASE; lbl: LOOP LEAVE lbl; END LOOP; SELECT CASE WHEN 1 THEN 2 END; END`.
  - `accepts_what_show_create_writes`: ``CREATE DEFINER=`a b`@`%` FUNCTION `we``ird`(x INT) RETURNS int DETERMINISTIC RETURN x + 1``, name ``we`ird``.
  - `refuses_text_after_the_routine`: `… END; DROP TABLE t`, `CREATE PROCEDURE p() SELECT 1; SELECT 2`, `… END # c\n; DELETE FROM t`.
  - `refuses_other_statements`: `DROP TABLE t`, `CREATE TABLE t(a int)`, empty, `CREATE OR REPLACE PROCEDURE …`, `… IF NOT EXISTS …`, anything holding `/*!` or `/*M!`, an unclosed `BEGIN`.
  - `renames_and_adds_or_replace`: the result of each passes `check_routine` and only the name (or `OR REPLACE`) differs.
- [ ] **Step 2:** `cargo test routines::text` in `src-tauri/`. Expected: FAIL to compile (`check_routine` not found).
- [ ] **Step 3: Implement** in `text.rs`, with a small header scanner for the names (`words::Token` does not keep quoted text).
- [ ] **Step 4:** `cargo test routines::text`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: check routine text before it is sent`

### Task 2: Listing and reading routines

**Files:** Create `src-tauri/src/db/routines/mysql.rs`, `src-tauri/src/commands/routines.rs`; test `src-tauri/tests/unit/db/routines/mysql.rs`; modify `commands/mod.rs`, `lib.rs`, `src/lib/api.ts`.

**Produces:**
- `list_routines(id, schema) -> Vec<RoutineInfo>` (from `information_schema.ROUTINES`, sorted by name)
- `routine_detail(id, schema, name, kind) -> RoutineDetail` (`SHOW CREATE`, `information_schema.PARAMETERS`; `ORDINAL_POSITION = 0` is the return type)
- `api.listRoutines`, `api.routineDetail`, and the matching TypeScript types.

- [ ] **Step 1: Write the failing live tests** (skip without `RECORDPRO_TEST_MYSQL_HOST`, like `drivers/mysql.rs`): `live_lists_and_reads_routines` creates one procedure (`IN`, `OUT`, `INOUT`) and one function in `rp_test`, then asserts names, kinds, modes, `returns`, and that `check_routine(definition)` is `Ok`. `live_a_hidden_definition_is_none` uses a user with `EXECUTE` only.
- [ ] **Step 2:** `cargo test live_lists_and_reads_routines` against a throwaway `mysqld` with the variables set. Expected: FAIL.
- [ ] **Step 3: Implement.** Read text columns through the driver's existing byte-to-text handling: `information_schema` columns can arrive as `VARBINARY`.
- [ ] **Step 4:** `cargo test routines` and `pnpm test commands`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: read MySQL functions and procedures`

### Task 3: Saving and dropping

**Files:** Modify `db/routines/mysql.rs`, `commands/routines.rs`, `lib.rs`, `src/lib/api.ts`; tests as above and `src-tauri/tests/unit/commands/layer.rs`.

**Consumes:** `check_routine`, `with_name`, `or_replace`.

**Produces:**
- `preview_routine_save(id, schema, sql, original: Option<RoutineDetail>) -> SavePlan`
- `save_routine(id, schema, sql, original, accept_grant_loss: bool, confirmed: bool) -> SaveOutcome`
- `drop_routine(id, schema, name, kind, confirmed: bool) -> ()`

Order in `save_routine`, on one connection from `db.open_session()`:
1. `check_routine`; its schema, if written, must be `schema`; for an edit its kind and name must match `original`.
2. Edit: re-read the definition and refuse if it differs from `original.definition`. New: refuse an existing name.
3. `USE` the schema, set `sql_mode` and `SET NAMES … COLLATE …` from `original` (new routine: leave the session's).
4. Trial: create as `rp_try_<random>`, drop it.
5. MariaDB (`VERSION()` contains `MariaDB`): the `or_replace` text. MySQL: read `mysql.procs_priv` first, `DROP`, create.
6. On failure create `original.definition`; grant again in either case.

- [ ] **Step 1: Write the failing tests**
  - `live_edit_replaces_the_body_and_keeps_settings`: `sql_mode`, collation and definer unchanged.
  - `live_a_bad_edit_leaves_the_original`: syntax error gives `Err`, definition unchanged, no `rp_try_%` left.
  - `live_save_keeps_grants`: a grant on the routine is still in `mysql.procs_priv` afterwards.
  - `live_a_changed_routine_is_not_overwritten`.
  - `restore_outcomes`: a pure `fn outcome(create: Result<(), String>, restore: Option<Result<(), String>>, definition, warnings) -> SaveOutcome` covering `Saved`, `Restored`, `Lost`.
  - `layer.rs`: add `save_routine` and `drop_routine` to the production and read-only cases; a system schema is refused; unaccepted `grants_unknown` is refused.
- [ ] **Step 2:** `cargo test routine`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `cargo test routine`, `cargo clippy --all-targets`. Expected: PASS, no warnings.
- [ ] **Step 5: Commit** `feat: save and drop MySQL routines`

### Task 4: Running

**Files:** Modify `db/routines/mysql.rs`, `commands/routines.rs`, `lib.rs`, `src/lib/api.ts`; same tests.

**Produces:**
- `run_routine(id, schema, name, kind, args: Vec<Option<String>>, console: String, confirmed: bool) -> RoutineRun` where `RoutineRun { results: Vec<QueryResult>, output: Option<QueryResult>, more_results: bool, error: Option<QueryError> }`
- `fn run_statements(schema, name, kind, params: &[Parameter], args) -> AppResult<(Vec<String>, String, Option<String>)>` (setup `SET`s, the `CALL` or `SELECT`, the `OUT` read-back)

The connection is `conns.session(id, console)`, ended after the run, so Stop is the existing `cancel_query`. The source's time limit applies. History gets the `CALL` when `record_history` is on. At most 20 result sets, `fetch_size` rows each and `MAX_RESULT_BYTES` in all; keep reading past every cap.

- [ ] **Step 1: Write the failing tests**
  - `builds_the_call`: `IN` text is a literal (`o'\` escaped), `NULL` for `None`, a number type takes only a plain number, a binary type only `0x…` hex, `OUT` becomes `@rp_p1` and is selected under its parameter name.
  - `live_run_returns_each_result_and_outputs`: a procedure with two `SELECT`s of different columns, one empty `SELECT`, and `OUT`/`INOUT` values.
  - `live_run_reads_to_the_end`: a procedure that selects 2,000 rows and then inserts a row; the row exists and `truncated` is set.
  - `layer.rs`: `run_routine` in the production and read-only cases.
- [ ] **Step 2:** `cargo test run`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement** with `fetch_many`, closing a result set at each `Either::Left`. If the live test shows an empty result cannot be told apart or loses its columns, show it as it comes and record that in the spec.
- [ ] **Step 4:** `cargo test`, `cargo clippy --all-targets`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: run MySQL routines`

### Task 5: Folders and the routine tab

**Files:** Create `src/components/routines/{RoutineView,SaveRoutineDialog,DropRoutineDialog}.tsx`, `src/lib/db/routines.ts`; tests under `src/tests/`; modify `Explorer.tsx`, `TabPages.tsx`, `lib/types.ts`, `lib/hooks/useTabs.ts`, `lib/app/tabs.ts`, `App.tsx`, `console/SqlEditor.tsx` if a prop is needed to silence checking.

**Produces:**
- `Tab` gains `{ key; kind: "routine"; connId; schema; routineKind; name: string | null; title; run?: number }`
- `openRoutine(conn, schema, routineKind, name | null, run?)`; keys `routine:${connId}/${schema}/${kind}/${name}`, new ones numbered.
- `routineTemplate(kind: RoutineKind): string`

Folders load with `useOnDemand`, one request per database. The routine editor's `onCheck` returns no errors: `check_sql` splits at `;` and would mark every body. Unsaved text reports through `onUnsaved`.

- [ ] **Step 1: Write the failing tests**
  - `Explorer`: no request until a folder opens; MySQL only; menus as in the spec; New and Drop disabled for read-only and system databases.
  - `RoutineView`: a `null` definition shows the permission message and disables Save; Save shows the plan's statements; `grants_unknown` needs its tick; `Lost` shows the old code with Copy; after a save the schema refreshes and the tab takes the routine's name.
  - `DropRoutineDialog`: enabled only when the name is typed.
  - `tabs.ts`: `afterSchemaDrop` closes that database's routine tabs.
  - `routines.ts`: each template has the right kind.
- [ ] **Step 2:** `pnpm test routine Explorer tabs`. Expected: FAIL.
- [ ] **Step 3: Implement** with `Dialog`, `useLoad`, `SqlPreview` and `ConfirmDialog`; production confirmation passes `confirmed`.
- [ ] **Step 4:** `pnpm test`, `pnpm exec tsc --noEmit`, `pnpm lint`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: show and edit routines`

### Task 6: The run form

**Files:** Create `src/components/routines/{RunRoutineDialog,RoutineResults}.tsx` and tests; modify `RoutineView.tsx`, `CLAUDE.md` (one architecture bullet).

**Consumes:** `api.runRoutine`, `Parameter`, `RoutineRun`, `api.cancelQuery`.

- [ ] **Step 1: Write the failing tests:** a field per `IN`/`INOUT` parameter with a NULL tick, none for `OUT`; no parameters runs at once; one tab per result plus "Output"; an error shows with the results that arrived; Stop calls `cancelQuery`; Run is disabled on a read-only source; `run` on the tab opens the form once.
- [ ] **Step 2:** `pnpm test RunRoutine RoutineResults`. Expected: FAIL.
- [ ] **Step 3: Implement**, drawing results with the grid `QueryOutcomeView` uses.
- [ ] **Step 4:** `pnpm test`, `pnpm exec tsc --noEmit`, `pnpm lint`, and `cargo test` in `src-tauri/`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: run routines from their tab`
