# RecordPro

A desktop database IDE for macOS and Windows, in the style of DataGrip. It is open source under the Apache-2.0 license.

RecordPro connects to **SQLite, PostgreSQL, MySQL, MongoDB and Redis**, with a SQL editor, a fast data grid, schema tools, and import and export.

## Features

- **SQL editor** with completion, inline errors, query history, manual or automatic transactions, and an explain-plan view.
- **Data grid** that pages and sorts in the database, so large tables stay fast. Edit, insert and delete rows, and review the changes before they are applied.
- **Schema tools:** table structure, DDL, a schema diagram, structure changes with a preview, and a table compare that writes sync scripts as text (it never runs them).
- **Import and export:** CSV import with column mapping, and export to CSV, TSV, JSON, SQL and Markdown.
- **MongoDB:** filter, sort and project, tree, table and JSON views, document editing, indexes and aggregation.
- **Redis:** key scan with pattern and type filters, value viewers for each type, TTLs, and a console.
- **SSH tunnels and SSL** for connections, and a read-only mode and production guard for sources you do not want to change by accident.
- **AI assistants (MCP):** let Claude Code or another assistant read the schema and run read-only queries, per data source, with approval and a log in the app. Off until you turn it on.
- **Passwords live in the macOS Keychain or Windows Credential Manager**, never in a settings file.
- **Updates itself** from GitHub Releases. You can turn that off in Settings.

## Install

Download the installer for your computer from the [latest release](https://github.com/adenijiayocharles/recordpro/releases/latest):

- `RecordPro_<version>_aarch64.dmg` for Apple Silicon (M1 and later)
- `RecordPro_<version>_x64.dmg` for Intel

Requires macOS 11 or later. Open the `.dmg` and drag RecordPro to Applications. Releases are signed and notarized. From version 0.1.2 on, the app checks for updates by itself.

On Windows (64-bit), run `RecordPro_<version>_x64-setup.exe`. The installer is not code-signed yet, so SmartScreen warns about it: choose **More info**, then **Run anyway**.

## Build from source

You need [Node.js](https://nodejs.org), [pnpm](https://pnpm.io), and a recent [Rust](https://rustup.rs) toolchain (the project uses the 2024 edition).

```sh
pnpm install
pnpm tauri dev      # run the app (Vite on port 1420 plus the Rust backend)
pnpm test           # front-end tests
cargo test          # database-layer tests, run in src-tauri/
pnpm package        # release build: .app and .dmg under src-tauri/target/release/bundle/
```

A debug build keeps its data in `~/Library/Application Support/com.recordpro.app.dev`, apart from an installed release. See [CLAUDE.md](CLAUDE.md) for the code layout and architecture notes, and [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.

## License

[Apache-2.0](LICENSE)
