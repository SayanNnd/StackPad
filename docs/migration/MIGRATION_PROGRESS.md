# R0 progress: legacy isolation and Cargo scaffold

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R0.1 | Pre-move CMake baseline stopped before build/tests: libsodium stable archive expected SHA `e5c4112f...67521d1`, but official Minisign-verified archive SHA was `db8ba717...a402f9`. No tests ran during this baseline. | Pin updated to the verified hash. This was a dependency-integrity correction, not a build or test result. |
| R0.2 | No separate Red result recorded. | Exact R0 moves completed; see [MAPPING.md](MAPPING.md). |
| R0.3 | Pre-move configure was blocked by the hash mismatch above; build and tests did not run. | Fresh post-move Release Qt build succeeded; 132/132 legacy CTest tests passed. Debug attempt had 6 QML failures because Qt Release `qmltestrunner` cannot load a Debug plugin. Release profile is required for Qt test-runner compatibility. |
| R0.4 | `cargo test --workspace` failed because root Cargo manifest was missing. | One smoke test passed; review approved. |
| R0.5 | Three Cargo member manifests/workspace members were missing. | Workspace tests, `cargo fmt --all -- --check`, strict Clippy, and scaffold checks passed; review approved. |
| R0.6 | Required migration markers were absent. | Migration markers/build-output ignore rule added; scaffold and review approved. |
| R0.7 | `MIGRATION_PROGRESS.md` and `MAPPING.md` were missing. | Both documents created; scaffold check passed after creation. |

## Verification notes

- CMake baseline did not reach build or tests; no pre-move test result is claimed.
- Post-move Qt verification used Release configuration. Debug QML failures were a runner/plugin configuration mismatch, not a passing test result.
- Rust scaffold checks are not evidence of later migration phases or behavioral parity.

## R1 progress: Rust foundation and core contracts

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R1.1 | No distinct R1.1 Red failure recorded; the missing-workspace failure is documented under R0.4. | Workspace test, formatting, and strict Clippy checks passed; review approved. |
| R1.2 | The three `package-command` tests failed against the unported mode: peer `ready` markers were missing, Windows `worker.pid` was not created, and invalid arguments returned generic rather than legacy-specific stderr. | Ported every testhelper mode referenced by legacy core tests. The three focused tests passed; full workspace suite passed (22 tests), `cargo fmt --all -- --check` and strict Clippy passed. Quick-stop and package-command reviews approved, followed by whole-task R1.2 review approval. |
| R1.3 | Not applicable; this task proposes interfaces rather than behavior. | Architect drafted [R1 core contracts](proposals/R1-core-contracts.md), covering public model types, module interfaces, invariants, ownership, errors, threading, and R1.5 interface-test coverage. |
| R1.4 | Maintainer approval required. | Maintainer approved the proposal and resolved its alternatives; module-qualified API, `SystemTime`, validated IDs, typed unreadable-path errors, full store signatures, read-only `model::InstanceStatus`, borrowed session services, terminal event disconnection, and safe path/source diagnostics are frozen. |
| R1.5 | Initial focused Red: `error[E0432]: unresolved imports stackpad_core::{classify, detect, logstore, model, process, session, store, urlscan}`; eight public modules absent. Reviewer-driven Red: five `error[E0599]` missing-variant failures for `ProcessError::{Launch, Stop, InvalidRunToken, RunEnded, MetricsUnavailable}`. | Added approved `ProcessError` variants with I/O sources and compile-only coverage. Final fresh review approved with no findings. Orchestrator checks pass: focused test 1/1, workspace 24 tests, formatting, strict Clippy, and `git diff --check`. |

R1.4 approval freezes the public contracts; it does not imply implementation.

### Re-verification (2026-11-25)

- `cargo test --workspace`: passed; 24 tests passed, 0 failed, 0 ignored (1 public-contract test, 1 workspace smoke test, 22 testhelper integration tests).
- `cargo fmt --all -- --check`: passed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passed.
- `git diff --check`: passed; Git reported existing LF-to-CRLF working-copy warnings.
- R1.1/R1.2 still verify on the current branch. R1.4 is approved and frozen. R1.5 review approved; compile/use coverage only, behavior tests remain in R2–R9.

