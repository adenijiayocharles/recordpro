# Release Pipeline Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Merging a PR into `main` checks, builds and publishes a versioned macOS GitHub Release.

**Architecture:** A small pure function (`nextVersion`) computes the next version from existing `v*` tags and PR labels. A workflow runs the checks, computes the version, builds the dmg for both Mac architectures with the version injected via `tauri build --config`, and creates the tag and release. No commits go back to the repo.

**Tech Stack:** GitHub Actions, `tauri-apps/tauri-action`, pnpm, Rust, vitest.

**Spec:** `docs/superpowers/specs/2026-12-20-release-pipeline-design.md`

## Global Constraints

- Trigger: `pull_request` type `closed`, base `main`, `merged == true`.
- Default bump is patch; first release is `v0.1.0` when no `v*` tag exists.
- Label `minor` -> `X.(Y+1).0`; label `major` -> `(X+1).0.0`; `major` wins over `minor`.
- Targets: `aarch64-apple-darwin` and `x86_64-apple-darwin`, bundle `dmg`.
- Checks before build: `pnpm exec tsc --noEmit`, `pnpm lint`, `pnpm test`, `cargo test` (in `src-tauri`).
- Signing only if `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` secrets exist; never in the repo.
- Never push to `main` or `development`; repo version files are not edited.
- Commit messages use `feat:/fix:/chore:/ci:` prefixes, no mention of phases or chunks.

## Review Focus

- Re-run of the workflow when the tag already exists: skip the release, do not fail or duplicate.
- Tags that are not `vX.Y.Z` (e.g. `v1.0.0-beta`, `latest`) are ignored, not crashed on.
- Versions compare numerically (`v0.1.10` is newer than `v0.1.9`).
- A PR closed without merging does not trigger anything.
- One arch build failing must not publish a half release (release is created as a draft, published after both succeed).

---

### Task 1: Version calculator

**Files:**
- Create: `scripts/next-version.mjs`
- Test: `src/tests/scripts/next-version.test.ts`

**Interfaces:**
- Produces: `nextVersion(tags: string[], labels: string[]): string` (no `v` prefix). The file also runs as a CLI: `node scripts/next-version.mjs "<tags newline-separated>" "<labels comma-separated>"` prints the version.

- [ ] **Step 1: Write failing tests** in `next-version.test.ts` (import from `../../../scripts/next-version.mjs`):
  - `nextVersion([], [])` -> `"0.1.0"`
  - `["v0.1.0"], []` -> `"0.1.1"`
  - `["v0.1.9","v0.1.10"], []` -> `"0.1.11"`
  - `["v0.1.4"], ["minor"]` -> `"0.2.0"`
  - `["v0.1.4"], ["major"]` -> `"1.0.0"`
  - `["v0.1.4"], ["minor","major"]` -> `"1.0.0"`
  - `["v1.0.0-beta","latest","v0.3.2"], []` -> `"0.3.3"`
- [ ] **Step 2: Run** `pnpm test next-version` — expect FAIL (module missing).
- [ ] **Step 3: Implement** `nextVersion` and the CLI entry (guard CLI with `import.meta.url` check). Only tags matching `/^v(\d+)\.(\d+)\.(\d+)$/` count; pick the highest numerically.
- [ ] **Step 4: Run** `pnpm test next-version` — expect PASS; `pnpm exec tsc --noEmit` clean (add `allowJs`-safe typing via a `.d.mts` only if tsc complains).
- [ ] **Step 5: Commit** `ci: add a version calculator for releases`

### Task 2: Release workflow

**Files:**
- Create: `.github/workflows/release.yml`

**Interfaces:**
- Consumes: `scripts/next-version.mjs` CLI from Task 1.

- [ ] **Step 1: Job `check`** (ubuntu is not enough for Tauri deps, use `macos-latest`): checkout, pnpm + Node setup, Rust stable with cache, `pnpm install --frozen-lockfile`, then the four checks from Global Constraints.
- [ ] **Step 2: Job `version`** (needs `check`): checkout with `fetch-depth: 0` and tags; output `version` from the CLI, passing `git tag --list 'v*'` and the PR labels (`toJSON(github.event.pull_request.labels.*.name)` reduced to comma-separated). If tag `v<version>` already exists, output `skip=true`.
- [ ] **Step 3: Job `build`** (needs `version`, `if skip != true`): matrix over the two targets on `macos-latest`; `tauri-apps/tauri-action` with `tagName: v<version>`, `releaseName: RecordPro v<version>`, `releaseDraft: true`, `generateReleaseNotes` via `releaseBody` empty plus the follow-up step below, `args: --target <t> --config '{"version":"<version>"}'`, signing env passed from secrets (empty when unset). `permissions: contents: write`.
- [ ] **Step 4: Job `publish`** (needs `build`): `gh release edit v<version> --draft=false --generate-notes`.
- [ ] **Step 5: Validate** with `pnpm dlx actionlint` (or `brew install actionlint`) — expect no errors.
- [ ] **Step 6: Commit** `ci: publish a macOS release when a PR merges into main`

### Task 3: Docs

**Files:**
- Modify: `CLAUDE.md` (Git workflow section: replace "there are no GitHub Actions" with a line describing `release.yml`, the `minor`/`major` labels, tag-as-version, and the optional Apple secrets)

- [ ] **Step 1: Edit** that section. 
- [ ] **Step 2: Commit** `docs: describe the release workflow`
