# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

The build plan (design tokens, stack, screens, phases, rules) is in `doc.md`:

@doc.md

## Commands

Package manager is pnpm. Run from the repo root unless noted.

- `pnpm install`, then `pnpm tauri dev` runs the desktop app (Vite on port 1420 plus the Rust backend).
- `pnpm build` type-checks (`tsc`) and builds the front end. `pnpm exec tsc --noEmit` is the type check alone.
- In `src-tauri/`: `cargo test` runs the database-layer tests, `cargo test pages_and_counts` runs one test by name (a substring matches), `cargo clippy --all-targets` lints.
- `pnpm test` runs the front-end unit tests (vitest, SQL statement splitting and generation in `src/lib/sql.test.ts`).
- Live PostgreSQL and MySQL tests in `src-tauri` are skipped unless `RECORDPRO_TEST_PG_HOST` (+ `_PORT`, `_USER`, `_PASSWORD`, `_DB`) or `RECORDPRO_TEST_MYSQL_HOST` (+ the same suffixes) is set. Run with `--test-threads=1`; they create and drop a `rp_test` schema/tables. Docker `postgres:16` and a throwaway `mysqld --initialize-insecure` both work.
- There are no component tests yet. To check UI layout without the Rust side, open `http://localhost:1420` from `pnpm dev` in a browser and define `window.__TAURI_INTERNALS__.invoke` as a stand-in for the commands in `src/lib/api.ts`. Computer use cannot drive the dev binary, because it is not a registered Mac app.

## Git workflow

- `main` takes pull requests from `development` only. `development` takes pull requests from feature branches only. Nobody pushes to either directly, and there are no GitHub Actions.
- GitHub cannot enforce this on a private repo without a paid plan, so `.githooks/pre-push` refuses pushes to `main` and `development` from this machine. After cloning, run `git config core.hooksPath .githooks` once. `git push --no-verify` skips it, so do not use it for these branches.
- Work on a feature branch off `development`, push that branch, and open a PR into `development`. Do not push, open PRs or merge unless asked.

## Keeping `target/` small

Apply these when scaffolding, and keep to them afterwards:

- In `src-tauri/Cargo.toml`, set `debug = "line-tables-only"` under `[profile.dev]` and `debug = false` under `[profile.dev.package."*"]`.
- Set `default-features = false` on `sqlx` and enable only the runtime, TLS and database features in use. Add the `mongodb` and `redis` crates only in phase 4.
- Leave incremental builds on. Clear old builds with `cargo sweep --time 14 src-tauri` (needs `cargo install cargo-sweep`).

## Architecture

