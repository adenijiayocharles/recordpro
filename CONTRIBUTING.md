# Contributing

Thanks for helping. A few rules keep `main` releasable.

## Branches

- `main` takes pull requests from `development` only, and every merge into it publishes a release.
- `development` takes pull requests from feature branches.
- Work on a branch off `development` (`feat/…`, `fix/…`, `chore/…`, `docs/…`) and open a pull request into `development`.
- Nobody pushes to `main` or `development` directly. After cloning, run `git config core.hooksPath .githooks` once; it refuses those pushes from your machine.

## Commits

Start every commit message with a type: `feat:`, `fix:`, `chore:`, `docs:`, `ci:`, `refactor:`, `perf:` or `test:`.

## Before you open a pull request

```sh
pnpm exec tsc --noEmit
pnpm lint
pnpm test
cd src-tauri && cargo test && cargo clippy --all-targets
```

Tests live in `tests` folders that mirror the code: `src/tests/<path>` for the front end and `src-tauri/tests/unit/<path>.rs` for Rust. Add a test next to the module you change. [CLAUDE.md](CLAUDE.md) explains the layout.

Passwords must never be stored in plain text. They go through the Rust side into the macOS Keychain, not into `localStorage` or a config file.

## Releases

A merge of `development` into `main` publishes the next version automatically: the patch number goes up by one. Put a `minor` or `major` label on that pull request to raise that part instead. The version comes from the git tags, so do not edit the version fields by hand.

If a release run fails, fix the cause, then start it again from the Actions tab (Release, Run workflow, on `main`). A draft left by the failed run is reused.

## Reporting a security problem

Please do not open a public issue for a vulnerability. Use GitHub's private vulnerability reporting on this repository instead.
