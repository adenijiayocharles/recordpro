# RecordPro review: stage 1 (no code changed)

> **Historical.** This describes the code as it was on 2026-12-17. Much of what it lists has since been built or fixed; check the code before relying on any of it.

Reviewed `development` at `d410980`, 2026-12-17. The build plan in this repo is `doc.md` (the request named `RecordPro-build-plan.md`, which does not exist).

## How this was done, and what it does not cover

- I read the security-critical paths line by line: `tunnel.rs`, `config.rs`, `secrets.rs`, `store.rs`, `history.rs`, `state.rs`, `error.rs`, the connect/page/run code of all three SQL drivers, `commands.rs` (the file, path and query commands), `export.rs` (`write_file`), `import.rs` (file read), `change.rs` (quoting and literals), `mongo.rs`, `mongo_export.rs`, the Tauri config and capability, the data grid, the explorer and the editor setup. I used grep, clippy and the type checker over the rest.
- **I did not read every one of the 23,000 lines.** Not read closely: `compare.rs`, `db/detail/*` (apart from the quoting helper), `plan.rs`, `edit.rs`, and most React components. Findings there would come from the clippy list below, not from reading.
- **Not independent.** I wrote most of this code in earlier sessions, so this is a review of my own work. A second reader would catch things I am blind to.
- **Redis does not exist yet**, and neither do the DataGrip, DBeaver, TablePlus, pgAdmin and Beekeeper importers (phase 5). The checks you listed for them (SCAN not KEYS, value caps, importer parsing of untrusted files) cannot be assessed; section 6 lists what to build in.
- Performance numbers below are database-level only. I have not profiled the app itself (grid re-renders, memory while scrolling, startup). Section 7 says how I will measure.
- PostgreSQL live tests have not run since the console paging change (no server; Docker is off).

## 1. Tool results

| Check | Result |
|---|---|
| `cargo clippy --all-targets` | Clean, 0 warnings |
| `cargo clippy` with `unwrap_used`, `expect_used`, `panic`, `indexing_slicing` (lib only) | 25 warnings: 5 `unwrap`/`expect`, 20 indexing/slicing (see Q-3) |
| `cargo fmt --check` | Clean |
| `cargo test` (last full run, before this review) | 189 passed, with live MySQL and MongoDB. PostgreSQL live tests did not run |
| `pnpm exec tsc --noEmit` | Clean |
| `pnpm test` | 57 passed (7 files, all in `src/lib`) |
| `pnpm build` | Passes. One JS chunk: **878 kB, 272 kB gzip**; Vite warns it is over 500 kB |
| `pnpm audit` | No known vulnerabilities |
| `pnpm outdated` | `@tanstack/react-virtual` 3.15.0 → 3.15.3, `vite` 8.4.3 → 8.4.4, `typescript` 6.0.3 → 7.0.2 |
| `cargo audit` | **Not installed.** Installing it means building it from source, which I did not do unasked. `cargo deny check advisories` is installed and reads the same RustSec database, so I ran that instead (S-10) |
| ESLint | **Not configured.** There is no ESLint, Prettier or Biome config, so the front end has no lint stage; only `tsc` |

`cargo deny check advisories`: 2 vulnerabilities (RUSTSEC-2023-0071, RUSTSEC-2026-0387), 1 unmaintained (RUSTSEC-2026-0543, `chrono`), 2 yanked crates (`crypto-bigint 0.7.3`, `der 0.8.0`).

## 2. What is in good shape

So the findings below are read in proportion:

- Secrets: passwords and SSH secrets go to the Keychain only. `connections.json` is written atomically at 0600 and a test checks it holds no secrets. There is no logging anywhere (no `println!`, `log` or `tracing`), no crash reporter, and no `localStorage` use. No secret-like files are tracked by git.
- SQL: table, column and schema names are checked against the real catalog and then quoted; `ORDER BY` columns are validated (a test feeds it `a"; DROP TABLE t; --`). Explain and console paging refuse any `;` but a final one. Structured writes (schema changes, row edits, import) refuse read-only sources.
- Files: `write_file` needs an absolute path, writes through a `create_new` temp file with a random name (so a planted symlink is never followed) and renames. CSV and TSV export neutralise spreadsheet formulas by default and the UI cannot turn that off.
- Connections: MySQL without TLS or a tunnel to a non-local host is refused. The MongoDB password is never put in a URI. SSH uses the system `ssh` with `SSH_ASKPASS`, so no secret appears on the command line.
- Front end: no `dangerouslySetInnerHTML`, `innerHTML`, `eval` or `window.open`; no `any` or `@ts-ignore` in `src`.
- MongoDB: results capped at 1,000 documents or 16 MB, a 5 s limit on counts, `$out` and `$merge` refused.
- `pnpm audit` is clean. Lock files are committed.

