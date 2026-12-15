# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

The build plan (design tokens, stack, screens, phases, rules) is in `doc.md`:

@doc.md

## Current state

No code yet. Phase 1 starts with the Tauri 2 scaffold. Once the scaffold exists, replace this section with the real build, lint and test commands, including how to run a single test.

## Architecture (planned)

- The Rust side of Tauri owns database connections, drivers and secrets. The React front end reaches them through Tauri commands.
- Passwords go to the Keychain through `keyring` from the first connection dialog onwards. Phase 5 lists Keychain storage, but the rule against plain-text passwords applies in every phase.
- SQL engines (SQLite, PostgreSQL, MySQL) share the SQL grid. MongoDB and Redis have their own results views, so the connection and results layers should not assume tabular data.
- Header, tool rail, Database Explorer and status bar are one shell shared by every workspace screen.
