# Table actions (Rename, Truncate, Drop) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rename, truncate and drop a table (drop a view) from the Explorer.

**Architecture:** Three new `Change` cases go through the existing `preview_changes` / `apply_changes` commands. A new `TableActionDialog` shows the backend's SQL and confirms. `App` updates the Explorer and open tabs afterwards.

**Tech Stack:** Rust (sqlx 0.9), React/TypeScript, vitest.

**Spec:** docs/superpowers/specs/2026-12-24-table-actions-design.md

## Global Constraints
- No SQL text from the front end is executed; names are checked against the real schema, then quoted.
- No CASCADE is added. No `invoke` outside `src/lib/api.ts`.
- Theme variables only, no raw hex. Never `cargo fmt` crate-wide.
- Tests in the `tests` folders that mirror the code.

## Review Focus
- A referencing foreign key with CASCADE/SET NULL: the dialog warns and names the table (Task 3 test).
- A new name differing only in case on SQLite/MySQL from another table: refused (Task 1 test).
- A table name with quotes or spaces: quoted correctly (Task 1 test).
- A server refusal (referenced table, materialized view): dialog stays open with the message (Task 3 test).
- A second click while running: one apply only (Task 3 test).

---

### Task 1: Planning the SQL (Rust)

**Files:**
- Modify: `src-tauri/src/db/change/mod.rs`, `src-tauri/src/db/change/plan.rs`, `src-tauri/src/commands/schema.rs` (`plan_changes`)
- Test: `src-tauri/tests/unit/db/change/change.rs`

**Interfaces:**
- Produces: `Change::RenameTable { to: String }`, `Change::TruncateTable`, `Change::DropTable` (serde `rename_table`, `truncate_table`, `drop_table`); `pub fn check_rename_target(driver: Driver, from: &str, to: &str, siblings: &[String]) -> AppResult<()>`.

