# Rust workspace cutover

## What changed
- Added 13 ordinary phase notes; notes for phases 6 and 9 were reconstructed because originals were missing. Maintainer confirmed the real-project check; individual results are unavailable.
- Restored root-level project documentation and brief; accepted ADR-011.
- Retired the reference implementation and transition-only docs/config. No production behavior or shared fixture content changed; the schema-1 reference vector was renamed with identical Git blob.

## Why it is built this way
The repository now presents the Rust workspace as the maintained project. Keeping transition material or stale local editor configuration would misstate the supported project. No replacement behavior was needed.

## Checks
- Before edits: the project brief and Phase 6 and 9 notes were missing, and the retired trees and references were still present.
- Before cleanup: 132 reference CTests, 16 direct detection comparisons (exit code and normalized combined output), full Rust workspace baseline, and 17 focused Windows tests passed.
- Fresh Cargo target, locked and offline: 217 workspace tests passed (0 failed, 0 ignored); workspace build and strict all-target Clippy passed.
- Formatting, locked Rust 1.90 all-target check, and Vite build passed. `npm run tauri:build -- --no-bundle` from `app/` produced `target/release/stackpad-app.exe` at the workspace root.
- Final 108-file path/text/local-link scan found zero issues; binary payloads and generated or ignored outputs were excluded from text scanning. `git diff --check` passed.
- Confirmed schema-1 vector rename preserves its Git blob.

## Reviewer findings
Approved after verifying the preserved blob, 15 tests, stale local editor configuration removal, release executable path, and Windows check evidence.

## Manual check
Windows UI Automation found the enabled Add Project button in the release WebView2 window and verified clean application exit.

## Things to look at first
- [Next phase](../../PLAN.md#phase-12b-extensible-stack-detection).
- [Windows graceful-stop decision](../adr/011-windows-graceful-stop.md).

## Open questions
Phase 12B is next and requires separate approval. Per-project results for the earlier maintainer check were not recorded.