## R2 progress: Stack detection

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R2.1 | Initial fixture helper resolved above the repository; corrected before accepting Red evidence. Against the pre-implementation commit with the corrected path, the Vite, Node, and Expo draft tests failed because detection returned zero suggestions; unknown and empty cases passed. | Fixture-driven tests pass after R2.2 implementation. Shared fixtures remained read-only. |
| R2.2 | The same three fixture assertions failed against the stub; the updated public-contract test failed with `E0425` because `DetectedInstanceDraft` was not implemented. | Added the approved ID-free draft type and basic Node/Vite/Expo detection. Maintainer approved `serde_json` 1.x; lockfile resolved 1.0.154. Workspace: 29 tests passed; formatting, strict Clippy, and `git diff --check` passed. Fresh scope-correct review approved. |
| R2.3 | `package_manager.rs` failed on the pnpm fixture and simultaneous-lock precedence because the implementation always returned npm. | Added regular-lockfile selection in legacy priority order and matching command executables. Focused tests: 2 passed; workspace: 31 tests passed; formatting, strict Clippy, diff check, and fresh review approved. |
| R2.4 | Initial BFS assertion incorrectly included a non-runnable root; corrected before accepting Red evidence. Against the pre-implementation commit, monorepo, depth-two, and BFS cases failed; the excluded-directory assertion passed because root-only code did not scan children. | Added depth-2 breadth-first traversal, sorting and legacy exclusions. Discovery tests: 4 passed; workspace: 35 tests passed; formatting, strict Clippy, diff check, and fresh review approved. |
| R2.5 | After correcting a malformed test case that contained a valid Vite script, the core suite had one valid failure: unreadable nested metadata suppressed its readable runnable descendant. | Nested detection I/O errors now omit only that draft while scanning readable descendants; unreadable roots still return `DetectError::Io`. Malformed/wrong-type, missing/blank scripts, unreadable, empty, UTF-8/space paths and fixture variants covered. Workspace: 45 tests passed; formatting, strict Clippy, diff check, and fresh review approved. |
| R2.6 | After correcting fixture paths to normal absolute paths, all 7 CLI tests failed against the empty binary: no output, and invalid/missing arguments returned 0 instead of 2. | Added std-only `detect` CLI using `stackpad-core`. Workspace: 52 tests passed; formatting, strict Clippy, and diff check passed. Direct parity with the legacy binary passed for Vite, monorepo, Unicode path, unknown directory, invalid file, and missing arguments. Fresh review approved. |

The first review requested malformed-input tests and removal of test-only `unwrap()` calls. These are outside R2.1/R2.2: malformed-input coverage remains in R2.5, and the no-`unwrap` rule applies to production code. No source changes were needed after clarification.

## R3 progress: Windows process launch and CLI parity

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R3.1 | Windows test initially failed because the approved backend factory and direct `windows-sys` dependency were absent. Follow-up tests exposed foreign-token acceptance and incorrect inherited-environment coverage; an injected assignment-failure test initially failed to compile because its private seam was absent. | Added the approved Windows-only factory, suspended launch with kill-on-close Job Object assignment before resume, environment inheritance/overrides including Unicode, redirected pipes, foreign-token rejection, and terminate-and-wait cleanup on assignment failure. Tests cover live Job membership. |
| R3.2 | Streaming test failed because the event channel closed before six expected stdout/stderr lines. Token-drop test timed out because the owned process survived token drop. Stop-all test failed to compile because its private test seam was absent. | Added separate line readers with CRLF/LF framing and final-partial-line delivery; token drop now terminates the job and joins readers. Stop-all snapshots under lock, terminates/joins outside it, attempts every run, and returns the first error. |
| R3.3 | Natural and forced-stop tests saw channel closure before `Exited`; an already-exited stop test initially failed to compile because its private seam was absent. | Added completion events with actual exit code, cause and forced state after reader drain; forced stop terminates the owned tree. Already-exited cause preservation moved from R6.6 into R3.3; double-stop safety remains in R6.6. |
| R3.4 | Bare and explicit `.cmd` shim launches failed with `NotFound`; additional tests showed empty-PATH cwd lookup failed and parenthesized `.cmd` arguments were accepted. | Added effective-PATH/cwd executable lookup, safe `cmd.exe` launch and argument/flag quoting, empty PATH-entry cwd behavior, metacharacter/control validation including parentheses, and defensive `.bat` rejection. Shims are generated temporarily by Windows tests; no script is committed. |
| R3.5 | All initial CLI `run` tests failed because the CLI only supported `detect`; an exit-257 test caught truncation to 255; review caught LF output instead of legacy CRLF. | Added labeled Windows CLI `run`, separate stream routing, argument preservation, launch/usage errors, and full Windows exit-code forwarding with exact CRLF output. `run-project` remains deferred to R9; detect tests remain green. |

