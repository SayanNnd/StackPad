# Phase 8: URL scanning and line classification

## What changed
Added captured-log URL selection, local HTTP parsing, manual selection, Expo URL scanning, and error-line classification.
Verified per-instance event attribution and classification without changing session run state. Session URL wiring followed in Phase 9.

## Why it is built this way
Scanner and classifier preserve existing module boundaries. The attribution test exercises the fake session path without introducing lifecycle changes ahead of the session integration phase.

## Tests by task: what they prove, and what they do NOT prove
- Unchanged Vite, Next.js, Expo, and Node logs select expected URLs; not every framework output.
- URL tests cover HTTP(S), nested paths, ANSI escapes, punctuation, Local-over-Network priority, and manual initialization; not arbitrary malformed input or UI integration.
- Expo tests cover both result slots and captured logs, not every CLI version.
- Classifier tests and 4,634 synthetic comparisons cover recognized tokens, boundaries, benign summaries, and real errors; not all log text.
- Session test verifies IDs/classification and unchanged run state, not URL wiring.
- Final verification: 165 workspace tests, 18 focused tests, formatting, strict Clippy, diff checks, and locked Rust 1.90 all-target check passed.

## Red evidence by task
- Four captured-log tests had no selection.
- Four URL tests failed for HTTP, nested path, ANSI, and punctuation. The UTF-8 expectation was corrected with maintainer approval after direct behavior confirmation.
- Three selection/manual tests failed; four Expo tests lacked selections.
- Classifier missed recognized tokens, ASCII boundaries, and errors after benign summaries.
- Session event had `error_looking=false` instead of true.

## Reviewer findings and how each was resolved
Added equal-priority and same-line reset assertions, both returned URL slots, and corrected the authorized UTF-8 expectation. Fresh reviews approved; URL wiring remained for Phase 9.

## Manual check
No UI work. Synthetic comparison and a clean-baseline negative control were run.

## Things to look at first
1. `crates/stackpad-core/src/urlscan.rs`
2. `crates/stackpad-core/src/classify.rs`
3. `crates/stackpad-core/tests/`

## Open questions
Session URL wiring was completed in Phase 9.
