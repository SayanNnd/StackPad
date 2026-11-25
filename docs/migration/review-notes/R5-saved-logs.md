# Phase R5: Saved logs

## What changed
R5.1 creates collision-safe per-run log files under encoded project and instance IDs.
R5.2 appends ordered UTC-millisecond, stream-tagged UTF-8 records without changing borrowed input.
R5.3 enforces the byte cap and writes one truncation marker; later appends are no-ops.
R5.4 connects logs to sessions and redacts environment override values before saving, classification, and live emission.

## Why it is built this way
Exclusive file creation with timestamps and collision indices preserves prior runs and distinguishes instances. Byte-based accounting matches the legacy cap behavior. Session-level redaction ensures the same sanitized output is used by logs, classification, and live events.

## Tests by task (what they prove and do NOT prove)
- **R5.1:** Four path/name tests cover directory creation, encoded unsafe IDs, project distinction, and preservation on reopen. They do not prove collision behavior under every filesystem or clock condition.
- **R5.2:** Append tests cover timestamped stream records, UTF-8, order, and borrowed-input preservation. They do not prove behavior under real disk failures.
- **R5.3:** Eight focused tests cover exact byte-cap behavior, oversized input, single marker, no-op later appends, and UTF-8 boundaries. They do not test every filesystem write failure.
- **R5.4:** Twelve concurrent-session tests cover per-run paths and redaction, including repeated, overlapping, contained, and marker-collision cases. They do not implement URL scanning, which remains R8.
- **Final verification:** Focused tests and full workspace tests passed; `cargo fmt --all -- --check`, strict Clippy, and `git diff --check` passed. Fake process backends are used; tests do not validate real Win32 process output.

## Red evidence by task
- **R5.1:** Four failures: directory/file absent; unsafe encoded-ID path absent; same instance ID under two projects produced the same basename; existing-log preservation failed against the stub.
- **R5.2:** Append stub persisted zero records (expected three).
- **R5.3:** Five of seven focused tests passed; cap tests failed at 20,000,036 bytes versus 20,000,000, and an oversized first line was saved instead of the marker.
- **R5.4:** Two failures: configured URL-like override and `[REDACTED]` override leaked into live output.

## Reviewer findings/resolutions
R5.1, R5.2, and R5.4 reviews approved with no findings. R5.3 initial review asked about the exact cap boundary and UTF-8 handling. The maintainer confirmed preserving legacy C++ behavior: reserve marker bytes on each append, data boundary is cap minus marker, and marker fills the cap. UTF-8 boundary coverage was added; re-review approved with no new findings.

## Manual check
None; this is core-only work.

## Things to look at first (max 3)
1. `crates/stackpad-core/src/logstore.rs`
2. `crates/stackpad-core/src/session.rs`
3. `crates/stackpad-core/tests/concurrent_sessions.rs`

## Open questions
None.