## 3. Security

No critical findings. Two high.

### S-1 · HIGH · No Content Security Policy
`src-tauri/tauri.conf.json:24` has `"csp": null`. The app loads no remote content, but every `invoke` command is callable by any script that runs in the webview, and the command surface includes running SQL, writing files (S-3), reading files (S-3) and using stored passwords to connect. A CSP is the main defence if any injection point ever appears (a future rendered-HTML feature, a dependency compromise). Today React escapes everything it renders, so there is no known injection point; this is missing defence in depth, rated high because of what a script could then do.
**Fix:** set `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self' data:; img-src 'self' data:; connect-src ipc: http://ipc.localhost`. CodeMirror injects styles, so `style-src` needs `'unsafe-inline'`. Verify the built app still renders (fonts, editor, dialogs). Add a test that reads the config and fails if `csp` is null or contains `unsafe-eval` or a remote origin.

### S-2 · HIGH · SSH option injection through the user and host fields
`src-tauri/src/tunnel.rs:95` builds the destination as `format!("{}@{}", ssh.user, ssh.host)` with no `--` before it, and `config.rs:199-204` only checks that both fields are non-empty. A user of `-oProxyCommand=<command>` produces the argument `-oProxyCommand=<command>@host`, which `ssh` reads as an option and runs the command as the local user. A host or user can also contain spaces or control characters. Today the values come from the dialog (self-inflicted), but the front end is not trusted and the planned importers will read these fields from untrusted files. `remote_host` in the `-L` spec (`tunnel.rs:48`) is also unchecked: a `:` in it changes the forward.
**Fix:** validate user, host and the remote host against a conservative character set (letters, digits, `.`, `-`, `_`, `:` for IPv6 only inside brackets), refuse a leading `-`, add `--` before the destination, and refuse a key-file path that starts with `-`. Tests: each hostile value is rejected by `validate`, and `build_args` places `--` before the destination.

### S-3 · MEDIUM · The backend writes and reads any path the front end names
- Write: `save_text` (`commands.rs:655`) and every export (`Destination::File`, `commands.rs:513`) pass a front-end path to `write_file` (`export.rs:294`), with `overwrite: true` allowed. Script code in the webview could replace any file the user can write (`~/.zshrc`, a LaunchAgent) with content it chooses.
- Read: `import_inspect`, `import_sample` and `import_apply` (`commands.rs:698`, `:761`) read any path (`import.rs:71`, 64 MB) and return its text as a "CSV" preview, so a script could read `~/.ssh/id_ed25519`.
Normal use is fine; the exposure is the same as S-1: anything that gets script into the webview gets file read and write. It stays medium while S-1 is fixed first.
**Fix:** let the Rust side own the picking. The dialog runs in Rust (`tauri-plugin-dialog` from the backend), the command returns an opaque grant for the chosen path, and `save_text`, export and import take the grant instead of a path. `overwrite` applies only to the file the user just chose. Tests: a command with a made-up path is refused.

### S-4 · MEDIUM · "Read-only" is advisory for PostgreSQL and MySQL
It is a session setting (`postgres.rs:83` `default_transaction_read_only`, `mysql.rs:41` `SET SESSION TRANSACTION READ ONLY`), and `run_query` (`commands.rs:400`) does not check it. In a console, `SET default_transaction_read_only = off` or `BEGIN READ WRITE` (PostgreSQL), or `SET SESSION TRANSACTION READ WRITE` (MySQL) turns writes back on. The dialog says "refuse statements that change data". SQLite (file opened read-only), MongoDB, and the structured edit paths are enforced.
**Fix:** for a read-only source, the console only accepts statements whose leading keyword is on a read allowlist (`SELECT`, `SHOW`, `EXPLAIN`, `DESCRIBE`, `VALUES`, `TABLE`, `WITH` without a data-modifying CTE), with the one-statement rule; re-apply the read-only setting before each run on a pinned session; and say in the dialog that a read-only database role is the real protection. Tests: each bypass above is refused.

