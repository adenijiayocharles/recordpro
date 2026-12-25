# Drop schema / drop database

The Explorer can create a schema (PostgreSQL) or database (MySQL) but not drop one.

## Design
- Right-click a schema row: "Drop schema…" (PostgreSQL) or "Drop database…" (MySQL). Not SQLite, whose database is the file.
- The dialog shows the backend's SQL and the table and view counts, and needs the name typed.
- PostgreSQL: "Also drop everything in it" adds `CASCADE`, off by default. The dialog warns that it can also remove views and foreign keys in other schemas.
- MySQL: `DROP DATABASE` always removes everything, and the dialog says so. Refused when the source names a database, since the source would stop working.
- Disabled on read-only sources; production sources get the usual prompt.
- Afterwards the schema's table and diagram tabs close and the Explorer refreshes.

## Approaches
1. Opt-in `CASCADE` (chosen): PostgreSQL refuses a non-empty schema unless asked.
2. Never cascade: safest, but the schema must be emptied first.
3. Always cascade: quickest, easiest way to lose data.

## Encoding for a new MySQL database
"New database…" offers a character set and, once one is chosen, its collation, both read from the server. Left alone, the server decides. PostgreSQL schemas have no encoding, so that dialog is unchanged.

## Not included
Dropping a PostgreSQL database. The Explorer lists only the connected database's schemas.
