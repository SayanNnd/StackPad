# Phase 5: Saved logs

## What changed
Added collision-safe per-run log files, ordered timestamped stream records, a byte cap with one truncation marker, and session-level redaction before saving, classification, and live emission.

## Why it is built this way
Exclusive creation and collision indices preserve prior runs and distinguish instances. Byte-based cap accounting matches the specified behavior. One sanitized event path prevents secret leakage across outputs.

## Tests by task: what they prove, and what they do NOT prove
- Tests cover paths, encoded IDs, project distinction, preservation on reopen, record ordering, UTF-8, cap boundaries, and redaction collisions.
- Tests use fake process backends and do not establish real disk-failure behavior or Win32 output.
- Final verification: focused and workspace tests, formatting, strict Clippy, and diff checks passed.

## Red evidence by task
- Initial path tests found absent files, unsafe IDs, colliding project paths, and failed reopen preservation.
- Append stub wrote zero of three expected records.
- Cap tests exceeded 20,000,000 bytes and saved an oversized first line rather than the marker.
- Two secret values appeared in live output.

## Reviewer findings and how each was resolved
Maintainer confirmed reserving marker bytes on each append, with marker filling the cap. Added UTF-8 boundary coverage; review approved. Other task reviews approved without findings.

## Manual check
Not applicable; core-only work.

## Things to look at first
1. `crates/stackpad-core/src/logstore.rs`
2. `crates/stackpad-core/src/session.rs`
3. `crates/stackpad-core/tests/concurrent_sessions.rs`

## Open questions
None recorded.
