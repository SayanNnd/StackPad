# Phase 9: Session and CLI acceptance

## What changed
Completed session stop-all/restart and URL events, persisted edits and locked-vault launch rules, Windows CPU/memory sampling, and CLI save/reuse/run/log/stop lifecycle.
The maintainer confirmed the real-project check after being asked to exercise 3–5 projects, multi-instance Ctrl+C, and port release. Project names, port numbers, and individual results were not supplied.

## Why it is built this way
Session operations manage owned instances; redacted output feeds URL scanning. Store read failure blocks launch. Metrics sample whole-job state. The CLI drains output through completion or Ctrl+C while persisting fresh project metadata and instance logs.

## Tests by task: what they prove, and what they do NOT prove
- Session tests cover stop-all/restart, URL events, nonfatal log-open warnings, persisted edits, locked overrides, and corrupt-store rejection; not every store or process failure.
- Windows tests cover whole-job CPU and memory sampling, larger PID lists, and incomplete-query rejection; not every OS measurement failure.
- CLI tests cover save/reuse, labeled output, logs, Ctrl+C exit 130, and owned-process exit. A 10,000-line review regression verified complete output forwarding.
- Maintainer manual confirmation covers the requested real-project and multi-instance Ctrl+C/port-release check; no per-project details were recorded.
- Final verification: 179 workspace tests, formatting, strict Clippy, diff checks, and locked Rust 1.90 all-target check passed.

## Red evidence by task
- Session tests found unsupported stop-all and missing URL events.
- Edit/launch tests found stale flags, locked overrides allowed through run-all, missing add-instance behavior, and corrupt data not blocking startup.
- Metrics tests found no active sampling and `MetricsUnavailable` with many ready children.
- CLI tests found missing metadata persistence and Ctrl+C not stopping before deadline; review found only 969 of 10,000 lines forwarded.

## Reviewer findings and how each was resolved
Added corrupt-store coverage, active metrics sampling, PID-list retries and incomplete-sample rejection, and complete output draining. Re-review approved the CLI lifecycle and all tasks.

## Manual check
Maintainer confirmed completion of the requested real-project check, including multi-instance Ctrl+C and port release for Phase 6.7. Project names, individual outcomes, and port details were not provided; no per-project claims are made.

## Things to look at first
1. `crates/stackpad-core/src/session.rs`
2. `crates/stackpad-core/src/process/windows.rs`
3. `crates/stackpad-cli/src/main.rs`

## Open questions
No individual project details are available from the maintainer check.
