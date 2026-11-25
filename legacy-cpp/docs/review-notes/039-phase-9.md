# Phase 9: Session layer and CLI harness

## What changed
9.1 added `Session` orchestration for per-instance start/stop/restart, callbacks, URLs, error lines, and log-open warnings.
9.2 applies and persists per-instance flags and environment edits; launches requiring locked saved overrides are blocked.
9.3 samples per-instance CPU and working-set memory through the Windows backend and exposes metrics through `Session`.
9.4 extends `stackpad-cli run-project` to detect, save, launch, label output, persist logs, handle Ctrl+C, and stop process trees.
9.5 completed with maintainer checks on Webring, CitizenSignal, and Fireteam Ballot.

## Why it is built this way
`Session` owns process orchestration and connects existing core modules, keeping the CLI as a thin acceptance harness and future GUI seam. CLI interruption uses the existing process/job cleanup path rather than terminating only the immediate child. Windows process metrics are derived from processes still owned by the instance job.

## Tests by task: what they prove, and what they do NOT prove
9.1 tests cover lifecycle operations, event routing, log-open warnings with live output, retained callback tokens, and overlapping instances. They do not exercise GUI-thread marshalling.
9.2 tests cover next-start flags/environment edits, persistence, locked-vault launch gating, and launches that require no saved secrets. They do not prove redaction for derived/encoded values or values independently loaded from `.env`; no separate encrypted CLI fixture was added (vault gating is covered through `Session`).
9.3 tests cover initial CPU-sample absence, real child working-set inclusion, and independently measured normalized positive CPU usage. Production guards also reject nonmonotonic or zero-interval CPU samples and Win32 partial working-set query errors; tests did not inject those conditions.
9.4 CLI integration tests cover detection, persistence, labeled live output/logs, stop behavior, Unicode project paths, Ctrl+C exit status, and process-tree cleanup. Task 9.5 adds real-project coverage on three checkouts.

Clean MSVC x64 Debug build with `/W4`: 116/116 CTest tests passed, with no warnings or skips. Eight repeated CLI Ctrl+C checks passed.

## Red evidence by task
9.1: `build-phase-9/red-9.1-ctest.txt` records all four behavior tests failing with a temporary test-only no-op linked through ignored `inject.cmake`; injection was disabled afterward. `red-9.1-review-ctest.txt` records stop/retry failures before fixes.
9.2: `red-9.2-ctest.txt` records six case failures; `red-9.2-review-ctest.txt` records marker-collision safe-line assertions failing before the masking fix.
9.3: `red-9.3-ctest.txt` records failures for `wait_until` sample counts and `first.has_value()` before metrics implementation.
9.4: `red-9.4-ctest.txt` records missing `projects.json` and a private probe exit of 8 because CLI did not return 130 on Ctrl+C. `red-9.4-review-ctest.txt` records the Japanese-root scenario failing before metadata save and timing out.

## Reviewer findings and how each was resolved
Reviewers approved tasks 9.1–9.4 after fixes. For 9.1, retained callback tokens, synchronization, and overlap behavior were covered. For 9.2, the owner-thread contract and one-pass literal masking were clarified and marker-safe neighbors plus other encrypted overrides were preserved. For 9.3, sampling uses finite monotonic CPU deltas, avoids partial working-set results, preserves the token-retirement lock invariant, and normalizes child-work checks. For 9.4, paths are converted through UTF-8, persistence checks are structured, the Japanese-root test lives in `core/tests/cli_unicode_test.cmake`, and a zero private-console probe result means exit code 130 with both workers ended.

## Manual check
The maintainer confirmed Webring's frontend and backend ran, Fireteam Ballot used its usual Vite dev command, and CitizenSignal's Expo frontend and Node backend started and stopped through `run-project`. The CLI interleaves labeled output in one terminal; Phase 12 plans per-instance log panels and a side-by-side split view. Windows console rendering of UTF-8 glyphs is a non-blocking follow-up. No external clones or new dogfood fixtures were added.

## Things to look at first
- `core/src/session.cpp` and `core/tests/session_test.cpp`: lifecycle, events, per-instance settings, and metrics exposure.
- `cli/main.cpp` and `core/tests/cli_run_test.cmake`: end-to-end CLI flow, persistence, and interruption.
- `core/src/process_windows.cpp` and `core/tests/process_test.cpp`: process metrics and job cleanup.

## Open questions
Fix Windows CLI rendering of UTF-8 glyphs. `Session` literal redaction does not cover derived/encoded secrets or values independently loaded from `.env`; the CLI keeps the vault locked.
