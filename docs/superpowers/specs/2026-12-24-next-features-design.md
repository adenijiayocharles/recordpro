# Referencing rows, New view, New schema, Export schema

Built in this order, each on a branch stacked on the one before.

## Referencing rows
A cell's right-click menu has **Referencing rows**, one entry per foreign key that
points at this table (`orders (customer_id)`). Picking one opens that table
filtered to the rows pointing at the clicked row. Uses `TableDetail.referenced_by`.

## New view
A dialog for a name and a `SELECT` query, with the backend's SQL previewed. On
the schema and Views folder menus, and on the source menu for SQLite. The front
end sends the name and query, never a statement. Refused on read-only sources.

## New schema
A name, a SQL preview, then create. PostgreSQL always; MySQL only when the source
names no database (otherwise the Explorer would not show the new one). Not SQLite.

## Export schema
**Export…** on a schema (on the source for SQLite) saves every table and view's
DDL as one `.sql` file: structure only, no rows. Single tables already export data.

## Approach considered for export
Including rows would make it a backup tool (table ordering, size limits,
progress). Not wanted now.