- [ ] **Step 1: Write failing tests** (using the file's `sql` and `detail` helpers):

```rust
#[test]
fn table_actions_per_driver() {
    let rename = || vec![Change::RenameTable { to: "clients".into() }];
    assert_eq!(sql(Driver::Postgres, rename()), [r#"ALTER TABLE "public"."customers" RENAME TO "clients""#]);
    assert_eq!(sql(Driver::Mysql, rename()), ["RENAME TABLE `public`.`customers` TO `public`.`clients`"]);
    assert_eq!(sql(Driver::Postgres, vec![Change::TruncateTable]), [r#"TRUNCATE TABLE "public"."customers""#]);
    assert_eq!(sql(Driver::Sqlite, vec![Change::DropTable]).len(), 1);
    assert!(sql(Driver::Sqlite, vec![Change::TruncateTable])[0].starts_with("DELETE FROM "));
}

#[test]
fn rename_target_is_checked() {
    let others = vec!["customers".to_string(), "Orders".to_string()];
    assert!(check_rename_target(Driver::Sqlite, "customers", "orders", &others).is_err());
    assert!(check_rename_target(Driver::Mysql, "customers", "ORDERS", &others).is_err());
    assert!(check_rename_target(Driver::Postgres, "customers", "orders", &others).is_ok());
    assert!(check_rename_target(Driver::Postgres, "customers", "customers", &others).is_err());
    assert!(check_rename_target(Driver::Postgres, "customers", "", &others).is_err());
    assert!(check_rename_target(Driver::Postgres, "customers", "my \"new\" table", &others).is_ok());
}
```

Plus `table_actions_are_alone_and_destructive` (every planned step has `destructive == true`; a table action beside a second change is an error) and `views_can_only_be_dropped` (`kind: TableKind::View`: `DropTable` gives `DROP VIEW "public"."customers"`; rename and truncate are errors). Add `quoting`: rename to `my "new" table` yields `"my ""new"" table"`.

- [ ] **Step 2:** `cd src-tauri && cargo test change::` — expect compile failure (no such variants).
- [ ] **Step 3:** Add the variants and `check_rename_target` (uses `check_name`; case-insensitive for SQLite and MySQL, but a case-only rename of the same table is refused too). In `plan()`, handle table actions before the view refusal: require `changes.len() == 1`. In `plan_changes`, for `RenameTable` call `check_rename_target` with `tables_in(conn, schema)`.
- [ ] **Step 4:** `cargo test change::` passes; `cargo clippy --all-targets` is clean.
- [ ] **Step 5:** Add a SQLite test that applies each action to a real in-memory database (follow the existing apply tests in that file), checking the table is renamed, emptied, dropped. Run; commit `feat: plan rename, truncate and drop for tables`.

### Task 2: Front-end types and tab rules

**Files:**
- Modify: `src/lib/api.ts` (`Change`), `src/lib/db/changes.ts`, `src/lib/types.ts` (`Tab` table: `epoch?: number`), `src/lib/app/tabs.ts`, `src/lib/hooks/useTabs.ts`, `src/components/layout/TabPages.tsx`
- Test: `src/tests/lib/app/tabs.test.ts`

**Interfaces:**
- Consumes: Task 1's serde names.
- Produces: `type TableAction = { kind: "rename_table"; to: string } | { kind: "truncate_table" } | { kind: "drop_table" }` (in `api.ts`, part of `Change`); `afterTableAction(tabs: Tab[], activeKey: string | null, connId: string, schema: string, table: string, action: TableAction): { rest: Tab[]; activeKey: string | null; activeChanged: boolean }`; `useTabs().applyTableAction(connId, schema, table, action)`.

- [ ] **Step 1: Failing tests:** drop removes the `c/s/t` table tab and picks a neighbour (as `afterClose`); truncate keeps key and position and increments `epoch`; rename replaces the tab in place with key `c/s/<to>`, `table` and `title` set to `to`, no `filter`, and `activeKey` follows it; tabs of another schema or connection are untouched; no open tab is a no-op.
- [ ] **Step 2:** `pnpm test tabs` — fails (not exported).
- [ ] **Step 3:** Implement. `TabPages` keys the table page by `` `${t.key}:${t.epoch ?? 0}` `` so it remounts. Add the three cases to both switches in `changes.ts`.
- [ ] **Step 4:** `pnpm test && pnpm exec tsc --noEmit && pnpm lint` pass. Commit `feat: keep table tabs in step with table actions`.

### Task 3: Dialog

**Files:**
- Create: `src/components/dialogs/TableActionDialog.tsx`
- Modify: `src/styles.css` if needed
- Test: `src/tests/components/dialogs/TableActionDialog.test.tsx`

**Interfaces:**
- Consumes: `api.previewChanges`, `api.applyChanges(id, schema, table, [change], true, true)`, `api.tableDetail`.
- Produces: `TableActionDialog({ conn, schema, table, isView, action: "rename" | "truncate" | "drop", onClose, onDone(change: TableAction) })`.

Behaviour: title "Rename X" / "Truncate X" / "Drop X"; SQL from the preview; rename has a "New name" input; truncate and drop have "Type <name> to confirm" and the button stays disabled until it matches exactly; a `role="alert"` warning lists referencing tables whose `on_delete` is CASCADE, SET NULL or SET DEFAULT (self-references excluded), for truncate and drop; text "Unsaved row edits on this table are discarded."; `busy` while applying; a thrown error or any `report.statements[].error` is shown and `onDone` is not called.

- [ ] **Step 1: Failing tests** (mock `@/lib/api` as `ConnectDialog.test.tsx` does): button disabled until the exact name; wrong case stays disabled; apply called once with `confirm_destructive` true and `onDone({kind:"drop_table"})`; double click applies once; cascade warning names `orders`; a report error keeps the dialog and shows it; rename passes `{kind:"rename_table",to:"clients"}`.
- [ ] **Step 2:** `pnpm test TableActionDialog` fails (module missing).
- [ ] **Step 3:** Implement with the shared `Dialog` and `Button`.
- [ ] **Step 4:** Tests, tsc, lint pass. Commit `feat: add the table action dialog`.

### Task 4: Menu and wiring

**Files:**
- Modify: `src/components/layout/Explorer.tsx`, `src/App.tsx`, `CLAUDE.md`

**Interfaces:**
- Consumes: `TableActionDialog`, `useTabs().applyTableAction`.
- Produces: Explorer prop `onTableAction(conn: Conn, schema: string, table: TableInfo, action: "rename" | "truncate" | "drop")`.

- [ ] **Step 1:** Replace the three `later(PHASE3)` table items. Views show Drop… only. On `advanced.read_only`, items are disabled with hint "This data source is read-only".
- [ ] **Step 2:** In `App.tsx`, hold the pending action, render the dialog lazily like `NewTableDialog`; on done: `applyTableAction`, then `refresh(conn)`.
- [ ] **Step 3:** Add a `CLAUDE.md` bullet for table actions.
- [ ] **Step 4:** `pnpm test && pnpm exec tsc --noEmit && pnpm lint && pnpm build`, and `cargo test` in `src-tauri`, all pass. Commit `feat: rename, truncate and drop tables from the Explorer`.
- [ ] **Step 5:** Give the person manual steps for `pnpm tauri dev` (no browser testing).
