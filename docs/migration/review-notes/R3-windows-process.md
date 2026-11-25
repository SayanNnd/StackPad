# Phase R3: Windows process start and streaming

## What changed
R3.1–R3.3 added a Windows-only backend factory, process-tree-safe launch, separate output readers, and exit/forced-stop reporting.
R3.2 also moved stop-all and backend-destruction cleanup forward from R6.5; R3.3 moved already-exited cause preservation forward from R6.6.
R3.4 added Windows `.cmd` resolution and argument quoting; R3.5 added CLI `run` output and status parity.
Graceful stop and `run-project` remain later work; detection is unchanged.

## Why it is built this way
The approved API proposal adds only `process::make_windows_backend() -> Box<dyn ProcessBackend>`, available on Windows. The concrete backend and Win32 details stay private, so clients share construction without depending on implementation types. `windows-sys` 0.61.2 with six approved features supplies the required Win32 calls without another abstraction.

Creation is suspended until the process is assigned to a kill-on-close Job Object, then resumed; this closes the window where a child could escape tree ownership. Assignment failure terminates and waits for the child. Separate reader threads keep stdout and stderr independent. Cleanup snapshots runs under the registry lock, then terminates and joins outside it, attempts every run, and returns the first error. These choices avoid orphaned children, blocked callbacks, and holding a shared lock during waits. A public concrete backend, cross-platform factory, or eager fallible factory would broaden the contract without need.

`cmd.exe` handles Windows `.cmd` launchers and spaced arguments. Resolution uses the effective child `PATH`, including empty-entry current-directory behavior; quoting and control-character validation are kept at this boundary. A temporary runtime `.cmd` shim exercises the CLI without committing a script or requiring npm. Graceful-stop behavior stays in R6 rather than being claimed prematurely.

## Tests by task: what they prove, and what they do NOT prove
- **R3.1:** Windows tests cover public factory construction, cwd, inherited/overridden Unicode environment, redirected pipes, Job assignment and rejection of foreign tokens. Assignment failure verifies child termination and wait. They do not cover every Win32 failure path or prove a real project's port is released.
- **R3.2:** Tests cover separate streams, LF/CRLF, final partial lines, active-token drop cleanup, and stop-all/destruction continuing after an error. They do not prove graceful termination or every reader scheduling interleaving.
- **R3.3:** Tests cover natural exit code/cause, forced tree-stop reporting, and preservation of an already-exited cause. Double-stop safety remains R6.6; graceful stop is not tested here.
- **R3.4:** Tests cover PATH and explicit `.cmd` resolution, effective child PATH including empty entries, quoting with spaces, flags, and shell metacharacter/control validation including parentheses. `.bat` is unsupported. Tests do not prove arbitrary production npm/yarn launchers or shell behavior for rejected metacharacters.
- **R3.5:** CLI tests cover labels, CRLF, stream routing, argument boundaries, full Windows child exit code (257), launch-error status 1, and usage status 2. `run-project` is deferred to R9; detect behavior is unchanged.
- **Final verification:** `cargo test --workspace` passed (71 tests); `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `git diff --check` passed.

## Red evidence by task
- **R3.1:** Factory and `windows-sys` were missing; foreign-token test returned `Ok`; assignment-failure coverage initially lacked a test seam. The environment-helper mismatch was a corrected test input (`preserved-value`), not a production defect.
- **R3.2:** The output channel closed before all six expected lines arrived.
- **R3.3:** Natural completion emitted no `Exited` event.
- **R3.4:** Bare and explicit npm launches returned `NotFound`; PATH lookup did not find the cwd entry; parentheses were accepted.
- **R3.5:** `run` returned unsupported status 2; Windows child code 257 was truncated to 255; output used LF instead of required CRLF.

## Reviewer findings and how each was resolved
Fresh review and re-review approved every task. Findings resolved: assignment-failure orphan prevention and explicit Unicode handling; active-token drop cleanup through a strong `Arc`; stop/stop-all lock discipline and continuing across all runs; already-exited cause preservation; empty-PATH-entry behavior, defensive `.bat` handling, and parentheses validation; and CLI CRLF output. No findings remain open.

## Manual check
N/A for this CLI phase. The R6.7 maintainer manual check of a real project and port release remains outstanding; R6 also covers graceful-stop and adversarial checks.

## Things to look at first (max 3)
1. `crates/stackpad-core/src/process/windows.rs`
2. `crates/stackpad-cli/src/main.rs`
3. `crates/stackpad-core/tests/windows_process.rs`

## Open questions
R6 must complete graceful-stop selection, bounded wait and fallback, double-stop/adversarial coverage, and the maintainer's real-project port-free check before process-stop parity or cutover is claimed.
