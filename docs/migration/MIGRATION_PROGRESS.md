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
| R6.7 | Manual check; no Red test required. | Agent smoke check: a dependency-free `npm run dev` server responded over HTTP and the same loopback port could be rebound after stop (`code=1`, `forced=true`, `RequestedStop`). The maintainer deferred their real-project check and authorized starting R7. |

R6 automated work is complete and reviewed. At R9.5, after the R9.4 CLI lifecycle is verified, notify the maintainer to run a real multi-instance project and confirm that each instance's port is free after stopping all. R6.7 remains unverified by the maintainer.

## R7 progress: Project store and encrypted vault

R7.1 drafted the [store/vault contract](proposals/R7-store-vault-contract.md), exact dependency pins, and the bidirectional schema-1 compatibility gate. At R7.2 the maintainer approved the existing method signatures, two backup-related error changes, and the four proposed dependency pins and features. The locked Rust 1.90 build and synthetic vectors remain implementation gates.

R7.3 Red: `cargo test -p stackpad-core --test store_schema1` passed the missing-file test and failed both round-trip tests: listing returned 0 projects instead of 1, and `add_metadata` returned `VaultLocked`.

R7.3 checkpoint: the maintainer approved correcting the synthetic fixtures to use project-level `lastRun` and the legacy stack mapping `Unknown=0, Node=1, Vite=2, Expo=3`. The corrected write test failed with Vite serialized as `1` instead of `2`. After the writer fix, workspace tests, formatting, strict Clippy, and diff checks passed. Review requested tighter envelope validation and rejection of out-of-range timestamps.

R7.3 review follow-up: the maintainer approved correcting the ciphertext-preservation fixture to use a synthetic vault and adding a separate null-vault rejection test. Verified Red: seven focused tests passed; `null_vault_with_valid_cipher_record_is_rejected_without_rewrite` failed because `list` accepted the invalid file.

R7.3 re-review follow-up Red: 10 focused tests passed and 2 failed. `ciphertext_record_with_extra_field_is_rejected_without_rewrite_or_diagnostic_leak` observed a successful metadata write on a record with an unexpected field. `fractional_timestamps_serialize_to_floor_epoch_seconds` received `InvalidProject`. The corrected synthetic size-limit fixtures pass at 32 MiB ciphertext hex and reject one decoded byte over; an oversized store read is rejected without rewriting.

R7.3 Green: environment records now require exactly `nonce` and `ciphertext`. Fractional timestamps are floored to signed epoch seconds with checked conversion. All 12 schema tests and 118 workspace tests passed; formatting, strict Clippy, and `git diff --check` passed. Final fresh review approved.

R7.4 Red: both `store_vault_vectors` tests failed against the unlock stub: the fixed synthetic fixture could not unlock, and a wrong passphrase did not produce `VaultAuthenticationFailed`. The fixture was generated using the legacy build's pinned libsodium DLL. A temporary reader linked to `legacy-cpp/build/stackpad_core.lib` opened that fixture and verified the locked indicator and both decrypted synthetic values (exit 0, no value output). Rust read support and reverse compatibility are pending.

R7.4 read-path checkpoint: Rust passed both original vector tests, and `cargo +1.90.0 check --workspace --locked` passed with the approved crypto dependencies. Review follow-up Red: changing only the stored salt, or replacing the initialized vault with a valid null vault, did not return `VaultAuthenticationFailed` from `list_unlocked`. Review also identified plaintext cleanup gaps on partial read failures. Reverse compatibility is not yet verified.

R7.4 reverse-vector checkpoint: Rust reproduced the fixed libsodium key, AAD, verifier, and ciphertext, then encrypted a second synthetic schema-1 document using distinct fixed test nonces. The temporary C++ reader opened that Rust-generated file and verified both synthetic values (exit 0). This exercises test-only encryption; production encrypted writes remain deferred until the read-path review is resolved.