- Saved data sources: `config.rs` (no secrets), `store.rs` (`connections.json`, 0600), `secrets.rs` (Keychain via `keyring`; `None` keeps, `""` removes, text replaces), `tunnel.rs` (system `ssh -L`, secret via `SSH_ASKPASS`), `history.rs` (`history.sqlite`, 90 days). `state.rs` holds open connections by id with their tunnel.
- User SQL runs through `sqlx::raw_sql` (text protocol), so PG/MySQL cells arrive as strings; errors carry a UTF-16 `position` that the editor underlines. Pools hold up to 4 connections, so `SET`/`BEGIN` do not stick between pool-level runs; consoles use a pinned session instead (see below).
- `mysql-rsa` is on so password logins work without TLS, which fetches the server's RSA key over the open connection (interceptable). `ConnectionConfig::is_unprotected_remote` (Rust, enforced in `state::open`) refuses non-local MySQL without TLS (verify-ca/full or require) or an SSH tunnel unless `advanced.allow_insecure` is ticked; the dialog mirrors the rule.
- Rust (`src-tauri/src`): `db/` holds the database layer (`sqlite.rs` for the driver, `sample.rs` for the built-in demo shop, `mod.rs` for the types the front end receives), `state.rs` holds open connections by id, and `commands.rs` is the thin Tauri command layer. Other drivers get a module next to `sqlite.rs` and return the same types.
- Front end (`src`): `lib/api.ts` is the only place that calls `invoke`. `App.tsx` owns connections and open tabs. The grid is `DataGrid.tsx` (TanStack Table 9 for models, TanStack Virtual for rows); `TableView.tsx` owns paging and sorting.
- sqlx is 0.9: dynamic SQL must be wrapped in `AssertSqlSafe(...)`. Table and column names that reach a statement are checked against the real schema first, then quoted with `quote_ident`. Keep it that way.
- TanStack Table is 9.x, a different API from the 8.x most examples show. Features are registered with `tableFeatures`, and the table comes from `useTable`.
- Paging and sorting happen in the database. Only one page of 500 rows is in memory, and the grid only displays the sort it is given.
- Recent files are kept in `localStorage` (name and path only). Anything with a password must go through the Rust side and the Keychain, never `localStorage`.
- Passwords go to the Keychain through `keyring` from the first connection dialog that has a password field. Phase 5 lists Keychain storage, but the rule against plain-text passwords applies in every phase.
- SQL engines (SQLite, PostgreSQL, MySQL) share the SQL grid. MongoDB and Redis have their own results views, so the connection and results layers should not assume tabular data.
- Schema tools (phase 3, read-only so far): `db/detail.rs` has the shared types and dispatch, with one module per driver under `db/detail/` plus `plan.rs`, which turns PostgreSQL JSON, MySQL tree text and SQLite `EXPLAIN QUERY PLAN` rows into one `PlanNode` tree. PostgreSQL DDL is rebuilt from the catalog (no single call exists); MySQL uses `SHOW CREATE TABLE`, SQLite `sqlite_master`. `explain` runs inside a READ ONLY transaction that is always rolled back (SQLite: `query_only`), refuses more than one statement, and allows `ANALYZE` only for a plain SELECT, because ANALYZE executes the statement. MySQL refuses to plan a write inside that transaction, which is intended.
- Front end for those: `StructureView`, `DdlView`, `PlanView` (inside the console's Explain plan tab) and `DiagramView` (its own tab, `lib/schemaTools.ts` holds the tested layout, edge routing, DDL tokenizer and plan helpers). - Structure changes (phase 3 chunk B1): `db/change.rs` takes structured `Change`s (add column with optional CHECK or foreign key, add index, drop column, drop index, rename column, change type) and validates every name against the real table (and, for foreign keys, the referenced table, looked up in `commands::plan_changes`). Free text (type, default, CHECK, partial-index condition, USING) must be a single expression (`check_fragment`/`check_type`). The SQL is written per dialect and run in order. The front end keeps pending changes in `TableView` and shows the backend's own SQL (`preview_changes`); `apply_changes` re-plans from the structured changes, never runs SQL text from the front end, refuses read-only sources, and refuses `destructive` statements (drops, renames, type changes) unless `confirm_destructive` is set (Review has a required checkbox). PostgreSQL and SQLite run in one transaction (rolled back on failure; `CONCURRENTLY` cannot); MySQL commits each DDL statement, so a failure leaves earlier ones applied and the dialog says so. Changing a type is PostgreSQL only (MySQL `MODIFY` would need the whole definition restated; SQLite cannot).
- Row edits (`db/edit.rs`): the data grid queues `RowEdit`s (update/insert/delete) in `TableView` (`lib/edits.ts` holds the tested merge logic). Rows are found by primary key, so tables without one, views and read-only sources are not editable. Values go into the SQL as escaped literals (PostgreSQL uses `E''` when there is a backslash); UPDATE and DELETE must match exactly one row or the batch fails (MySQL reports 0 for an unchanged UPDATE, which is accepted). Row edits share the Review dialog (`ReviewChangesDialog<T>` with a `ReviewSource`), and "Show affected rows first" reads each row's current values. MySQL runs row edits in a transaction (InnoDB); DDL cannot.
- Export, import, compare (phase 3 chunk B2): `export.rs` writes CSV/TSV/JSON/SQL INSERT/Markdown from a table or a result set. Text cells that start with `=`, `+`, `-`, `@`, tab or CR (and are not plain numbers) get a leading `'` so spreadsheets do not run them (`guard_formulas`, on by default, header row included). `write_file` needs an absolute path with an existing parent, refuses an existing file unless `overwrite`, and writes through a `create_new` temp file with a random name, so a planted symlink is never followed. `import.rs` reads a CSV (64 MB, 50,000 rows, BOM dropped, Latin-1 fallback), maps columns, and turns rows into `RowEdit::Insert`s that go through `plan_edits` + `apply_planned`, so import gets the same validation and one-transaction rollback as row edits. `import_apply` refuses read-only sources and imports nothing if any row has a problem. `compare.rs` diffs two tables on a key (shared columns, matched case-insensitively; duplicate or NULL keys are an error) and writes sync scripts as text only: nothing is ever run. Limits: 100,000 rows per table, 1,000 differences sent, 5,000 statements per script. Script labels are flattened to one line so a name cannot leave the SQL comment. Cross-engine value formats can show false differences. The front end has `ExportDialog`, `ImportDialog` and a `compare` tab kind (`CompareView`, no `connId` on the tab, so it is skipped by the per-connection tab filters in `App.tsx`).
- Console sessions: each console tab runs on its own pinned connection (`Connections::session`, `db::Session`), so `BEGIN`/`SET`/temporary tables last between runs. The connection is closed, not returned to the pool, when the tab closes or the data source is removed, so an open transaction cannot leak. The pool-level `run` is `acquire` + `run_on`.
- Header, tool rail, Database Explorer and status bar are one shell shared by every workspace screen. Controls for later phases are drawn but disabled, with a tooltip.
