# Phase 8: URL detection and error recognition

## What changed
8.1 added genuine Vite #15929, Next.js #46497 and Expo #19689 comment excerpts, plus a locally captured Node loopback log.
8.2–8.4 extract HTTP(S) loopback URLs with explicit ports, strip ANSI CSI sequences and trailing punctuation, choose Local over unlabeled over Network, and keep `exp://` in a separate slot. Manual overrides affect only their matching slot.
8.5 flags `error`, `errors`, `ERR!`, and `Traceback` without flagging benign summaries; it leaves full text and exit state unchanged.
8.6 verifies one flagged line is attributed only to its emitting instance; both instances succeed. No Session, CLI, app, public-header or dependency changes.

## Why it is built this way
Scan real output rather than synthetic-only logs; resolve multiple URLs by label priority while keeping HTTP(S) and Expo addresses in distinct slots. Classification annotates output without rewriting it or changing process status.

## Tests by task: what they prove, and what they do NOT prove
8.1–8.5 fixture and table-driven tests cover captured samples, URL parsing and priority, scheme-specific manual overrides, Expo addresses, ANSI/punctuation, and positive/negative classifier cases. 8.6 uses the compiled helper and original callbacks to prove error counts stay instance-local while both processes succeed. Tests do not prove GUI error-preview behavior; per-instance preview expansion remains Phase 12 follow-up.

Clean Windows x64 Debug build (`/W4`): 96/96 CTest tests passed, with no warnings or skips.

## Red evidence by task
Orchestrator-verified `build-phase-8/red-ctest.txt`: 11 failures out of 88 with build-only inert implementations. For 8.1–8.2, all four fixture scans and `REQUIRE(local.has_value())` returned `false`. For 8.3–8.4, the initial Network selection, manual overrides, and Expo extraction failed. For 8.5, `isErrorLooking("0 errors; error: failed")` returned `false`. For 8.6, `CHECK(errorCounts.at("only-error") == 1)` expanded to `0 == 1`.

Five of 14 targeted regression tests failed before fixes for CSI/quotes, same-line labels, manual scheme casing, `ERR!` at end of line, and benign summaries. A later Release probe also flagged bracketed summaries and timed out on 40,000 URL tokens before the fix.

## Reviewer findings and how each was resolved
Independent reviewer approved the final diff. Findings addressed: complete CSI handling, punctuation trimming, per-candidate priority, validated numeric ports with full `std::from_chars` consumption and range checks, exact error tokens/bracketed summaries, bounded forward scanning, and preserving labels across candidate resets. Windows x64 Release and long-input probes passed, including a 1 MB URL line and 40,000 URL tokens.

## Manual check
Not applicable; no UI changes. Phase 12 follow-up: add a small per-instance error preview that expands to full logs; not implemented here.

## Things to look at first
- `core/src/urlscan.cpp`: extraction, validation and candidate priority.
- `core/src/classify.cpp`: error tokens and benign-summary exclusions.
- `core/tests/`: fixture and per-instance attribution coverage.

## Open questions
None for Phase 8.