R7.4 review checkpoint: both stored-vault replacement regressions pass. Failed unlocks no longer commit derived key or salt. All 123 workspace tests passed, as did formatting, strict Clippy, diff checks, and the locked Rust 1.90 build. Re-review found that a partial `list_unlocked` failure could still drop previously decrypted strings without wiping them; that cleanup remains open.

R7.4 Green: guards now wipe owned parsed strings and environments accumulated before an unsuccessful read. The final reviewer approved. All 123 workspace tests, formatting, strict Clippy, `git diff --check`, and the locked Rust 1.90 check passed. Both synthetic compatibility directions passed; R7.5 can implement production encrypted writes.

R7.5 Red: after the maintainer approved correcting the repeat-backup assertion, all four `store_r75` tests failed. Three CRUD tests received `VaultLocked` from `add` after successful unlock; the recovery test found zero backups. The corrected recovery test requires two distinct byte-for-byte backups and unchanged source after repeated invalid loads, matching the legacy read path.

R7.5 follow-up Red: three CRUD tests pass with the partial implementation, and the public-contract test compiles with the approved error shapes. Three store regressions remain red: structural corruption returned no backup path; an unlocked writer accepted a changed salt; full add accepted duplicate instance IDs.

R7.5 checkpoint: the maintainer approved the order-independent assertion for two returned backup paths. After that correction, verified focused Red: six tests passed; invalid schema-1 structure returned no backup path, a negative schema version was not classified as unsupported, and the oversized backup was truncated to 67,108,865 of 67,108,896 bytes.

R7.5 recovery Green: all three recovery corrections passed and the workspace reached 132 passing tests with clean formatting, strict Clippy, diff check, and locked Rust 1.90 check. Review identified missing write-side limits. Verified follow-up Red: 9 focused tests passed and 4 failed because full add and metadata add accepted an over-limit project count, and full add and update accepted ciphertext that the reader would reject.

R7.5 final Green: writes now enforce the legacy 10,000-project limit and 32 MiB ciphertext-hex limit before saving. All 13 focused tests and 136 workspace tests passed; formatting, strict Clippy, diff check, and locked Rust 1.90 check passed. Reviewer approved.

R7.6 Green: two instances in one folder retain independent settings and encrypted overrides after reopen. A blocked Windows replacement preserves original bytes, removes the temporary file, and succeeds on retry after restoring permissions. Both tests passed against the existing R7.5 implementation, so there is no behavioral Red or production change for this task. Review approved.

R7 is complete. Final verification: 138 workspace tests passed, plus formatting, strict Clippy, `git diff --check`, and a locked Rust 1.90 check for all workspace targets. See the [R7 phase review note](review-notes/R7-project-store-vault.md). R8 requires separate approval.

Rust 1.90.0 baseline: `cargo +1.90.0 check --workspace --locked` passed before adding the crypto dependencies.

## R8 progress: URL scanning and line classification

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R8.1 | All four captured-log tests failed against the stub: Vite, Next.js, Expo, and Node produced no selection. | All four tests pass after R8.4 using unchanged shared fixtures. |
| R8.2 | Four of six local URL tests failed: valid HTTP, nested path, ANSI CSI, and HTTPS with trailing punctuation. A direct C++ probe confirmed that `éhttp://localhost:3000/` is accepted; the maintainer approved correcting that test expectation. | Six focused tests pass. Workspace: 147 passed, with only the captured Expo test still failing before R8.4. Fresh review approved. |
| R8.3 | Three of twelve focused tests failed: Local did not replace Network on the same line, an unlabeled URL did not upgrade Network, and the scanner did not initialize the manual browser URL. | Twelve focused tests pass. Workspace: 153 passed, with only captured Expo still failing. Re-review approved after strengthening the equal-priority and label-reset assertions. |
| R8.4 | Four Expo behavior tests and the captured Expo test failed because Expo selections were missing. | Seventeen scanner behavior tests and all four captured logs pass. Workspace: 159 passed. Review approved; the same-line test also verifies both returned URL fields. |
| R8.5 | Three of five classifier tests failed against the stub: recognized tokens, ASCII boundaries, and real errors following benign summaries. | Five focused tests pass. Workspace: 164 passed. A direct C++/Rust comparison matched URL selections, change notifications, and classifier decisions on 4,634 synthetic probe lines. Fresh review approved. |
| R8.6 | The new two-instance Session test failed against a clean pre-R8 archive: the emitting instance's `error_looking` was `false`, expected `true`. | Both log events retain their instance IDs and expected classification. Both runs remain `Running`. The existing Session path uses the R8.5 classifier, so no additional production change was needed. Fresh review approved. |