### S-5 · MEDIUM · No guard on destructive console statements, and no production marker
`DROP`, `TRUNCATE`, and `DELETE` or `UPDATE` without `WHERE` run immediately from the console (`commands.rs:400`). Structured actions (drop column, row delete) do confirm. There is no way to mark a data source as production.
**Fix:** a confirmation for those statements (a heuristic on the leading keyword and a missing `WHERE`, with "don't ask again for this tab"), and a per-source "production" tag that shows in the header, defaults to read-only, and confirms every write. This changes what users see, so it needs your sign-off.

### S-6 · MEDIUM · Cleartext connections to remote PostgreSQL and MongoDB are allowed silently
`is_unprotected_remote` (`config.rs:158`) is MySQL-only. A remote PostgreSQL or MongoDB source with TLS off sends all data in clear (the password stays protected by SCRAM). Also, `require` does not verify the certificate for PostgreSQL (`postgres.rs:27`) or MongoDB (`mongo.rs:156`); this is how `libpq` behaves but the dialog does not say so.
**Fix:** apply the same refusal (with the same "I accept this risk" tick) to PostgreSQL and MongoDB, and add one line to the SSL tab under `require`: "encrypts, does not check who it is talking to".

### S-7 · MEDIUM · Query history keeps raw SQL, which can hold passwords
`history.rs:46-56` and `:120` store the full statement and the error text. `CREATE USER x IDENTIFIED BY 'secret'`, `ALTER ROLE … PASSWORD`, `SET PASSWORD` and data literals land in `history.sqlite` for 90 days. The file is 0600, but it is a second plaintext store, there is no per-source opt-out, and there is no size cap (a 60 MB script is stored per run).
**Fix:** replace the statement with `[redacted: contains a password]` when it matches password patterns, cap the stored text (64 KB), add "Don't record history for this data source", and cap `history_list`'s `limit` (`commands.rs:496`). Tests for each.

### S-8 · LOW · Secrets are never zeroed, and `Secrets` prints them
No `zeroize` or `secrecy` anywhere. `Secrets` derives `Debug` (`config.rs:234`), so a stray `{:?}` would print a password; `secrets::resolve` clones the strings. The webview also holds the typed password in React state until the dialog closes (unavoidable).
**Fix:** `SecretString` (zeroize on drop) for password and SSH secret, a hand-written `Debug` that prints `***`, and clear the dialog's state on submit. Test: `format!("{:?}")` shows no value.

### S-9 · LOW · Capabilities are wider than the app uses
`capabilities/default.json` grants `core:default`, `opener:default` and `dialog:default`. The opener plugin is initialised (`lib.rs:22`), installed (`package.json:28`) and granted, but nothing in `src` imports it. `dialog:default` includes message, ask and confirm; the app uses only open and save.
**Fix:** remove the opener plugin, its npm package and its permission; replace `dialog:default` with `dialog:allow-open` and `dialog:allow-save`; list the `core:*` permissions the app needs instead of `core:default`.

### S-10 · LOW · Dependency advisories
| Advisory | Crate | Reaches us via | Exploitable here? |
|---|---|---|---|
| RUSTSEC-2023-0071 (Marvin, timing) | `rsa 0.10.0-rc.18` | `sqlx-mysql`, because `mysql-rsa` is on (`Cargo.toml`) | No. The attack is on private-key operations; the client only encrypts the password with the server's public key. Flagged because the release candidate sorts below `0.10.0` |
| RUSTSEC-2026-0387 (timing) | `crypto-bigint 0.7.3` | `rsa` → `crypto-primes` | No, same reason. Also yanked |
| RUSTSEC-2026-0543 (unmaintained) | `chrono` | **Direct**, one use: `history.rs:59` | Not a vulnerability |
| yanked | `der 0.8.0` | `rsa` | Update |

**Fix:** drop `chrono` (use `SystemTime`); run `cargo update -p crypto-bigint -p der`; add a `deny.toml` that allows the two `rsa` advisories with the reason written down and fails on anything new; bump `sqlx` when it ships `rsa 0.10` stable. Version ranges are loose (`tauri = "2"`, `serde = "1"`), but the lock file is committed, so builds are reproducible.

### S-11 · LOW · SSH trusts a new host key without asking
`StrictHostKeyChecking=accept-new` (`tunnel.rs:58`) records an unknown server silently and refuses a changed key. That is trust on first use with no prompt. **Fix (optional):** show the fingerprint and ask the first time.

