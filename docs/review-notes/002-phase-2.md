# Phase 2: Stack detection

## What changed
Added Node, Vite, and Expo detection, lockfile-based package-manager choice, depth-two breadth-first discovery with exclusions, malformed-input handling, and CLI `detect`.
Unreadable nested metadata omits that draft while readable descendants remain discoverable; unreadable roots return `DetectError::Io`.

## Why it is built this way
Detection drafts remain ID-free so callers assign IDs when saving. The maintainer approved that API and `serde_json` 1.0.154. Nested failures stay local; root failure remains an operation error.

## Tests by task: what they prove, and what they do NOT prove
- Shared fixtures cover Node/Vite/Expo, not every project layout.
- Lockfile tests cover package selection and precedence, not package installation or execution.
- Discovery tests cover depth two, ordering, and exclusions, not deeper scans.
- Malformed, missing, blank, unreadable, empty, UTF-8, and spaced-path cases are covered, not every filesystem or JSON failure.
- CLI parity cases cover Vite, monorepo, Unicode path, unknown folder, invalid file, and missing arguments only.
- Final verification: 52 workspace tests; formatting, strict Clippy, and diff checks passed.

## Red evidence by task
- Vite, Node, and Expo tests returned zero suggestions; the draft API was absent.
- Package selection always chose npm, failing pnpm and simultaneous-lock precedence.
- Monorepo, depth-two, and BFS cases failed against root-only scanning.
- Unreadable nested metadata suppressed a readable runnable descendant.
- All seven CLI tests failed against the empty binary.

## Reviewer findings and how each was resolved
Malformed-input tests and production `unwrap()` removal were requested. Clarification placed malformed coverage in the later detection task; test-only unwraps were allowed. No source change was needed. Fresh reviews approved each task.

## Manual check
Not applicable.

## Things to look at first
1. `crates/stackpad-core/src/detect.rs`
2. `crates/stackpad-cli/src/main.rs`
3. `tests/fixtures/`

## Open questions
Broader real-project detection remains outside tested fixture and parity cases.
