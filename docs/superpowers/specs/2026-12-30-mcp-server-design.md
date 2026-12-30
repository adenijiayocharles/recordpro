# MCP server: let AI assistants use your data sources, where you can see it

Status: waiting for approval.

## Intent

A feature that draws people to RecordPro. An assistant such as Claude Code, Claude Desktop or Cursor can
read your schema and run queries through RecordPro, and you see and control what it does.

## Goals

- Works with any MCP client, with one command to set up.
- RecordPro never tells the assistant a password, host or user name. (A query can still ask the database who it is.)
- With RecordPro open, you watch each request and can approve or refuse it.
- With RecordPro closed, sources you have already allowed still work.
- Off for every data source until you turn it on.

## Non-goals

- Writing data or changing structure. This version is read-only.
- MongoDB and Redis.
- A chat window or AI model inside RecordPro.
- Access over the network, or from another computer.

## Anti-goals

- A query reaching a source you did not turn on.
- "Read-only" that only means the app looked at the first word.

## Approaches

| Approach | For | Against |
|---|---|---|
| Server only | Smallest, works with the app closed | Much like other database MCP servers; activity is invisible |
| Visible in the app | Live log and approval, the reason to choose RecordPro | Needs the app open |
| **Both (chosen)** | Approval when open, still useful when closed | Two paths to build and test |

## Access per data source

A new "AI access" choice on the connect dialog, for PostgreSQL, MySQL and SQLite:

| Choice | RecordPro open | RecordPro closed |
|---|---|---|
| **Off** (default) | Not listed to the assistant | Not listed |
| **Ask** | Schema is read freely; each query waits for you | Schema is read freely; queries are refused with "Open RecordPro to approve this" |
| **Allow** | Runs, and appears in the log | Runs, and is recorded |

A production source can be Off or Ask, never Allow. Turning Production on moves Allow to Ask.

There is one rule set. Closing the app only removes the ability to approve.

## What the assistant can do

| Tool | Returns |
|---|---|
| `list_sources` | Name, database type and database of each source that is not Off |
| `list_tables` | Schemas, tables and views |
| `describe_table` | Columns, keys, indexes, foreign keys |
| `run_query` | Up to 100 rows and 256 KB, and says when rows were left out |
| `explain_query` | The plan, never with Analyze |

## In the app

```
┌ AI activity ──────────────────────────────┐
│ claude-code → shop (production)           │
│ SELECT status, count(*) FROM orders …     │
│ [Run once] [Allow until it disconnects] [Refuse] │
├───────────────────────────────────────────┤
│ ✓ 14:02  described orders          [Open] │
│ ✓ 14:02  explain plan, 12 ms       [Open] │
└───────────────────────────────────────────┘
```

- A request waiting for approval brings up the panel and marks the status bar. Unanswered after 60 s, it is refused.
- The whole statement is shown before you approve. The assistant's name is what it says about itself.
- "Open" puts the statement in a console.
- "Allow until it disconnects" covers one assistant on one source. It is not offered on production.
- A button stops all AI access until you turn it back on, including with the app closed.
- Settings gets an "AI access" section: how to set up each client, with a Copy button.

```
claude mcp add recordpro -- /Applications/RecordPro.app/Contents/MacOS/recordpro --mcp
```

## How it works

- The assistant starts `recordpro --mcp`, which speaks MCP over standard input and output. `main.rs` already
  branches this way for the SSH password helper.
- It uses the official Rust SDK (`rmcp`), a new dependency.
- If the app is running, requests are passed to it over a socket readable only by you (a named pipe on
  Windows). No network port.
- If not, the same program answers itself, using the saved sources, Keychain passwords and SSH tunnels.
- The deciding and querying code is one module used by both, under `src-tauri/src/mcp/`.

## Where the yes is kept

Turning access on in the app stores, in the Keychain, a fingerprint of the source's settings together with
its password. Both the app and `--mcp` use only that. A source whose settings were changed any other way is
not listed until it is saved in the app again, so editing `connections.json` cannot turn access on or send a
password somewhere else. `--mcp` also runs only the system's own `ssh`. On Windows any program running as
you can read saved passwords, so this gives no protection there.

## Read-only, enforced

Every query, whatever the source's own Read-only setting says:

1. One statement only (`is_single_statement`), so nothing can end the transaction and carry on.
2. The existing read-only check (`read_only_violation`).
3. PostgreSQL and MySQL: inside a read-only transaction that is always rolled back. SQLite: `query_only`.
4. The source's time limit, and Stop from the panel.

`run::run` only does step 3 for read-only sources, so this path needs its own entry that always does.

This is not a complete guarantee. A database function can still have effects that a read-only transaction
allows. A database user that can only read is the strongest protection, and Settings says so.

## Risks to tell users about

- Rows the assistant reads go to its AI provider.
- Text stored in a database can try to steer the assistant.
- With "Allow", any program running as you could query that source through `recordpro --mcp` without its
  password. "Ask" does not have this problem.

## Records

AI queries go into query history, marked as from AI with the assistant's name (a new column). A source with
history turned off records nothing, but the panel still shows its requests while the app is open.

## Order of work

1. Access setting, the read-only path and `recordpro --mcp` with the app closed. Usable by itself.
2. The socket, the panel, approval, and the Settings section.

## To prove early

- `recordpro --mcp` can read the Keychain without a prompt in a signed build.
- The same program works as a stdio server on Windows, where release builds have no console.

## Testing

- Each access choice with the app open and closed, including production.
- Attempts to write, in every dialect: several statements, a write inside `WITH`, `SELECT … INTO OUTFILE`,
  comments that hide words.
- No password, host or user name in any reply, including connection errors.
- Live tests against PostgreSQL, MySQL and SQLite, as the other database tests do.

## Left to the builder

The panel's place and styling, the message format on the socket, and exact wording.
