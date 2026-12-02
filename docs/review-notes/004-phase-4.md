# Phase 4: Concurrent instances

## What changed
Added independent per-instance start, status, events, stop, restart, and run-all behavior.
Added Windows `run-project` detection/start/output with duplicate-name labels and peer failure isolation.

## Why it is built this way
Per-instance state contains failures. Stop releases its handle before joining the drain thread. Checked transitions preserve error details; `run_all` skips active instances and attempts all others. The CLI composes detection and process execution without premature persistence or logs.

## Tests by task: what they prove, and what they do NOT prove
- Session tests cover concurrent starts/events, status, failures, transitions, restart, and active-instance skipping; not every scheduling interleaving.
- Five Windows CLI tests cover no drafts, duplicate labels, peer isolation, child failures, and cwd through a temporary launcher with spaces; not a real package installation or full lifecycle.
- Final verification: 86 workspace tests; formatting, strict Clippy, diff checks passed.

## Red evidence by task
- Session start/stop and `run_all` initially returned `Unsupported`; later failures exposed stale status, failed-start state, and drain-thread deadlock on stop errors.
- CLI returned detect usage; helper alias rejected arguments. Cwd test exposed `\\?\` canonicalization causing Windows directory fallback.

## Reviewer findings and how each was resolved
Fixed asynchronous status, failure isolation, stop-error cleanup, transition-matrix coverage, helper arguments, and cwd handling without canonicalization. Fresh reviews approved.

## Manual check
No real project/package-manager run was recorded; automated Windows tests use a temporary launcher and compiled helper.

## Things to look at first
1. `crates/stackpad-core/src/session.rs`
2. `crates/stackpad-core/src/model.rs`
3. `crates/stackpad-cli/src/main.rs`

## Open questions
Persistence, saved logs, and the complete CLI lifecycle followed in later phases.
