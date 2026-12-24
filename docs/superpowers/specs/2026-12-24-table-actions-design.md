# Table actions: Rename, Truncate, Drop

## Why
The Explorer's table menu shows Rename, Truncate and Drop as "Not built yet". They are everyday actions in a database IDE.

## Goals
- Rename, truncate and drop a table from the Explorer on PostgreSQL, MySQL and SQLite; drop a view.
- The person sees the exact SQL before it runs, and cannot destroy data by one stray click.

## Non-goals
Column menu items, New view, New schema, renaming views, MongoDB and Redis, any CASCADE option.

## Approaches
1. **New cases in the structure-change pipeline (chosen).** `Change` gains rename, truncate and drop; `preview_changes` and `apply_changes` are reused with their name checks, read-only refusal, destructive confirmation and production prompt. Cost: the pipeline assumed the table survives.
2. Separate commands. Keeps table actions apart, but duplicates those checks, which could drift.
3. Pre-filled console. Least work, but no confirmation and no Explorer or tab updates.

## Behaviour
- **Menu:** tables get Rename…, Truncate…, Drop…; views get Drop… only. Disabled with a reason on read-only sources.
- **Dialog:** shows the backend's SQL. Truncate and drop need the table name typed exactly. Rename needs a new name that differs and clashes with no table or view in the schema.
- **SQL:** `ALTER TABLE … RENAME TO` (MySQL: `RENAME TABLE`); `TRUNCATE TABLE` (SQLite: `DELETE FROM`); `DROP TABLE` or `DROP VIEW`. All names are checked against the real schema, then quoted.
- **Foreign keys:** no CASCADE is added. A refusal is shown as the server words it. When another table's foreign key to this one has `ON DELETE CASCADE` or `SET NULL`, the dialog warns, naming those tables, because SQLite's DELETE or DROP changes their rows.
- **Afterwards:** the Explorer refreshes. Rename reopens the table's tab under the new name; truncate reloads it; drop closes it. Pending row edits on that table are discarded, and the dialog says so.
- **Failure:** the dialog stays open with the error, and nothing else changes.

## Left to the builder
Dialog component layout, using the shared `Dialog`; test layout under the existing `tests` folders.