### S-12 · LOW · Values are written as escaped literals, not bound parameters
`change::literal` (`change.rs:247`) builds row-edit and import values. The escaping is tested and I found no injection. But on MySQL with `sql_mode` containing `NO_BACKSLASH_ESCAPES`, doubling backslashes would corrupt data silently. **Fix:** bind values with sqlx, or clear that one mode in the session script.

## 4. Performance

### P-1 · MEDIUM · Every table page runs `count(*)` and a catalog query, and deep pages use `OFFSET`
`page()` (`postgres.rs:248-273`; same shape in `mysql.rs:250`, `sqlite.rs:157`) runs `table_columns`, then `SELECT count(*)`, then `LIMIT … OFFSET …` on every page turn and every sort. Measured on a 1M-row table, directly against the database:

| | SQLite | MySQL 8.4 |
|---|---|---|
| first 500 rows | 1 ms | ~3 ms |
| `count(*)` | 20 ms | 13 ms |
| 500 rows at `OFFSET 900000` | 25 ms | 136 ms |
| `ORDER BY name LIMIT 500`, no index | 61 ms | not measured |

These are small because the tables are small and local. They grow with row width and table size, and PostgreSQL (not measured) counts by scanning. **Fix:** count once per table view and cache it (use `reltuples` / `information_schema` estimates above a threshold, shown as "~"), cache the column list, and use keyset paging on the primary key.

### P-2 · HIGH · Table export is quadratic and holds the whole file in memory
`export_table` (`commands.rs:566-606`) walks the table with `page()` and `OFFSET` (so each page costs more than the last, plus a `count(*)` each time), builds the whole text in one `String` up to 256 MB (`MAX_EXPORT_BYTES`, `commands.rs:528`), then `export::encode` makes a second copy. A 1M-row export is about 1,000 pages. It is also not ordered (C-1).
**Fix:** one ordered keyset walk (or a server-side cursor) that writes each chunk straight into the temp file, and encode per chunk. Measure with a 1M-row table.

### P-3 · MEDIUM · SQL results have a row cap but no byte cap, and `fetch_size` has no upper bound
`run_from` stops at `fetch_size` rows (`postgres.rs:327`, `mysql.rs:333`, `sqlite.rs:252`) with no limit on bytes, so 500 rows with large text cells can send hundreds of MB through one IPC message and into the webview. `fetch_size` only has to be at least 1 (`config.rs:216`, `ConnectDialog.tsx:536`). MongoDB already has a 16 MB cap.
**Fix:** cap `fetch_size` (10,000), cap one displayed cell (64 KB, with "load full value" on demand) and one result (16 MB), and return `truncated`.

### P-4 · MEDIUM · Timeouts do not stop the query, and there is no Cancel
`tokio::time::timeout` (`commands.rs:441`) drops the client future; the server keeps running the statement. There is no stop button or cancel command (`grep` finds none), and no server-side `statement_timeout` or `max_execution_time`. A runaway query holds a pool slot and database CPU until it finishes.
**Fix:** a cancel command (PostgreSQL `pg_cancel_backend` and MySQL `KILL QUERY` from a second connection; SQLite interrupt handle), a Stop button, and set the server-side timeout at session start from `query_timeout_secs`. MongoDB already passes `max_time`.

### P-5 · MEDIUM · The whole schema loads at connect; the explorer renders every node
- PostgreSQL/MySQL/SQLite load every column of every table in three queries (not N+1, which is good) and send them as one IPC message. The `has_key` closure (`postgres.rs:176`) scans the whole key list for every column, which is O(columns × keys): 50,000 columns and 5,000 keys is 250 million comparisons.
- MongoDB's `schema()` (`mongo.rs`) awaits `estimated_document_count` once per collection in a loop, so 1,000 collections is 1,000 sequential round trips at connect.
- `Explorer.tsx` renders every table and column node (no virtualization).
**Fix:** a `HashSet` for keys; load columns per table when expanded for large schemas; run the Mongo counts concurrently with a cap, or skip them above a threshold; virtualize the explorer list.

### P-6 · MEDIUM · No code splitting
One 878 kB chunk. Nothing uses `React.lazy`. The diagram, compare, import, export and Mongo views and all of CodeMirror load at startup. **Fix:** `lazy()` for `DiagramView`, `CompareView`, `PlanView`, `ImportDialog`, `ExportDialog`, `CollectionView`, and a `manualChunks` entry for CodeMirror. Measure startup before and after.

