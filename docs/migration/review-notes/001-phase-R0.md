# Phase R0: Migration cutover scaffold

## What changed
Moved the existing C++ project under `legacy-cpp/`, preserving root fixtures, ADRs, and project/configuration documents. Added a Rust workspace with four placeholder members, a core smoke test, migration progress/mapping documents, and migration boundary markers in `AGENTS.md`.

## Why it is built this way
R0 establishes the repository layout and validation path without claiming feature migration. The C++ tree remains a reference through R12A; Phase 13 onward is future Rust work after approved cutover. Placeholder crates keep the workspace structure explicit without adding dependency behavior or parity.

## Tests by task: what they prove, and what they do NOT prove
- **R0.1:** Relocation acceptance script checks expected legacy and Cargo paths. The pre-move fresh CMake configure failed before build/tests: libsodium's expected SHA256 `e5c4112f60cf993d1dab5216e5bed5e20dc1e561041be98c57a260d6e67521d1` differed from archive SHA256 `db8ba71746f1e68d41dc314d9a435640527ad42ac681adca18a02477c1a402f9`. The official `.minisig` verified against libsodium's documented public key before `URL_HASH` was updated. The nlohmann/json v3.12.0 archive was manually supplied after GitHub TLS resets and verified to expected SHA256 `42f6e95cad6ec532fd372391373363b62a14af6d771056dbfc86160e6dfff7aa`. No pre-move tests ran.
- **R0.2:** Relocation and scaffold checks passed after restoring the missing root `PROJECT_BRIEF.md` with tracked HEAD contents. They do not validate runtime behavior.
- **R0.3:** Fresh Qt-enabled Release build in `legacy-cpp/build` succeeded; CTest passed 132/132. The initial Debug build compiled, but six QML tests failed because the Release `qmltestrunner` could not load the Debug plugin (`Cannot mix debug and release libraries`). No old root build was reused.
- **R0.4:** The core integration smoke test passed; it verifies workspace/core test wiring, not migrated functionality.
- **R0.5:** Workspace tests, formatting, strict Clippy, and scaffold check passed. Three placeholder members had zero tests; this does not prove feature parity.
- **R0.6–R0.7:** Scaffold checks passed after adding the migration boundary markers and the progress/mapping documents. These checks validate required files/content, not Rust behavior.
- **Final validation:** Workspace tests passed (one core integration test; other members had zero tests); formatting, strict Clippy, scaffold and relocation checks passed; `git diff --check` exited 0. Git emitted only LF-to-CRLF notices for existing changed files.

## Red evidence by task
- **R0.1:** Before moves, relocation acceptance script reported expected legacy paths missing and Cargo workspace paths absent. Fresh CMake configure was blocked before build/tests by libsodium SHA256 mismatch: expected `e5c4112f60cf993d1dab5216e5bed5e20dc1e561041be98c57a260d6e67521d1`, downloaded archive `db8ba71746f1e68d41dc314d9a435640527ad42ac681adca18a02477c1a402f9`. Official `.minisig` verified against libsodium's documented key before updating `URL_HASH`. GitHub TLS resets blocked nlohmann/json v3.12.0 download; a manually supplied archive was verified to expected SHA256 `42f6e95cad6ec532fd372391373363b62a14af6d771056dbfc86160e6dfff7aa`.
- **R0.2:** Reviewer found root `PROJECT_BRIEF.md` missing. Restored exact tracked HEAD contents; relocation/scaffold checks then passed.
- **R0.3:** Initial Debug CTest had six QML failures from mixing Debug plugin and Release `qmltestrunner`; Release reconfiguration resolved them.
- **R0.4:** `cargo test -p stackpad-core` failed because root `Cargo.toml` was absent.
- **R0.5:** Scaffold check reported missing CLI/app/testhelper manifests and workspace members.
- **R0.6:** Check reported absent migration start/end markers.
- **R0.7:** Check reported absent `MIGRATION_PROGRESS.md` and `MAPPING.md`.

## Reviewer findings and resolution
R0.1–R0.3 initially received changes requested because root `PROJECT_BRIEF.md` was missing. The exact tracked HEAD contents were restored, relocation check passed, and reviewer approved on re-review. R0.4–R0.7 were approved with no findings.

## Manual check
No manual UI check recorded. Qt build and QML tests were automated in the fresh `legacy-cpp/build` directory.

## Things to look at first (max 3)
1. `docs/migration/MIGRATION_PROGRESS.md`
2. `docs/migration/MAPPING.md`
3. `AGENTS.md` migration markers

## Open questions
No open questions recorded. Rust members remain placeholders except for the core smoke test; no dependency behavior or feature parity was implemented. Cutover remains gated through R12A.
