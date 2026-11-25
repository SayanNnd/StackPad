# Phase R2: Stack detection

## What changed
R2.1–R2.6 ported fixture-based stack detection and CLI `detect` behavior.
Detection now identifies Node, Vite and Expo projects, selects package managers from lockfiles, and discovers runnable subfolders breadth-first to depth two with legacy exclusions.
Malformed or unusable project metadata does not panic. Unreadable nested project metadata omits that draft while scanning readable children; an unreadable nested directory listing skips that subtree. Unreadable roots return `DetectError::Io`.
The CLI prints detection and suggestions using the core library.

## Why it is built this way
`DetectedInstanceDraft` keeps discovery ID-free: callers assign IDs when turning runnable suggestions into saved instances. The maintainer approved this public-interface change before implementation. `serde_json` 1.0.154 was maintainer-approved for reading package metadata. Unreadable nested metadata omits only that draft and scanning continues through readable children; an unreadable nested directory listing skips its subtree. An unreadable root remains an operation-level error.

## Tests by task: what they prove, and what they do NOT prove
- **R2.1–R2.2:** Shared-fixture tests cover Node, Vite and Expo detection and draft output. They do not establish coverage of every possible project layout.
- **R2.3:** Lockfile tests cover package-manager selection, including priority when multiple lockfiles exist. They do not test package-manager installation or execution.
- **R2.4:** Discovery tests cover depth-two breadth-first traversal, ordering and excluded directories. They do not establish unbounded or deeper discovery.
- **R2.5:** Cases cover malformed/wrong-type metadata, missing or blank scripts, unreadable paths, empty folders, UTF-8 and spaced paths. They do not prove behavior for every filesystem error or malformed JSON input.
- **R2.6:** CLI tests and direct Rust-versus-legacy parity cover Vite, monorepo, Unicode path, unknown directory, invalid file and missing arguments. They do not establish parity beyond these cases.
- **Final verification:** `cargo test --workspace` 52 passed; `cargo fmt --all -- --check` passed; `cargo clippy --workspace --all-targets -- -D warnings` passed; `git diff --check` passed with only existing LF-to-CRLF warnings.

## Red evidence by task
- **R2.1:** With corrected fixture paths against the pre-implementation commit, Vite, Node and Expo draft tests failed because detection returned zero suggestions; unknown and empty cases passed.
- **R2.2:** Those same fixture assertions failed against the stub; public-contract coverage failed with `E0425` because `DetectedInstanceDraft` was missing.
- **R2.3:** `package_manager.rs` failed for the pnpm fixture and simultaneous-lock precedence because implementation always chose npm.
- **R2.4:** After correcting the assertion that had included a non-runnable root, monorepo, depth-two and BFS cases failed against the pre-implementation commit. The excluded-directory assertion already passed under root-only scanning.
- **R2.5:** After correcting a malformed test case that accidentally contained a valid Vite script, one valid core failure remained: unreadable nested metadata suppressed a readable runnable descendant.
- **R2.6:** After correcting fixture paths to normal absolute paths, all seven CLI tests failed against the empty binary: no output, and invalid/missing arguments returned 0 rather than 2.
- Initial invalid test runs were corrected and are not counted as Red evidence.

## Reviewer findings and how each was resolved
Fresh review approved R2.1/R2.2 together, then R2.3, R2.4, R2.5 and R2.6. The first review requested malformed-input tests and removal of test-only `unwrap()` calls. Clarification established malformed-input coverage belonged in R2.5 and the no-`unwrap` rule applies to production code; no source changes were needed. Later task reviews approved with no outstanding findings.

## Manual check
N/A.

## Things to look at first (max 3)
1. `crates/stackpad-core/src/detect.rs`
2. `crates/stackpad-cli/src/main.rs`
3. `docs/migration/MIGRATION_PROGRESS.md`

## Open questions
No R2 questions recorded. Broader real-project detection coverage remains outside the tested fixture and parity cases.
