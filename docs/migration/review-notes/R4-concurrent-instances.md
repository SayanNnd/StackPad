# Phase R4: Concurrent instances

## What changed
R4.1–R4.3 added independent per-instance session start, status, event, stop, and run-all behavior.
R4.4 added the Windows `run-project` CLI path using the detector and process backend directly.
Duplicate project names are labeled with relative paths; launch, child-exit, and output failures return nonzero without stopping peers.
Saved projects, logs, graceful stop, and the full CLI lifecycle remain later work.

## Why it is built this way
Each instance keeps its own start and event state, so a failed launch does not prevent other instances from starting or running. Stop releases the instance handle before joining its drain thread, avoiding a blocked drain when stop reports an error. A checked transition matrix rejects invalid state changes while preserving error details; terminal instances are reaped and reset before restart.

`run_all` skips instances already Starting or Running, attempts every other instance, and returns the first error after making those attempts. The R4.4 command composes detection with the process backend directly rather than adding persistence or log storage before their planned phase. Duplicate names need relative paths in output to distinguish concurrent projects.

## Tests by task: what they prove, and what they do NOT prove
- **R4.1:** Tests cover concurrent per-instance starts, events and status, launch-failure isolation, asynchronous status updates, and handle release before drain join when stop errors. They do not prove every thread scheduling interleaving or graceful process termination.
- **R4.2:** Tests cover every current/next state pair, including five exit cases, rejected-transition detail preservation, terminal restart reaping/reset, and idle/terminal stop as a no-op. They do not establish that the state model covers future states or prove backend process behavior. The transition-matrix unit tests were added after the initial Green, so that direct matrix addition has no separate Red run.
- **R4.3:** Three tests cover launch failure alongside a running peer, skipping active instances, and isolating a child exit. They do not prove behavior for every possible mixture of instance states.
- **R4.4:** Five Windows CLI tests cover no detected runnable drafts, duplicate-name labels and concurrent output, launch failure while a peer continues, child failure while a held peer completes, and the project working directory through an actual temporary `npm.cmd` with a spaced temp path. The launcher test uses the compiled `testhelper`; no real npm installation, network, scripts, or fixed ports are required. These tests do not verify a real Node/npm installation or the full CLI lifecycle, persistence, and logs.
- **Final verification:** After the cwd fix, `cargo test --workspace` passed (86 tests); `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `git diff --check` passed. Git reported only its LF-to-CRLF warning.

## Red evidence by task
- **R4.1:** Focused start tests initially returned `Unsupported`; later async status stayed `Running`, failed start stayed `Starting`, and drop timed out when stop returned an error.
- **R4.2:** Focused stop/restart tests initially returned `Unsupported`. The transition-matrix tests were added after Green and have no separate Red evidence.
- **R4.3:** `run_all` initially returned `Unsupported`; after partial implementation, status remained `Idle`.
- **R4.4:** The CLI initially returned detect usage code 2. The helper's npm alias rejected its arguments with code 2. The added cwd test first failed with `UNC paths are not supported. Defaulting to Windows directory.` and helper output `unexpected package working directory` (code 1). `Path::canonicalize()` had returned a `\\?\` path for the root; preserving absolute input and joining `current_dir` for relative input fixed it without canonicalization.

## Reviewer findings and how each was resolved
R4.1 review found async status updates and launch-failure status were incorrect, peers were not isolated, and stop-error handling joined the drain thread before releasing the instance handle. All were fixed; fresh final review approved. R4.2 review requested direct coverage of the full transition matrix; the maintainer approved test-only unit tests in `crates/stackpad-core/src/model.rs`, and fresh re-review approved. R4.3 review approved. Fresh R4.4 review approved with no findings; the post-phase cwd bug fix also passed fresh review. No findings remain open.

## Manual check
The new automated Windows test exercises a temporary `npm.cmd` and compiled helper with a spaced temp path. The user's real npm project was not rerun after the fix; real application/npm behavior remains unverified.

## Things to look at first (max 3)
1. `crates/stackpad-core/src/session.rs`
2. `crates/stackpad-core/src/model.rs`
3. `crates/stackpad-cli/src/main.rs`

## Open questions
R9 must complete the full CLI lifecycle, persistence, and log behavior. R6 still owns graceful process stop. The user's real npm project has not been rerun after the cwd fix.
