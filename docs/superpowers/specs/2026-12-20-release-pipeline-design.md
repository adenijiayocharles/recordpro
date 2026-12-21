# Release pipeline (short design)

## Intent
Every merge of a PR into `main` (which only takes PRs from `development`) builds RecordPro and publishes a GitHub Release, with no manual version editing.

## Goals
- Checks run first (`tsc`, `pnpm lint`, `pnpm test`, `cargo test`); a failure means no release.
- macOS builds for Apple Silicon and Intel, `.dmg` attached to the release.
- Version comes from git tags: first release is `v0.1.0`, then patch +1 each time.
- A `minor` or `major` label on the merged PR bumps that part instead (resetting lower parts).
- Release notes generated from merged PRs.

## Non-goals
- Windows/Linux builds. Pushing anything back to `main`. Auto-merging.

## Constraints
- Nothing pushes to protected branches, so the repo's version files are not edited; the computed version is injected at build time (tauri `--config` override) and the tag is the source of truth.
- Signing/notarization only when `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` secrets exist; otherwise an unsigned build.
- Trigger: `pull_request` closed + merged into `main`. Not any push.
- `CLAUDE.md` "no GitHub Actions" line is updated to describe this workflow.

## Approaches
A. Tags are the truth, version injected at build (chosen). B. Workflow commits bumped files to `main` (rejected: pushes to a protected branch, re-triggers itself). C. Hand-bump in each PR (rejected: not automatic).

## Left to the builder
Job layout, action versions, how the label is read, handling of a re-run when the tag already exists (skip, don't fail).
