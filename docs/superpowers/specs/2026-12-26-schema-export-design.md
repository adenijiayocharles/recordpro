# Schema export: structure, data and object choices

Status: waiting for approval.

## Intent

Export a schema to a file that rebuilds a **working copy on a different server** of the same database type. A script that loads but is missing something is a failure, not a partial success.

## Goals

- Choose Structure, Data, or Both.
- Choose which kinds of object go in, including views and stored procedures.
- Use the database's dump tool when installed, RecordPro's own exporter when not.
- Always say which one ran, and what was left out.

## Non-goals

- Converting between database types.
- MongoDB and Redis.
- Users, roles, server settings, or whole-server dumps.
- Importing or running the script from RecordPro.

## Approaches

| Approach | For | Against |
|---|---|---|
| Dump tools only | Complete and proven | Needs the tools installed |
| Built in only | Nothing to install | Most work, risk of silent gaps |
| **Both (chosen)** | Complete where tools exist, still works without | Two paths to maintain and test |

## The dialog

```
Export shop
Contents   (•) Structure and data  ( ) Structure only  ( ) Data only
Objects    [x] Tables      [x] Views          [x] Materialized views
           [x] Functions and procedures       [x] Triggers
           [x] Types       [x] Sequences      [ ] Grants and owners
Using      pg_dump 17.2
           Not included: extensions, objects in other schemas
                                        [Close]  [Save as .sql]
```

- Only kinds the database has are shown. SQLite: tables, views, triggers. MySQL: tables, views, functions and procedures, triggers, events, grants. PostgreSQL: as above.
- All ticked by default except grants and owners, because the other server may not have the same users.
- Data only uses Tables (and Sequences, for their current values).
- Structure only keeps today's preview, up to 2 MB of text. Anything with data goes straight to the file.
- A running export shows progress (bytes written) and can be cancelled. A cancelled or failed export leaves no file.

## Which exporter runs

| Database | Tool path | Otherwise |
|---|---|---|
| PostgreSQL | `pg_dump` and `pg_restore` | Built in |
| MySQL | `mysqldump` | Built in |
| SQLite | Never | Built in |

- Tools are looked for on PATH and in the usual Homebrew, Postgres.app and MySQL folders, since a packaged app has a short PATH. Settings can name a folder.
- A `pg_dump` older than the server is not used, and the dialog says why.
- If the tool fails, show its error and offer the built-in exporter. Never switch silently.

## Tool path

- PostgreSQL: `pg_dump -Fc` to a temporary file, then `pg_restore -L <list> -f <file>` with the list filtered to the ticked kinds. `pg_dump` alone cannot leave out functions, types or triggers.
- MySQL: `--single-transaction`, plus `--routines`, `--events`, `--triggers`, `--no-data`, `--no-create-info` as ticked. Unticked views are passed as `--ignore-table`.
- The password never goes on the command line or into a log. PostgreSQL uses the child's environment; MySQL uses a 0600 temporary option file, removed afterwards.
- SSL settings are passed on, and an open SSH tunnel is reused. If a setting cannot be passed on faithfully, use the built-in exporter. Never weaken it.

## Built-in path

- Order: schema, types, sequences, tables, data, sequence values, indexes, functions, views, foreign keys, triggers, grants. Objects that depend on each other are sorted so each comes after what it uses.
- Rows are streamed, not held in memory, and read in one consistent snapshot. No row limit.
- Values must survive the round trip: NULL, binary, JSON, arrays, dates, large numbers, generated and identity columns.
- Anything found that it cannot reproduce (aggregates, partitioning, row security, for example) is listed in the dialog before saving and in the script's header.

## Both paths

- `DEFINER` clauses are removed from MySQL output unless grants and owners is ticked, so the script loads where that user does not exist.
- Unticking a kind that another ticked object needs (types used by a table) gives a warning.
- Exporting is allowed on read-only sources. The file is written through the existing `FileSink`.

## Testing

A live round trip per database and per path: build a schema holding every object kind and awkward values, export it, load it into an empty database, compare structure and rows. Command arguments, list filtering and ordering get unit tests.

## Build order

1. Built-in exporter with data and the new object kinds.
2. The new dialog.
3. Tool path.

## Left to the builder

Internal module layout, the wording of messages, the progress event shape.
