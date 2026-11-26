# Phase R7: Project store and encrypted vault

## What changed
R7.3 implements schema-1 metadata parsing/writing, locked summaries, and validated mutations.
R7.4 adds vault unlock, authenticated environment reads, and best-effort wiping of owned plaintext/key buffers.
R7.5 adds encrypted writes, CRUD, recovery backups, and read/write size and structure limits.
R7.6 verifies independent per-instance settings and Windows atomic replacement failure/retry behavior.

## Why it is built this way
The Rust store preserves the approved schema-1 and crypto contract, including opaque ciphertext during metadata edits. Mutations write encrypted data to a same-directory temporary file before replacement, rather than truncating the original. Recovery is limited to structural load failures; authentication failures do not repair or back up the source.

## Tests by task (what they prove and do NOT prove)
- **R7.3:** Schema tests cover metadata round trips, locked summaries, enum/timestamp mapping, malformed envelopes, limits, and no-rewrite failures. They do not prove interoperability with every historical app-data file.
- **R7.4:** Synthetic fixed vectors test C++-to-Rust and Rust-to-C++ crypto/schema compatibility, wrong-passphrase handling, and authenticated reads. The reverse vector is test-only via `STACKPAD_R7_VECTOR_OUTPUT`; it is not a production store-write smoke test.
- **R7.5:** Store tests cover CRUD, metadata ciphertext preservation, corruption/unsupported-version backups, wrong-passphrase no-rewrite, and input/output limits. They do not prove durability under power loss or safe simultaneous writers across binaries.
- **R7.6:** Tests cover two independently encrypted instance settings in one folder, readonly Windows replacement failure preserving exact original bytes and leaving no temp, successful retry, and restored original permissions. They passed against existing R7.5 logic; no meaningful Red failure or production change resulted.
- **Final verification:** 138 workspace tests passed. Formatting, strict Clippy, `git diff --check`, and the locked Rust 1.90 check for all workspace targets passed.

## Red evidence by task
- **R7.3:** Initial round-trip tests failed: listing returned zero projects and metadata add returned `VaultLocked`. Follow-up Reds exposed incorrect stack serialization, null-vault acceptance, extra ciphertext fields, timestamp handling, and backup/size-limit gaps; each was corrected and reviewed.
- **R7.4:** Fixed-vector unlock and wrong-passphrase tests failed against the stub. Follow-up Reds exposed salt/null-vault replacement and partial-read plaintext cleanup gaps; both compatibility directions passed after resolution.
- **R7.5:** All four initial focused tests failed against the stub. Subsequent Reds exposed missing recovery classification, salt/duplicate-ID validation, and write-side count/ciphertext limits. Final focused suite passed.
- **R7.6:** No meaningful Red/production change: tests pass on R7.5 implementation. They verify failure preservation and retry behavior, not a newly introduced behavior.

## Reviewer findings/resolutions
Reviews required stricter envelope validation, checked timestamp conversion, correct null-vault and salt replacement rejection, wiping previously accumulated plaintext after partial read failure, valid backup classification and byte preservation, fixed-vault enforcement, duplicate-ID rejection, and write-side limits. These were addressed and re-reviewed. R7.6 replacement tests confirmed exact-source preservation, temp cleanup, retry, and permission restoration without requiring production changes.

## Manual check
Synthetic C++ and Rust vector tools verified both directions. The reverse direction uses only the test-only `STACKPAD_R7_VECTOR_OUTPUT` path, not the production store writer. The temporary reader path is intentionally omitted; no machine-specific paths or plaintext test values are recorded.

## Things to look at first (max 3)
1. `crates/stackpad-core/src/store.rs`
2. `crates/stackpad-core/tests/store_vault_vectors.rs`
3. `crates/stackpad-core/tests/store_r75.rs`

## Open questions
R6.7 maintainer real-project stop/port check remains pending for the R9.5 checkpoint. R8 requires its own maintainer approval and is not covered by R7.
