# MySQL and MariaDB functions and procedures

## Intent

The Explorer shows only tables and views, so a MySQL source's functions and stored
procedures cannot be seen. Users can browse, read, edit, run, create and drop them.

**Goals**
- "functions" and "procedures" folders under each MySQL database.
- A routine tab: read, edit, save, run.
- New routine from a template, and Drop.
- A failed save never leaves the routine missing without the user knowing and holding the old code.

**Not included**
- PostgreSQL (the next step, with its own design), SQLite, MongoDB, Redis.
- Triggers, events, debugging, renaming.
- Routines in Search everywhere, SQL completion or AI access.
- `DELIMITER` or `BEGIN … END` support in the console.

## Approaches

1. **A routine tab (chosen).** The whole editor text is one statement, so semicolons in the
   body do not matter. Parameters get a form and each result set its own tab.
2. **Through the console.** Fewer screens, but it changes how every script is split, and
   parameters are typed by hand.

## Explorer

- Each database's routines are read as soon as the source is connected, so the folders are ready and counted without being opened. The server's own databases are read when opened, like their tables. Refresh asks again.
- Routine menu: Open, Run…, Copy name, Drop…. Folder menu: New function… / New procedure…, Refresh.
- In MySQL's own databases (`mysql`, `sys` and so on) routines can only be read.

## Routine tab

- The SQL editor holding `CREATE … PROCEDURE|FUNCTION` from `SHOW CREATE`, with Save, Run and Drop.
- If the server hides the code (no right to see it), say so; the tab is empty and cannot save.
  Run and Drop stay available.
- Unsaved edits are covered by the existing close and disconnect prompts.
- The text must be a single `CREATE` of the same kind and name in the same database.
  A body of several statements has to sit between `BEGIN` and `END`, and a name such as
  `begin` or `end` needs backticks, so that nothing after the routine can run with it.

## Saving an edit

The review dialog shows the SQL that will run, then:

1. Refuse if the routine on the server changed since it was opened.
2. **Trial:** create the new code under a temporary name, then drop that. A syntax or
   permission error stops here and nothing has changed.
3. MariaDB: `CREATE OR REPLACE`. MySQL: `DROP`, then `CREATE`.
4. If the create fails, create the old definition again. If that fails too, show the old
   definition with a Copy button and say the routine is gone.

The routine keeps its `DEFINER`, `sql_mode`, character set and collation.

**Grants on the routine.** MySQL removes them on drop. They are read from `mysql.procs_priv`
and granted again after the save, and the dialog lists them. Most accounts cannot read that
table; the dialog then says grants cannot be checked and may be lost, and needs a tick.

MySQL has no atomic replace: a call made between the drop and the create fails.

## Running

- A form built from `information_schema.PARAMETERS`: a field per input, with a NULL tick.
- Procedures: `CALL` on a fresh connection, with session variables for `OUT` and `INOUT`,
  read back afterwards. Functions: `SELECT name(…)`.
- Each result set has its own tab, with the usual row and size limits. Output values have one more.
- A result with no rows cannot be told apart from the end of the call, so it is not shown.
- Stop and the source's query time limit close the run's connection (`KILL CONNECTION`, because
  `KILL QUERY` ends only the statement a procedure is on). The run is written to History with `?` in place
  of each value, since a typed value can be a password; error messages are left out then too.
- A run is not wrapped in a transaction: what the routine does stays done.

## New and Drop

- New opens a routine tab with a template; Save creates it. An existing name is refused.
- Drop shows the statement and needs the name typed.

## Safety

- Read-only sources: viewing only. Run is refused, since a routine can write.
- Production sources: save, run and drop ask first, enforced in Rust (`may_change`).
- Names are checked against the server's list, then quoted. Parameter values are escaped
  literals, checked against the parameter's type.
- Saving runs the editor's text. That is the same trust as the console; it must be one statement.

## Code

- Rust: `db/routines/` (shared types and the MySQL side), `commands/routines.rs`.
- Front end: a `routine` tab kind, `RoutineView`, `RunRoutineDialog`; the folders in `Explorer`.
- Tests: unit tests for the statement checks and the save steps; live MySQL tests for listing,
  round-tripping a definition, a failed save, grants, `OUT` values and several result sets.

## Left to the builder, to confirm on a real server

- That several result sets, including empty ones, can be told apart and keep their column names.
- How MariaDB treats routine grants on `CREATE OR REPLACE`. CI has no MariaDB.