R8 is complete. Final verification: 165 workspace tests passed, none failed or ignored; formatting, strict Clippy, `git diff --check`, and a locked Rust 1.90 check for all workspace targets passed. The 18 focused legacy CTests also passed. See the [R8 phase review note](review-notes/R8-url-scanning-and-classification.md). Session URL events remain in R9.1; R9 requires separate approval.

## R9 progress: Session and CLI acceptance harness

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R9.1 | Focused Session suite: 13 passed, 2 failed. `stop_all` returned `Unsupported`, and the URL event receiver timed out. | Stop-all and restart manage the session's own instances. Each run scans redacted output for URLs. A characterization test confirms a log-open warning does not block launch or live output. Focused suite: 16 passed; workspace: 168 passed. Formatting, strict Clippy and diff checks passed. Fresh review approved. |
| R9.2 | Focused Session suite: 17 passed, 3 failed. Launch flags stayed stale, `run_all` allowed an instance with locked overrides, and `add_instance` returned `Unsupported`. Review follow-up failed on the baseline because corrupt store data still allowed startup. | Persisted edits apply on next start, locked overrides block only affected instances, and a failed store read prevents launch. Workspace: 173 passed; formatting, strict Clippy and diff checks passed. Re-review approved after adding the corrupt-store regression. |
| R9.3 | Session test failed with `active instance metrics not sampled`; Windows test failed with `first metrics sample: MetricsUnavailable`. The review regression also returned `MetricsUnavailable` with 70 ready children. | Session samples active runs on an interval. Windows reports whole-job CPU and working-set memory, retries larger PID lists, and rejects incomplete samples on unexpected query failures. Workspace: 176 passed, none ignored; formatting, strict Clippy and diff checks passed. Re-review approved. |
| R9.4 | Five existing CLI tests passed; two new tests failed because `projects.json` was missing and Ctrl+C did not stop the CLI before the deadline. The review regression forwarded only 969 of 10,000 stdout lines. | `run-project` saves fresh metadata atomically, reuses saved projects, streams labeled output, writes instance logs, and drains events through completion or Ctrl+C. The Ctrl+C test verifies exit code 130 and owned processes exiting. Workspace: 179 passed, none ignored; formatting, strict Clippy, diff checks, and locked Rust 1.90 all-target check passed. Re-review approved. |
| R9.5 | Maintainer manual check. | Maintainer confirmed completion after being asked to run 3–5 real projects, including a multi-instance Ctrl+C stop and port-release check for deferred R6.7. Project names, port numbers, and individual results were not supplied. Maintainer approved starting R10. |

## R10 progress: Tauri shell and Projects screen

R10.1: [App contracts](proposals/R10-app-contracts.md) proposed after scope confirmation. Figma is the visual reference and Qt is the behavior baseline. Verification uses Rust app tests and manual Windows/WebView2 checks.

R10.2: Maintainer approved the app contracts and listed dependency pins. Locked Windows/Rust 1.90 and WebView2 verification remains part of R10.3.

R10.3 Red: `cargo test -p stackpad-app --test desktop_window` compiled and ran, then failed with `StackPad desktop entry point exited (exit code: 0) before opening its main window`.

R10.3 Green: Tauri opens the native `StackPad` window, the app depends on `stackpad-core`, and core remains independent of Tauri. The launch test now uses portable isolated app data and cleans up its process and directory. Re-review approved after those fixes, a restrictive CSP, and removal of the startup `expect`. Workspace: 180 passed; formatting, strict Clippy, locked Rust 1.90 all-target check, and diff check passed. Tauri dev launched and the no-bundle release build passed.

