# Phase R1: Rust foundation and core contracts

## What changed
R1.1 established the strict Cargo test, formatting, and lint loop.
R1.2 ported testhelper modes exercised by legacy core process tests.
R1.3 proposed the Rust core public API; R1.4 approved and froze its contracts.
R1.5 added compile/use coverage for the public API, without implementing feature behavior.
`MAPPING.md` was synchronized to clarify the R1.4/R1.5 boundary and R2–R9 behavior deferral.

## Why it is built this way
R1 establishes a validated Rust workspace, preserves testhelper behavior needed by later process tests, and freezes core module boundaries before implementation. Compile/use checks guard the approved API while avoiding premature behavior or dependency decisions.

## Tests by task: what they prove, and what they do NOT prove
- **R1.1:** Workspace test, formatting, and strict Clippy checks passed. These establish a clean build/validation loop, not feature behavior.
- **R1.2:** Testhelper integration tests verify the ported helper commands, including package-command behavior. They do not verify Rust core process behavior.
- **R1.3–R1.4:** Interface proposal and approval gate; no behavior tests apply.
- **R1.5:** `public_contract` compile/use test verifies public types, errors, methods, event variants, and trait bounds. It does not verify detection, process execution, logging, store/vault, scanning, classification, or session behavior; those tests are deferred to R2–R9.
- **Final verification:** Focused `public_contract` passed 1/1; `cargo test --workspace` passed 24 tests (22 testhelper, one smoke, one public-contract); `cargo fmt --all -- --check`, strict Clippy, and `git diff --check` passed.

## Red evidence by task
- **R1.1:** No distinct Red evidence recorded; the missing-workspace failure is documented under R0.4.
- **R1.2:** Three package-command tests failed before the helper port: peer `ready` markers were absent, Windows `worker.pid` was absent, and invalid arguments returned generic instead of legacy-specific stderr.
- **R1.3:** Not applicable; this task proposed interfaces rather than behavior.
- **R1.4:** Maintainer approval gate.
- **R1.5:** Initial focused Red reported `error[E0432]` for eight absent modules: `classify`, `detect`, `logstore`, `model`, `process`, `session`, `store`, and `urlscan`. Reviewer-driven Red then reported five `error[E0599]` missing `ProcessError` variants: `Launch`, `Stop`, `InvalidRunToken`, `RunEnded`, and `MetricsUnavailable`.

## Reviewer findings and resolution
The reviewer required complete ID error/`Display`/`Error` coverage, explicit Session/store return types and a typed `Session::new` binding, and the full `ProcessError` category surface. These gaps were addressed, including the five missing process variants. Final reviewer approval had no findings.

## Manual check
N/A.

## Things to look at first (max 3)
1. `docs/migration/MIGRATION_PROGRESS.md`
2. `docs/migration/proposals/R1-core-contracts.md`
3. `crates/stackpad-core/tests/public_contract.rs`

## Open questions
Rust feature behavior remains deferred to R2–R9.