### P-7 · LOW (not measured) · Grid rendering
Rows are virtualized (`DataGrid.tsx:100`, one `useVirtualizer`), but columns are not, and there is no `React.memo` on rows or cells, so selecting a row re-renders the visible grid. I have not profiled this, so I cannot say it is slow. **Fix if measurement shows it:** column virtualization above about 50 columns, and memoized row components.

### P-8 · LOW · Blocking calls on the async runtime
Keychain calls (`secrets.rs`, `keyring`), reading up to 64 MB with `std::fs::read` (`import.rs:71`) and export file writes (`export.rs:326`) run directly on Tokio worker threads. A Keychain access prompt blocks one until it is answered. **Fix:** `spawn_blocking`.

### P-9 · INFO · MongoDB and Redis
MongoDB: limits, byte cap and count timeout are in place. Redis is not built; see section 6.

## 5. Correctness

### C-1 · HIGH · Paging and export have no `ORDER BY`, so rows can repeat or go missing
With no sort chosen, `order_clause` returns an empty string (`db/mod.rs:279-281`), so the table view and `export_table` page through `LIMIT … OFFSET …` over unspecified order. PostgreSQL's synchronized sequential scans, parallel plans and concurrent writes can return overlapping or skipped rows between pages, even on a table nobody is writing to. In an export that is silent data loss or duplication.
**Fix:** default to the primary key (or `ctid` / `rowid` when there is none), and keyset paging for export (P-2). Test: an export of a table that is updated in the middle returns every primary key exactly once.

### C-2 · MEDIUM (unverified) · A timed-out run may leave a pinned console in an odd state
`run_query` drops the future mid-`run_from` while holding the session lock (`commands.rs:435-441`). The next run on that console reuses the connection, which may still be executing the abandoned statement. I have not reproduced this. **Check:** a `pg_sleep` test with a 1 s limit followed by a second statement on the same console; fix with P-4 (cancel and then reset the session).

### C-3 · LOW · Two `literal` functions with different rules
`db/detail/postgres.rs:463` does not handle backslashes; `change::literal` (`change.rs:247`) does. The former only builds display DDL, so nothing runs, but the text would be wrong with `standard_conforming_strings = off`. **Fix:** one shared function (see Q-2).

## 6. Not built yet: what to build in

- **Redis:** `SCAN` with `COUNT`, never `KEYS`; cap values shown (and `STRLEN`/`LLEN` first); a read-only source must refuse write commands in the redis-cli console (allowlist); TLS and the S-6 refusal; Keychain for the password; per-command timeout.
- **Importers (DataGrip, DBeaver, TablePlus, pgAdmin, Beekeeper):** parse as untrusted: size cap, no XML external entities, never read a password from the file into config, validate every imported field with the S-2 rules, and import as a preview the user confirms.

## 7. Code quality

### Q-1 · MEDIUM · Very large files
`change.rs` 2,497 lines, `commands.rs` 1,120 (zero tests), `mongo.rs` 1,029, `detail/postgres.rs` 830, `ConnectDialog.tsx` 611. **Fix:** split `commands.rs` by area (connections, data, schema tools, export and import, MongoDB); split `change.rs` into plan, per-dialect SQL and validation.

### Q-2 · MEDIUM · The shared driver interface is only partly shared
`Db` is an enum with a `match` in every method, and MongoDB answers SQL calls with `not_sql()`. The three drivers carry near-identical copies of the result-streaming loop (`postgres.rs`, `mysql.rs:305`, `sqlite.rs`), and quoting lives in five places (`mysql.rs:412`, `postgres.rs:412`, `sqlite.rs:343`, `change::q`, `detail/postgres.rs:463`). **Fix:** a small dialect trait (quote, literal, stream rows) so each rule exists once.