R10.4: Manual Red: the scaffold had a plain heading and no shared theme or controls. Added the Figma-based dark theme and reusable fixed-size controls. Re-review approved after removing premature runtime totals, improving disabled-control contrast, and removing the CSS width floor. Workspace: 180 passed; formatting, strict Clippy, and diff checks passed. Browser inspection of the empty surface at 929 px confirmed themed controls at their expected widths and no horizontal overflow. Full Windows/WebView2 visual comparison remains R10.7.

R10.5: Manual Red: no Projects sidebar, search, Ctrl+K handling, or status bar. Added the shell and Vite/TypeScript entry. `npm run tauri:dev` and `npm run tauri:build` from `app/` run the full desktop UI; direct Cargo builds use a setup page so workspace checks can run without Vite output. Re-review approved after removing simulated chrome and verifying the search layout fits at 720 px. Browser check verified Ctrl+K focuses and selects text. Workspace: 180 passed; formatting, strict Clippy, and diff checks passed.

R10.6 metadata slice: Red was an unresolved `stackpad_app` import; review regressions then failed to compile because the row status and error message were missing. The maintainer approved correcting the synthetic `add_metadata` fixture to omit environment overrides. Green: saved rows, signed timestamps, safe error messages, and deleting saved entries without touching project files. The visible product name is StackPad per `PLAN.md`. Re-review approved; workspace: 185 passed, formatting, strict Clippy, and diff checks passed. One earlier CLI run had a Windows interrupt exit; the focused retry and subsequent full suite passed.

R10.6 runtime slice: Red was missing Run/Stop controller APIs; follow-up tests observed `Running` during a blocked Stop and zero CPU despite a `12.5` sample. Green: independent project sessions, locked-override handling, live metrics, and joined shutdown with retry on failure. Review follow-ups prevent stale events from overwriting state, reconcile disconnected workers, and clear pending Stop even if the worker disconnects. Maintainer approved the extra review round; re-review found no remaining issues. Workspace: 192 passed.

R10.6 UI slice: Manual Red: the shipped entry had no IPC commands, saved rows, search filtering, actions, live totals, or close handling. Green: wired the four approved commands to the Windows runtime and bound the Projects screen to snapshots and invalidation events. Re-review approved after preserving action/shutdown errors across refreshes, enforcing local event permissions, and adding Retry/Refresh for unavailable data or events. Workspace: 192 passed; frontend build, strict Clippy, formatting, locked Rust 1.90 check, and diff check passed.

R10.7: Native WebView2 captures first showed clipped project actions at 720×480 and Retry visible after a successful load. Fixed the hidden rule and aligned the populated table to the five-column Figma layout. Rebuilt and captured empty and populated states at 720×480, 1100×720, and 1440×900; actions and timestamps stayed visible, and Retry was absent. A long path was ellipsized at minimum size and a timestamp wrapped at normal size. Windows UI Automation verified instance-name search, cancelling Delete, Run/Stop with the compiled helper, and closing the app while the helper was active. Both processes exited. Ctrl+K focus and selection were checked in the frontend browser preview in R10.5; no native keystroke was sent during R10.7.

R10 is complete and reviewed. See the [R10 phase review note](review-notes/R10-tauri-shell-projects.md). R11 requires separate approval.

## R11 progress: Add project flow

The maintainer approved R11 scope and a test-only baseline fix. Parallel `store_r75` runs failed in different tests while all 15 passed serially. A scratch reproduction confirmed that callers sharing a PID and timestamp generated the same directory name. The test helper now adds a process-local counter; all 192 baseline workspace tests passed with default parallelism.

R11.1 Red: `cargo test -p stackpad-app --test add_project_draft --locked` failed with `E0432` because `detect_project` and `DraftStack` were missing.

