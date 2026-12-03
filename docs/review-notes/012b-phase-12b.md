# Phase 12B: Extensible stack detection

## What changed
Shared directory scanning now invokes private toolchain rules; existing Node, Vite, and Expo suggestions remain supported.
Cargo detection suggests runnable binaries, including workspace members and mixed-toolchain projects.
Cargo uses persisted stack ID 4 and the existing Add Project and process-launch flow.

## Why it is built this way
Private rules reuse traversal without committing to a public plugin API. Cargo manifests are parsed without running a toolchain; explicit binary arguments preserve user choice and avoid ambiguous runs. Existing storage IDs, encrypted records, and rejection of unknown IDs remain unchanged.

## Tests by task: what they prove, and what they do NOT prove
- **12B.1:** Maintainer approved the detector and storage proposal and `toml` and `glob` dependencies. Documentation task; no executable test.
- **12B.2:** JS characterization and scanner-rule tests cover existing behavior, root and sibling rules. Full checkpoint: 220 tests. These do not establish Cargo target behavior.
- **12B.3:** 22 Cargo tests and 13 discovery tests cover targets, workspaces, coexistence, and regressions. Workspace checkpoint: 242 tests. Detection tests do not build projects.
- **12B.4:** App tests cover mixed Cargo, Node, and manual commands through save and reopen, stable Cargo ID 4, and executable, arguments, and working directory reaching the backend via the compiled isolated helper. They do not substitute for native picker or WebView2 checks.
- Final verification: 244 workspace tests passed, none ignored; formatting, strict Clippy, locked Rust 1.90 all-target check, and npm build passed.
- Mocked Tauri browser checks verified exact payload, matching Node/Cargo cards, card widths 613/917/1272 × 80 and fixed 146px Save button at 720×480, 1100×720, and 1440×900, with no main horizontal overflow. The 1440 card aligns with `figma-images/03 Add project.png`. Chromium was closed. Native picker and WebView2 were not separately tested this phase.
- Windows offline CLI smoke test on temporary copies: Cargo 1.90 single project built and ran twice, including reload with stack ID 4 and exact arguments and working directory; both workspace members printed their marker. This does not establish behavior for every Cargo version.

## Red evidence by task
- **12B.1:** No executable Red: proposal and approval only.
- **12B.2:** `scan_with_rules` test failed with E0425 before the seam existed. Its first assertion omitted the root and good sibling rule; corrected explicitly with maintainer approval. Existing JS characterization was green before refactoring.
- **12B.3:** Five E0599 failures showed missing Cargo behavior. Review regressions then exposed seven behavioral failures involving gate reinference, unnamed explicit targets, renamed-main duplication, 2015 autobins, and dotted targets; declared members under `vendor` also failed (expected 1, got 0). A later `members = ['*']` regression also skipped `vendor` (expected 1, got 0).
- **12B.4:** Helper test failed with invalid arguments and exit 1 before the test-only Cargo helper alias. App coverage passed against existing production behavior.

## Reviewer findings and how each was resolved
12B.2 fixed an empty conditional and type complexity; independent reviewer approved. 12B.3 corrected target and workspace regressions, including the final wildcard/vendor case; maintainer approved corrections to mixed-suffix and all-three-actual-target expectations, and reviewer approved the final result. 12B.4 reviewer approved. Repository visual-parity and Chromium-cleanup rules were added at user request.

## Manual check
In Add Project, select a mixed Cargo/Node folder: distinct cards should retain their commands and fixed control dimensions. Save, reopen, and verify Cargo command, arguments, and working directory. Native picker and WebView2 remain unchecked in this phase.

## Things to look at first
1. Cargo target inference and workspace member exclusions.
2. Saved Cargo ID and command round-trip.
3. Add Project card alignment and fixed Save width.

## 12B.5: Interactive terminal input and lifecycle
Final Proposal 003 was approved. The reviewed `cargo_terminal.rs` change keeps the prior handler armed and uses a bounded 400 ms observation for an actual `CTRL_CLOSE_EVENT` within the parent's existing 500 ms owned-job drain. The acknowledged event and existing kill-on-close and RequestedStop contracts remain in use. No exit-status inference, reattachment, or watcher was needed. Ordinary natural exits may incur up to roughly 400 ms additional latency.

A Cargo 1.90 offline scratch smoke used the release app as the actual helper: it wrote `2` and `3` into its Win32 console input, Rust `read_line` consumed both, the backend captured the prompts and `2 + 3 = 5`, and the process exited naturally with code 0.

Native Red evidence: Windows Terminal Close tab with the debug app helper and visible classic `ConsoleWindowClass` `WM_CLOSE` with the release helper each originally returned `0xc000013a` / `Unrequested`, leaving the session Failed while a sibling remained Running. An independent scratch test timed the actual callback after child exit by 106–181 µs in two runs; this is an observation, not a platform guarantee.

Green native checks used two real offline Cargo 1.90 prompt programs waiting on stdin. Uniquely titled Windows Terminal Close tab via UIA and classic `WM_CLOSE` each delivered one `Stopped` / `RequestedStop`, repeated at least five times per host; the sibling remained Running. App Stop then produced `Stopped` and the visible terminal disappeared on both hosts. Explicit App Stop and release-to-natural-exit races against actual close on each host produced one `Stopped`, with no duplicate outcome. Direct child natural exit codes 0, 37, and `0xc000013a` remained `Unrequested` in both profiles.

Automated lifecycle coverage verifies App Stop kills a descendant while a sibling survives; root natural exit 37 cleans up a descendant holding streams; and close-vs-finish ordering is atomic. Red evidence: missing helper/factory E0425; legacy numeric ownership child exit 41; missing preview variants E0599; overlapping synthetic secret and 128 KiB preview behavioral failures; descendant-root exit timeout; close-order E0432. Reviewer approved after the fix preserved the existing close acknowledgement on launch failure and skipped only the added wait. Log snapshots cap at 1024 bytes; oversized interactive lines over 2 MiB are omitted with notice. No new dependencies, storage, or IPC changes.

Final verification: 258 workspace tests passed, none ignored; formatting, strict workspace all-target Clippy, locked Rust 1.90 all-target check, and `npm run tauri:build -- --no-bundle` passed. Debug/release helper smoke checks passed. No GUI-dependent test was added to the default suite; UI automation checks used the scratch harness, not a full desktop WebView2 test. Existing tests cover descendant cleanup, separate output, and prompts.

## Open questions
Cargo 1.99 first builds can hang after the binary runs, including with unchanged `stackpad-cli run cargo run`; prebuilt 1.99 and fresh 1.90 runs finish. Processes were cleaned up; no backend changes were made. General de-slop remains separate and pending, including baseline sub-12px labels caused by the 13px root font size.
