# Phase R8: URL scanning and line classification

## What changed
R8.1–R8.4 port captured-log URL selection, local HTTP parsing, manual selection, and Expo URL scanning to Rust.
R8.5 ports positive and negative error-line classification.
R8.6 verifies that Session log events preserve instance IDs and use the classifier without changing run state.
Session URL wiring remains R9.1, as explicitly decided by the maintainer.

## Why it is built this way
The Rust scanner and classifier reproduce legacy selection and classification behavior while keeping their existing module boundaries. R8.6 tests classification and attribution through the fake Session path; it does not add production URL wiring or lifecycle changes that belong to R9.1.

## Tests by task (what they prove and do NOT prove)
- **R8.1:** Unchanged captured Vite, Next.js, Expo, and Node logs select expected URLs. They do not cover every framework's output.
- **R8.2:** Tests cover HTTP(S), nested paths, ANSI CSI escapes, and trailing punctuation. They do not establish behavior for arbitrary malformed or non-UTF-8 input.
- **R8.3:** Tests cover Local-over-Network priority, unlabeled URL upgrades, manual selection initialization, and same-line reset/selection behavior. They do not prove UI integration.
- **R8.4:** Tests cover Expo `exp://` scanning and both returned URL slots in the same-line case, plus the captured Expo log. They do not cover every Expo CLI version.
- **R8.5:** Classifier tests cover recognized tokens, ASCII boundaries, benign summaries, and real errors. A direct C++/Rust comparison matched selection, change notifications, and classification across 4,634 synthetic lines; this is not exhaustive proof over all log text.
- **R8.6:** The two-instance fake Session test proves event IDs and classifications remain associated, and both runs remain `Running`. It does not test Session URL wiring, which remains R9.1.
- **Final verification:** 165 workspace tests passed, 0 failed, 0 ignored. The focused legacy CTest suite passed 18/18. Formatting, strict Clippy, `git diff --check`, and the locked Rust 1.90 all-target check passed.

## Red evidence by task
- **R8.1:** All four captured-log tests failed against the stub: Vite, Next.js, Expo, and Node produced no selection.
- **R8.2:** Four of six local URL tests failed against the stub: valid HTTP, nested path, ANSI CSI, and HTTPS with trailing punctuation. The UTF-8 expectation was corrected only after maintainer authorization and a direct C++ probe verified that `éhttp://localhost:3000/` is accepted.
- **R8.3:** Three of twelve tests failed: Local did not replace Network on the same line, an unlabeled URL did not upgrade Network, and manual browser selection was not initialized. Review requested actual equal-priority and same-line reset assertions; those were added before re-review approval.
- **R8.4:** Four Expo behavior tests and the captured Expo test failed because Expo selections were missing.
- **R8.5:** Three of five classifier tests failed against the stub: recognized tokens, ASCII boundaries, and real errors following benign summaries.
- **R8.6:** Against a clean pre-R8 archive, the emitting instance's `error_looking` was `false` instead of `true`. The orchestrator reproduced this negative control; current focused tests pass.

## Reviewer findings/resolutions
R8.1 and R8.2 were approved after the maintainer authorized the verified UTF-8 acceptance correction. R8.3 was approved on re-review after adding assertions for equal-priority selection and same-line reset. R8.4 review's snapshot-coverage concern was closed by asserting both returned slots. R8.5 and R8.6 were approved. The Session test remains limited to classification, IDs, and unchanged state; production Session URL wiring is deferred to R9.1.

## Manual check
No UI work was included, so no UI manual check applies. Direct C++/Rust synthetic comparison and the clean-archive negative control are recorded above.

## Things to look at first (max 3)
1. `crates/stackpad-core/src/urlscan.rs`
2. `crates/stackpad-core/src/classify.rs`
3. `crates/stackpad-core/tests/`

## Open questions
Session URL wiring and its integration evidence remain in R9.1.
