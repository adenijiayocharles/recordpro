# Column menu: Add index, Rename, Drop column

## Intent
The three items on a column in the Explorer are greyed out. Make them work.

## Approaches
- **A (chosen):** open the table's Structure view with that step started, then
  Review and apply as usual. Reuses the SQL preview, the destructive
  confirmation and the production prompt, and joins changes already queued.
- **B:** a dialog in place that applies at once. The user stays put, but a queued
  change on an open tab could be left pointing at a column that is gone.

## Behaviour
- Add index: the Add index dialog with the column ticked.
- Rename: the rename dialog.
- Drop column: the drop is queued and shows in the pending changes.
- A column with a queued drop is not queued or renamed again; a queued rename
  means Add index ticks the new name.
- Views offer none of the three. Read-only sources show them disabled.
- A request is used once: a remounted tab must not replay it.