R11.1 Green: the app exposes editable detection drafts using the core detector, preserves command arguments, and returns an empty draft for a readable folder without runnable instances. Review follow-ups removed the panic on an unknown stack and verified safe error handling when Windows denies access to package metadata. Re-review approved. All 4 focused tests and 196 workspace tests passed, with formatting, strict Clippy, and `git diff --check` passing.

R11.2 Red: native WebView2 showed the Add project button disabled and no route to a picker. Review follow-up reproduced a folder-required error incorrectly shown as a metadata-read failure in the frontend.

R11.2 Green: added the approved Rust-only dialog pin, picker and editable setup screen. Native Windows UI Automation selected the monorepo, edited and deselected a row, verified the draft survived a locked metadata file, added a custom row, and returned to Projects. Picker cancellation and both frontend error messages passed. Re-review approved; workspace: 196 passed. Formatting, strict Clippy, locked Rust 1.90 all-target check, diff check, frontend and desktop release builds passed.

R11.3 Red: the focused save tests failed to compile because `AppState::project_add` and `InstanceDraft::edited_command` were missing. The maintainer approved deselecting both rows in the no-selection test so its original assertion exercises the intended input. Review follow-ups reproduced a successful write that left the Add Project screen open, and a valid edited command with an empty argument that failed validation.

R11.3 Green: validates selected rows inline and saves only those rows as metadata. Native WebView2 verified duplicate names blocked saving, a corrected draft saved and appeared in Projects, and a failed save preserved the draft and source file. Command tests preserve quoted paths, literal quotes, empty arguments and unedited detected arguments. All 8 focused tests passed. Final re-review approved.

R11 is complete on `phase-r11-add-project`. Final verification: 204 workspace tests passed, none failed or ignored; formatting, strict Clippy, locked Rust 1.90 all-target check, diff check, and the release Tauri build passed. See the [R11 review note](review-notes/R11-add-project.md). R12 requires separate approval.

## R12 progress: Project detail and logs

The maintainer approved R12 and R12A in order, and approved the Rust-only `tauri-plugin-opener` `=2.7.3` pin for opening the selected instance's saved log. Live Figma design retrieval was rate-limited; use the local PNG exports.

R12.1 Red: `cargo test -p stackpad-app --test runtime_sessions --locked` failed with eight `E0599` errors because `AppState::instance_start` and `instance_stop` were missing. The maintainer approved correcting the aggregate count to two before stopping either instance and waiting for runtime metrics before checking values.

R12.1 Green: the app dispatches validated instance actions to the existing project worker and preserves peer runs and metrics. All ten focused tests passed and review approved. Formatting and strict Clippy passed. The first workspace run saw a store-schema test fail; its isolated retry, six parallel repetitions of the store-schema test binary, and the full workspace retry passed.

R12.2 Red: three `E0599` errors reported the missing `AppState::project_detail` method. The follow-up test timed out waiting for a detected loopback port; correcting a test-held sender allowed the successful stop path to finish.

R12.2 Green: detail navigation shows instance identity, command, state, exit code, metrics, and detected loopback ports. App-owned sessions continue across views. The port regression verifies extraction for one instance and clearing on stop. Re-review approved. Workspace tests, formatting, strict Clippy, locked Rust 1.90 all-target check, and the Tauri release build passed. Native Windows UI Automation verified Projects → Detail → Projects via the breadcrumb. Browser preview exercised detail navigation and the project action with no horizontal page overflow at 720×480, 1100×720, and 1440×900. The sidebar button did not navigate from Detail; track that with the final shell visual pass.

R12.3 Red: eleven `E0599` errors reported missing `instance_logs` and `clear_instance_logs`. The byte-limit test initially timed out while polling full buffer snapshots; it now waits on filtered markers with a bounded deadline.

R12.3 Green: per-instance scrollback retains up to 2,000 lines and 2 MiB of text from redacted session events. Logs remain available after navigation and stop. Search, errors-only filtering, and Clear passed; Clear leaves the disk log byte-for-byte unchanged. Review confirmed the existing per-instance retention scope. Workspace tests, formatting, strict Clippy, and the locked Rust 1.90 app check passed.