### Q-3 · LOW to MEDIUM · Panics outside tests (from the strict clippy run)
- `unwrap`/`expect`: `tunnel.rs:198` (`stderr` was just piped, cannot fail), `tunnel.rs:205` and `:219` (a poisoned `Mutex` would panic the task), `lib.rs:84` (Tauri's standard `run`), `mongo_export.rs:46` (a one-entry map, cannot fail).
- Indexing/slicing that may panic: `compare.rs:111,135,145,162,237,248,249`; `change.rs:200,622,736,936,938,945`; `mysql.rs:181`. I have **not** shown that each is safe. **Fix:** a bounds proof or `.get()` for each, and `lock().unwrap_or_else(PoisonError::into_inner)`.

### Q-4 · LOW · No front-end lint, and stale suppressions
No ESLint or similar. Six `eslint-disable-next-line react-hooks/exhaustive-deps` comments exist (`ConsoleView`, `CompareView`, `ImportDialog`, `AddColumnDialog`, `SqlEditor`, `DocumentDialog`) for a linter that is not installed. **Fix:** add ESLint with `react-hooks` and `typescript-eslint` (new dev dependencies; I will say so), and make each suppression either pass or carry a reason.

### Q-5 · LOW · Unused code and dependencies
The opener plugin (S-9). `chrono` for one timestamp (S-10).

### Q-6 · MEDIUM · Test gaps
- `commands.rs` (all `invoke` input handling): 0 tests.
- Front end: 30 components and no component tests; 7 test files, all in `src/lib`.
- Keychain: tests use an in-memory store, so the real `Keychain` (`secrets.rs`) is untested.
- SSH: `build_args` is tested; opening a tunnel is not.
- PostgreSQL and MySQL live tests only run when a server is named; PostgreSQL did not run for this review.
- Importers and Redis: nothing to test yet.
- Well covered: identifier quoting, `change.rs` (29 tests), export, import, config validation, store, history.

### Q-7 · MEDIUM · Accessibility
- All 11 dialogs have `role`, `aria-modal`, a label and Escape, but **no focus trap and no focus return**: Tab leaves the dialog into the page behind it, and focus is not restored to the button that opened it (four `.focus()` calls in the whole front end).
- The data grid has ARIA row/column counts and sort labels, but I found **no `tabIndex` or arrow-key handling for moving between cells**, so keyboard users cannot navigate cells (only the cell editor has a key handler, `DataGrid.tsx:268`). Verify in the running app.
- Contrast (computed from the tokens): `--text` 14–15:1, `--text-2` 10.6–11.4:1, `--text-3` 6.8–7.3:1, `--accent` 6.2–6.6:1, `--muted` 4.7–5.0:1, all passing. **`--null` (`#5c6370`) is 2.9–3.1:1** on the page and panels, below the 4.5:1 minimum, and it carries meaning (NULL cells). I did not check every hard-coded colour in `styles.css`.

## 8. Baseline measurements (before any fix)

Database-level only, local, 1M rows: see the P-1 table. Not measured yet, and needed before Stage 2 for the "before" numbers:
- Time to first rows in the app on a 1M-row table (SQLite and MySQL; PostgreSQL if I can start one).
- Memory while scrolling a 500-row page of wide rows, and while exporting 1M rows (`/usr/bin/time -l`).
- Startup time to first paint, and bundle size (878 kB now).
- Console results with large text cells (P-3).

## 9. Ranked fix list

Your order is critical and high security, then correctness, then performance, then code quality. No finding is critical. I put the medium security items after the correctness bugs, but they could go in the first group; see the question at the end.

| # | ID | Severity | Fix |
|---|---|---|---|
| 1 | S-2 | High | Validate SSH user, host and remote host; add `--` |
| 2 | S-1 | High | Strict CSP, with a test on the config |
| 3 | C-1 | High | Deterministic paging (default `ORDER BY` primary key) |
| 4 | P-2 | High | Stream the table export to disk with keyset paging |
| 5 | S-3 | Medium | Rust-side file grants for save, export and import |
| 6 | S-4 | Medium | Enforce read-only in the console |
| 7 | S-6 | Medium | Refuse cleartext remote PostgreSQL and MongoDB; explain `require` |
| 8 | S-7 | Medium | Redact and cap query history; per-source opt-out |
| 9 | S-5 | Medium | Confirm destructive console statements; production tag |
| 10 | P-4, C-2 | Medium | Cancel, server-side timeout, reset a timed-out session |
| 11 | P-3 | Medium | Byte and cell caps on SQL results; cap `fetch_size` |
| 12 | P-1 | Medium | Cache count and columns; keyset paging in the table view |
| 13 | S-9, S-10 | Low | Remove opener, narrow permissions, drop `chrono`, `cargo update`, add `deny.toml` |
| 14 | P-5 | Medium | `HashSet` for keys, lazy columns, concurrent Mongo counts, virtual explorer |
| 15 | P-6 | Medium | Lazy-load heavy views, split CodeMirror |
| 16 | Q-7 | Medium | Focus trap and return, grid keyboard navigation, `--null` contrast |
| 17 | Q-6 | Medium | Tests for `commands.rs` validation, real Keychain, tunnel, components |
| 18 | S-8, S-11, S-12, C-3, P-7, P-8, Q-1 to Q-5 | Low/Medium | Zeroize secrets, fingerprint prompt, bind parameters, one `literal`, memoize grid, `spawn_blocking`, split big files, one dialect trait, panic sites, ESLint |

**Visible behaviour that these fixes would change** (you asked me to say so): S-3 (file picker flow runs in the backend; same dialogs), S-4 and S-5 (new refusals and confirmations), S-6 (some existing remote PostgreSQL and MongoDB sources will refuse to connect until TLS or the risk tick), S-7 (history shows `[redacted]` for password statements), P-1 (an estimated count shows as "~N"), P-3 (large cells show truncated with a "load full value" action), Q-7 (NULL colour gets lighter).

**New dependencies I would add, with the reason:** `zeroize`/`secrecy` (S-8), ESLint with `typescript-eslint` and `eslint-plugin-react-hooks` (Q-4). Removed: `chrono`, `tauri-plugin-opener`, `@tauri-apps/plugin-opener`.

---

# Stages 2 and 3: what was fixed, measured and left

Branch `chore/full-review`, 23 commits on top of `d410980`. Nothing is pushed.

## Corrections to the review above

- **S-7:** `history_list`'s limit *was* already clamped (1 to 1,000) inside `History::list`. That part of the finding was wrong. Redaction, clipping and the opt-out were real and are fixed.
- **S-3:** the review proposed Rust-owned file grants. That removes the typed path in the Export and Import dialogs, which the designs show, so I did the narrower fix below and left the grants out.

## Fixed (one commit each, with tests)

| ID | What changed | Test |
|---|---|---|
| S-2 | SSH user, host and the forwarded database host are validated; `--` before the destination | config and tunnel tests with `-oProxyCommand=…` |
| S-1 | Strict CSP and dev CSP | config test fails if it is null, has `unsafe-eval`, remote origins or inline script |
| C-1 | Pages order by primary key (then row id, or all columns for a keyless MySQL table / SQLite view); a sort ties back to the key | SQLite and MySQL live tests (PostgreSQL test written, not run) |
| P-2 | Export streams one ordered statement into the file in 1,000-row chunks | stream and `FileSink` tests |
| S-3 | Writes need a data-file extension; reads need .csv/.tsv/.txt; hidden files and folders, `~/Library` and the app data folder are refused; the real folder is resolved first, symlinks followed | unit tests incl. symlinks |
| S-4 | Read-only PostgreSQL/MySQL consoles run plain reads only, with no `/* */`, no `INTO`, no server-side function families, inside a `READ ONLY` transaction opened and rolled back by the app; fails closed | guard test with every bypass; live MySQL transaction test |
| S-6 | Remote PostgreSQL and MongoDB without TLS or a tunnel are refused like MySQL | config test |
| S-7 | Password/secret statements and their error text are not kept; text clipped; per-source "Keep a history" tick | history tests |
| S-5 (part) | Confirm before DROP, TRUNCATE, and DELETE/UPDATE with no WHERE | guard test |
| P-3 | 16 MB result cap; fetch size limited to 10,000 | SQLite and config tests |
| P-4, C-2 | Timeout and a new Stop button cancel the statement on the server | live MySQL test (0.34 s against a 20 s sleep, session reusable); PostgreSQL test not run |
| S-9, S-10 | Opener plugin and package removed; dialog permission narrowed to open/save; `chrono` removed; `crypto-bigint` and `der` updated; `deny.toml` records why the one `rsa` advisory does not apply | capability test |
| P-5 (part) | PostgreSQL key lookup is a set; MongoDB counts run 8 at a time | not live-tested |
| P-6 | Console, import, compare, collection and diagram screens load on demand | build |
| S-8 (part) | `Secrets` prints `***` under `{:?}`; poisoned-lock panics removed in the tunnel log | test |
| S-12 | MySQL `NO_BACKSLASH_ESCAPES` turned off per session | session script test |
| Q-7 (part) | Tab trapped in the open dialog, focus returned on close; NULL colour 2.9:1 → 4.7:1 | 3 unit tests |

## Measured

| | Before | After |
|---|---|---|
| Export 1M rows to CSV (SQLite, debug build, 28 MB file) | 19.0 s, 79 MB peak memory | 4.9 s, 18 MB; output byte-identical |
| First script the app loads | 878 kB (272 kB gzip) | 413 kB (124 kB gzip); console 420 kB loads on first use |
| Stopping a 20 s MySQL statement | ran to completion | stopped in 0.3 s, session reusable |

Not measured: time to first rows in the app, memory while scrolling and startup time, because they need the running desktop app (I was asked to stop driving a browser). The database-level baselines from stage 1 are unchanged in kind: unsorted pages now add `ORDER BY <primary key>`, which uses the key's index.

## Final checks

`cargo clippy --all-targets` clean; `cargo fmt --check` clean; `cargo test` 216 passed with live MySQL (MongoDB and PostgreSQL live tests did not run this time); `tsc` clean; `vitest` 60 passed; `pnpm audit` clean; `cargo deny check advisories` ok (one documented ignore).

## Not fixed, and why

| ID | Why |
|---|---|
| S-3 full grants | Would remove typed paths from Export/Import (visible change); the extension, hidden-folder and Library rules cover the stated risk |
| S-11 SSH fingerprint prompt | Optional; a UI flow |
| P-1 cache count/columns | Needs invalidation after every edit; measured cost is 13–20 ms per page on 1M rows |
| P-5 rest | Lazy column loading and a virtualized explorer change the explorer's behaviour |
| P-7 grid memoization | Not measured, so not changed |
| Q-6 rest | `commands.rs` input handling now has tests (delimiter, refused file types, the blocking wrapper). Still none for the real Keychain (needs a prompt) or React components (needs a DOM test library, a new dev dependency) |

## Follow-up: items closed later

| ID | What was done |
|---|---|
| P-8 | Every Keychain call (`secret_status`, save, remove, test, tunnel test, connect) and CSV reading and parsing now run through `blocking`, a `spawn_blocking` wrapper, so a slow Keychain or a 64 MB file no longer ties up a runtime thread. |
| Q-3 | Audited all indexing sites in `compare.rs`, `change.rs` and `mysql.rs`. Each index comes from a `position`, a length guard, or a vector built next to the one it indexes (`project` builds rows exactly as wide as the shared columns, and the diff is built on the Rust side, never taken from the front end), so none can panic on database or front-end data. No code change was needed. |
| Q-6 (part) | Tests for the CSV delimiter rules, refusal of non-data files, and the blocking wrapper (including a panic inside it). |
| S-8 | Passwords and SSH passphrases are `Zeroizing<String>` (`secrets::Secret`) from the Keychain read and the dialog input to the driver call, so they are overwritten when dropped. Copies inside sqlx, the keyring crate and the IPC buffers are outside our control. |
| Q-4 | ESLint added (`pnpm lint`, typescript-eslint + React hooks rules), clean. `set-state-in-effect` and `incompatible-library` are off on purpose: every screen loads data in an effect with a loading flag, and TanStack Table trips the compiler rule. One real fix: `ExportDialog` was missing a dependency; `SqlEditor` wrote refs during render. |
| C-3, Q-2 | `db/quote.rs` is now the one place for `literal`, `q` and `qualified` (they lived in `change.rs`). Structure changes, row edits, export, compare and the DDL builder all use it; the PostgreSQL DDL `literal` used to ignore backslashes and now uses the same rule as everything else. `compare::quoted_table` was a copy of `qualified` and is gone. |
| Q-1 | `commands.rs` (1,430 lines) is `commands/` with one file per area (connections, schema, query, data_export, data_import, data_compare, redis, mongo). `db/change.rs` (2,500 lines) is `db/change/` with `mod.rs` (types, checks), `plan.rs`, `run.rs` and `tests.rs`. No behaviour change; all 243 tests pass unchanged. |
| S-5 | A data source can be marked **Production** (Advanced tab). The header shows a PRODUCTION badge, SQL statements that are not plain reads (`read_only_violation`) and Redis commands that change keys ask first (the console reuses the existing confirm flow, `needs_confirm`), and the reason says why. MongoDB is not covered yet. |
| Q-7 | The grid is focusable: arrows, Home/End (with ⌘ for the first or last cell), PageUp/PageDown move between cells, Enter or F2 opens a cell to edit, Escape or Enter returns focus to the grid, and the active cell is announced with `aria-activedescendant`. Checked by type check and lint only; try it by hand. |
| MongoDB live tests | Ran for the first time against a scratch `mongod` 8.2.7 (`RECORDPRO_TEST_MONGO_HOST`): all 15 pass, including the two live ones. |
| PostgreSQL live tests | Still no server here (no `postgres`, `initdb` or Docker). New SQL (key lookup, `BEGIN READ ONLY`, `pg_cancel_backend`, `BEGIN ISOLATION LEVEL`) is untested against a real PostgreSQL. |
