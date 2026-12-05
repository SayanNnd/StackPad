# Pre-16 cleanup: Environment profiles

## What changed
- Removed the legacy Environment option from the cleanup flow while preserving existing encrypted profiles and migration behavior.
- Corrected discovery so it exposes no `.env`, locked, or named-environment entries.
- Made draft/cancel/stale handling and successful outcomes independent of refresh.

## Why it is built this way
The cleanup keeps the approved environment model intact without exposing legacy state as a selectable option. Separating operation outcomes from refresh avoids treating a completed save or recovery as failed when refresh does not succeed.

## Tests by task: what they prove, and what they do NOT prove
- Focused UI and Rust tests cover removal of Legacy selection and the corrected discovery and outcome behavior. They do not prove behavior against real user projects.
- Serial workspace tests and build checks establish compile, formatting, lint, and test health; they do not replace native interaction checks.

## Red evidence by task
- Static UI test failed for the Legacy option.
- Rust new-contract test failed with `E0599`.
- Test-only move and lookup defects were corrected; focused tests then passed.

## Reviewer findings and how each was resolved
Independent reviewer findings were addressed: discovery now exposes no `.env`, locked, or named-environment entries; draft, cancel, and stale cases are handled; successful outcomes do not depend on refresh.

## Manual check
Headless `agent-desktop` check used an isolated profile and synthetic Node project. Opened Environment while the vault was locked; recovery showed only the template, with no `.env`. After unlock, recovered and verified new Config selection while Launch stayed Default; secret remained masked. Disk read-back confirmed the new name was saved, the legacy entry removed, and no `.env` created.

Captured 1102×722, 1426×893, and 706×473 window presets. Reference-size controls fit; at the minimum preset the inspector was below the fold, so full minimum-fit was not verified. Existing navy styling remains; Charcoal parity is deferred to 16.4. No real projects or Charcoal parity are claimed.

Native idle close timed out after resize. Confirmed the synthetic process tree terminated and no owned WebView or windows remained.

## Things to look at first
- Discovery and recovery behavior with a locked vault.
- Saved environment selection versus independent Launch selection.

## Open questions
- None noted.

## Verification
- Workspace tests passed with `--test-threads=1`.
- `cargo fmt --all -- --check`, Clippy with `-D warnings`, Rust 1.90 check, npm build, and `npm tauri debug` without bundling passed.