R12.4 Red: six `E0599` errors reported the missing `instance_log_path`; browser inspection found neither Search logs nor Open log file.

R12.4 Green: the selected-instance inspector displays timestamped output with search, errors-only, Clear, follow, and saved-log opening. The opener is Rust-only and resolves the app-owned log from validated IDs. Review approved after bounding test waits, preserving backend errors, and fixing refresh and navigation error handling. The path regression, 215 workspace tests, format, strict Clippy, locked Rust 1.90, and release build passed. Windows WebView2 verified helper output, switching instances, and saved-log availability after Clear; browser checks exercised search, Errors only, Clear, and the selected-instance IPC for Open log file.

R12.5 Red: the browser showed a failed row with the same blue focus color as a healthy row. The backend isolation characterization already passed.

R12.5 Green: only the failed row gets the failure tint, and only its selected inspector shows the failure and exit code. Browser checks confirmed switching to a healthy instance showed its own logs with no error tint. Review approved after making the current instance visually distinct and identifying it with `aria-current`. All 216 workspace tests, formatting, strict Clippy, and the frontend build passed. R12A visual alignment follows under the existing approval.

## R12A progress: Existing screen visual consistency

R12A.1 Red: the detail Start/Stop and Run all/Stop all controls resized with their label. Green: browser checks at 720×480, 1100×720, and 1440×900 measured equal instance-action widths (72 px), project-action widths (90 px), and log-action widths (112 px), with no page overflow. Frontend build and review passed.

R12A.2: Projects uses full paths, a single accessible Open button with a decorative chevron, aligned labels, and working sidebar navigation. The first browser run found two Open buttons per row; re-review confirmed the duplicate was removed. At 720×480, 1100×720, and 1440×900, populated rows retained three equally sized action slots and one Open control, and the empty state and sidebar navigation worked without page overflow.

R12A.3: The Add Project reference shows the same shell search as Projects; the browser initially measured it at 0×0. Search is now visible and `Ctrl+K` works during setup. The folder card and command column aligned to reference at 1440×900; setup/footer spacing was adjusted after measurement. Browser checks edited a detected row at all three window sizes without page overflow.

R12A.4 Red: the detail layout was double-inset (x=168 vs reference x=128), and the first workspace compile of the uptime regression produced seven `E0609` errors for missing `uptime_seconds`. The uptime test now passes: it is absent when idle, present while a peer remains active, and resets after the final instance stops.

R12A.4 Green: four live stat cards, fixed instance columns, a single stable project action, and one selected-instance Logs panel. Review approved. The first layout check found overlapping sections and clipped controls at minimum width; the revised table, panel, and toolbar passed the same measurements without overlap or clipping.

R12A.5: Captured populated Projects, empty Projects, Add Project, Detail/Logs, and stopped Detail in the browser at 720×480, 1100×720, and 1440×900. No horizontal page overflow; the footer stayed pinned. At 1440×900 the empty panel and detail stats match the PNG bounds, Add Project's first row and command column match, and the detail table and Logs panel start within two pixels of the reference. These checks do not establish pixel-identical parity: the app retains native chrome, StackPad branding, accessible button contrast, and controls required by the implemented flows.

R12A verification: 217 locked workspace tests, formatting, strict Clippy, the locked Rust 1.90 all-target check, frontend build, and Tauri release build passed. Native WebView2 verified the uptime card, live helper output, and opening the selected saved log in the default editor. See the [R12 review](review-notes/R12-project-detail-logs.md) and [R12A review](review-notes/R12A-visual-consistency.md).

R12A pre-commit cleanup: added borderless Back to Projects buttons on Add Project and Detail, full-row project opening and instance selection, larger Instances typography, and centered empty logs. Removed project row chevrons and restored the original fullscreen scaling. See the follow-up in the [R12A review note](review-notes/R12A-visual-consistency.md).