R3/R6 sequencing changes approved by the maintainer: R6.1 launch/Job Object foundation moved to R3.1; R6.5 stop-all/destruction moved to R3.2; R6.6 already-exited cause preservation moved to R3.3, while double-stop safety stays in R6.6. Full workspace: 71 tests passed; formatting, strict Clippy, `git diff --check`, and fresh task reviews passed. See [R3 review note](review-notes/R3-windows-process.md).

## R4 progress: Concurrent instances and state

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R4.1 | Focused tests first failed because `Session::start` returned `Unsupported`. Added regressions then showed async exit left `Session::status` as `Running`, launch failure left it `Starting`, and drop timed out when `ProcessBackend::stop` failed before releasing the handle. | Added concurrent session starts, per-instance event forwarding and status, launch-failure isolation, and handle release before drain join. Four focused tests pass; workspace: 75 tests passed; formatting, strict Clippy and `git diff --check` pass. Final fresh review approved with no findings. |
| R4.2 | Focused tests failed because `Session::stop` and restart returned `Unsupported`. Reviewer then requested direct coverage of every checked transition and rejection preserving details. | Added checked legacy transitions, terminal restart cleanup, safe no-op stop, and test-only transition-matrix/preservation coverage. Workspace: 77 tests passed; formatting, strict Clippy and `git diff --check` pass. Final re-review approved. |
| R4.3 | Three `run_all` tests failed because it returned `Unsupported`; launch failure left status `Idle` and child-exit setup could not start. | `run_all` skips Starting/Running, attempts every other instance and returns the first error without rolling back peers. Tests cover launch failure, child failure isolation, and skipping an active instance. Workspace: 80 tests passed; formatting, strict Clippy and `git diff --check` pass. Fresh review approved. |
| R4.4 | CLI tests initially returned detect-usage code 2 because `run-project` was absent; the compiled helper also rejected the `npm.exe run dev` alias. Manual testing then showed `.cmd` launchers fell back to `C:\Windows` because `canonicalize()` supplied a `\\?\` working directory. | Added a minimal Windows direct-Detector/ProcessBackend `run-project`, prefixed output and duplicate-name paths, and nonzero failure results without stopping peers. It now preserves normal absolute paths and absolutizes relative roots without canonicalizing. Five CLI integration tests cover `.cmd` cwd with spaces, duplicate labels/output, launch and child failure isolation, and no drafts; the helper alias test passes. Workspace: 86 tests passed; formatting, strict Clippy and `git diff --check` pass. Fresh implementation and bug-fix reviews approved. |

R4 is complete. The R3 note's `run-project` deferral refers to full CLI parity. R4.4 covers the approved minimal detect/start/output slice; persistence, logs, saved-project reuse and full lifecycle remain in R9.

## R5 progress: Saved logs

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R5.1 | Four focused tests failed against the stub: no nested directory/file, unsafe IDs did not create encoded components, project IDs did not distinguish paths, and rapid reopen could not preserve the existing log. | Added recursive directory creation and exclusive files named with encoded project/instance IDs, UTC millisecond timestamps and collision indices. Focused tests: 4 passed; workspace tests, formatting, strict Clippy and `git diff --check` passed. Fresh review approved with no findings. |
| R5.2 | The focused append test failed because the stub wrote zero records (expected 3). | Appends UTC millisecond timestamps, stream tags and UTF-8 line text in order, with LF; borrowed lines remain unchanged. Focused test, workspace tests, formatting, strict Clippy and `git diff --check` passed. Fresh review approved with no findings. |
| R5.3 | Seven focused tests ran: five passed; the two cap tests failed because output exceeded 20,000,000 bytes and an oversized first line was saved instead of the marker. | Added byte-based cap accounting, one `[log truncated]\n` marker, and successful no-op appends thereafter. UTF-8 boundary test confirms byte accounting. Maintainer confirmed preserving legacy marker reservation; focused tests: 8 passed. Workspace tests, formatting, strict Clippy and `git diff --check` passed. Reviewer approved with no new findings. |
| R5.4 | Two focused tests failed as expected: configured URL secret appeared in live output; marker-collision secret appeared in live output. | Session opens a fresh per-run log, tracks its latest path, and redacts environment override values before saving, classification and live emission. Repeated, overlapping, contained and marker-collision cases covered. All 12 session tests and full workspace tests passed; formatting, strict Clippy and `git diff --check` passed. Fresh review approved with no findings. |

R5 is complete. The 20,000,000-byte cap reserves space for one marker on each append, matching the existing C++ behavior and test. Maintainer confirmed this boundary interpretation during review.

## R6 progress: Windows process-tree stop

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R6.1 | Job assignment moved to R3.1; see its Red evidence above. | Re-ran the live Job membership and suspended-child assignment failure checks. Both passed. R6.4 confirms a sibling job survives a targeted stop. |
| R6.2 | The console-less GUI-host regression failed against force-only stop: `console-less GUI host Ctrl+Break was not acknowledged`. The attached-host fallback regression passed. | Added targeted Ctrl+Break with serialized, verified console attachment, handle restoration, and owned-job fallback. Graceful cooperative stop and attached-console isolation tests pass; the graceful test passed 15 consecutive runs. Full workspace tests, formatting, strict Clippy, and `git diff --check` passed. Reviewer requested that query errors not shorten grace; the loop now waits through the 500 ms deadline before fallback. Re-review approved. Rust evidence and the selected grace period are recorded in draft [ADR-011](../adr/011-windows-graceful-stop.md). |
| R6.3 | Against the pre-R6 force-only baseline, the root-first regression failed because the descendant was already exited (`WAIT_OBJECT_0`) instead of remaining alive until release (`WAIT_TIMEOUT`); immediate job termination bypassed graceful tree cleanup. | The new test proves the root exits before its descendant, `stop` remains pending until the descendant is released, and both exit with preserved details without forced termination. It passed 15 focused runs total; all 13 Windows process tests and 23 helper tests passed. Full workspace tests, formatting, strict Clippy, and `git diff --check` passed. Reviewer approved after replacing an unbounded worker join with a timed channel wait and cleanup. The 500 ms whole-job implementation landed with R6.2; R6.3 added regression coverage only. |
| R6.4 | The pre-R6 backend failed the timing regression with `stop returned before grace: 1.7718ms`. | The stubborn helper acknowledges Ctrl+Break, survives grace, exits by forced stop, and drains output while a sibling job remains live. Re-review approved after coordinating console tests, bounding the stop waits, retaining process handles for verification and cleanup, and giving the regression its own private-console helper mode. Workspace, formatting, strict Clippy, and diff checks passed. |
| R6.5 | Stop-all/destruction moved to R3.2; see its Red evidence above. | Re-ran the stop-all first-error and unlocked-registry checks and the token-drop termination/drain regression. All passed. |
| R6.6 | Repeating a successful stop returned `InvalidRunToken`. A second regression observed one termination call from `stop_all` for an already-stopped run (expected zero). | Successful stops retain token identity and skip repeat termination, including through `stop_all`. Foreign-token rejection and natural-exit reporting still pass. Review approved after `stop_all` skipped completed entries. Workspace: 105 passed; formatting, strict Clippy, and diff checks passed. |
| R6 exit-order follow-up | With no inherited pipe writers, the root-first regression failed: `terminal event must wait for the entire job`. A wrong-kind job handle also left the completion worker running past the two-second test deadline. | The completion worker now waits for the job to empty before sending `Exited`. Persistent job-query failures trigger an owned-job cleanup attempt and suppress unverified exit events; explicit stops surface the error. Re-review approved. Workspace: 106 passed, none ignored; formatting, strict Clippy, locked offline release build and diff checks passed. |
| R6.7 | Manual check; no Red test required. | Agent smoke check: a dependency-free `npm run dev` server responded over HTTP and the same loopback port could be rebound after stop (`code=1`, `forced=true`, `RequestedStop`). Maintainer confirmation is pending. |

R6 automated work is complete and reviewed. Phase closure remains pending the maintainer's R6.7 check.
