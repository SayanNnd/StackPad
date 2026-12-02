# Phase 7: Project store and encrypted vault

## What changed
Implemented schema-1 metadata parsing/writing, locked summaries, validated mutations, vault unlock and authenticated environment reads, encrypted CRUD, recovery backups, and read/write limits.
Added atomic replacement and independent per-instance settings.

## Why it is built this way
Metadata edits preserve opaque ciphertext. Mutations write to a same-directory temporary file before replacement. Recovery applies to structural load failures; authentication failures do not rewrite or back up the source. Owned plaintext/key buffers are wiped on failure paths.

## Tests by task: what they prove, and what they do NOT prove
- Schema tests cover round trips, mapping, malformed envelopes, limits, and no-rewrite failures, not every historical data file.
- Synthetic fixed vectors verify both crypto/schema directions and wrong-passphrase behavior. Reverse-vector encryption is test-only, not a production writer smoke test.
- Store tests cover CRUD, backups, no-rewrite behavior, and limits, not power loss or cross-process simultaneous writers.
- Windows replacement tests verify original-byte preservation, temporary-file cleanup, retry, and permissions.
- Final verification: 138 workspace tests; formatting, strict Clippy, diff checks, and locked Rust 1.90 all-target check passed.

## Red evidence by task
- Initial round-trip tests returned zero projects and `VaultLocked`.
- Follow-ups exposed stack mapping, null-vault acceptance, extra ciphertext fields, timestamp handling, recovery and size-limit gaps.
- Fixed-vector unlock and wrong-passphrase tests failed against the stub; further tests exposed salt/null-vault replacement and plaintext-cleanup gaps.
- CRUD tests initially failed with `VaultLocked`; later tests found missing recovery classification, validation, and write-side limits.
- Atomic replacement tests passed on existing behavior, so no behavioral Red or production change was required.

## Reviewer findings and how each was resolved
Tightened envelope validation, timestamp conversion, null-vault/salt rejection, plaintext wiping, backup classification and preservation, fixed-vault enforcement, duplicate-ID checks, and write-side limits. Reviews approved after fixes.

## Manual check
Synthetic fixed vectors passed both directions. The reverse direction used test-only output, not the production writer. No plaintext or machine-specific paths recorded.

## Things to look at first
1. `crates/stackpad-core/src/store.rs`
2. `crates/stackpad-core/tests/store_vault_vectors.rs`
3. `crates/stackpad-core/tests/store_crud.rs`

## Open questions
None recorded for this phase.
