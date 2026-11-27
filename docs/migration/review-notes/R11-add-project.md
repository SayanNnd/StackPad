# Phase R11: Add project

## What changed
Implemented editable project detection, folder picking, and project saving in the Rust/Tauri app.
The flow supports selected detected instances, custom rows, command edits, validation, and distinct folder, metadata, IPC, and save errors.
Successful saves return to Projects and persist only selected rows; failed saves preserve the draft and existing store bytes.

## Why it is built this way
Detection and save logic remain in Rust, with the frontend presenting editable drafts and invoking the app commands.
This avoids duplicating detection or persistence rules in the UI; a frontend-only implementation was not taken.

## Tests by task: what they prove, and what they do NOT prove
- R11.1 tests prove editable drafts preserve command arguments, empty results are valid for readable folders, and unreadable metadata is handled safely. They do not prove visual behavior.
- R11.2 native UI checks cover picker cancellation, monorepo selection, edits, locked-metadata draft preservation, and custom rows. Browser checks with simulated IPC cover distinct picker errors. Neither establishes full visual parity.
- R11.3 Rust tests cover validation, selected-row persistence, command arguments, and preserving existing bytes on save failure. Native WebView2 checks verified return to Projects after save and draft retention after failure.

## Red evidence by task
- R11.1: focused test compilation failed with `E0432`; `detect_project` and `DraftStack` were absent.
- R11.2: native WebView2 showed Add project disabled with no picker route; follow-up reproduced a folder-required error displayed as a metadata-read failure.
- R11.3: initial save tests failed compilation with `E0560`/`E0599`/`E0609` for missing `edited_command` and `project_add`. The first implementation passed 6/7 tests; correcting the no-selection setup with maintainer approval brought that to 7/7. The new quoted Windows command test then exposed an invalid `0.command` error for an explicit empty argument. Fixing the parser brought the focused suite to 8/8. Native smoke originally wrote a project but stayed on Add Project; the navigation guard was corrected.

## Reviewer findings and how each was resolved
Final reviewer approved. Follow-ups removed an unreachable-stack panic, distinguished safe folder/metadata/IPC errors, preserved lowercase stack IPC and command arguments, aligned disabled controls and stale fields, and fixed successful-save navigation. The selected-row assertion remained intact after correcting its setup.

## Manual check
Native smoke verified opening and cancelling the folder picker, monorepo selection, edits and draft preservation when metadata was locked, custom rows, duplicate validation without writes, and save with quoted arguments. The saved row appeared in Projects; failed save preserved draft and file bytes. Existing local Figma export and Qt capture informed layout; live Figma access was limited. Full visual parity remains for R12A.

## Things to look at first
- Successful-save navigation and selected-row persistence.
- Error distinction and draft preservation on failure.
- UI visual parity remains incomplete.

## Open questions
R12 (Project Detail and Logs) is the next phase and requires separate approval.

## Verification
- `cargo test --workspace --locked`: 204 passed, none failed or ignored.
- Formatting, strict locked Clippy, locked Rust 1.90 all-targets, `git diff --check`, and `npm run tauri:build -- --no-bundle` passed.
- Pre-phase test-only PID/timestamp flake fix is documented separately; parallel `store_r75` runs had failed inconsistently while serial runs passed. Counter fix yielded 192 passing baseline tests with default parallelism.

## Visual follow-up
The Projects table applied flex styling directly to cells and nested a cell inside the Instances cell. Browser inspection measured different cell heights in the same row. The corrected table keeps all five cells in the row layout and puts flex styling inside the Actions cell. The populated and empty Projects screens and Add Project use the local Figma exports for palette, spacing, and layout. Projects displays paths relative to their parent; full paths remain searchable and available on hover. Browser checks verified aligned row borders, visible actions, and the pinned footer at 720×480, 1100×720, and 1440×900.
