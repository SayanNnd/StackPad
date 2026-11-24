# StackPad Rust migration plan

Planning only. No source moves or implementation changes are authorized by this file. Each R phase still needs its own approved request, grilling round, Red/Green/Refactor cycle, review, and phase-end note.

## Settled decisions

- Rebuild in Rust, Windows x64 first. Rust 2024, stable, MSRV 1.90. Core is a UI-free library; Linux remains later work behind the process trait.
- GUI: Tauri v2 with plain TypeScript/HTML/CSS and Vite; no React. The app depends on core, never the reverse.
- Preserve full read/write compatibility with `%APPDATA%\stackpad\projects.json` and the current encrypted vault. Rust and C++ must interoperate during coexistence.
- Core process I/O uses `std::thread` and `std::sync::mpsc`; no async runtime in core. Tauri forwards core events to the web UI.
- Keep one `tests/fixtures/` corpus at repo root. Do not edit existing fixtures without approval.
- Approved dependency candidates: `windows-sys` 0.62; `serde` + `serde_json` 1.x; evaluate `argon2`, `chacha20poly1305`, `getrandom`, and `zeroize`; Tauri v2 `tauri`, `tauri-build`, `tauri-plugin-dialog`, `tauri-plugin-opener`, plus their JS bindings and Vite/TypeScript. Exact versions, Windows API features, and lockfile resolution remain to be verified at the relevant phase. No separate metrics crate.
- These approvals permit planning/evaluation, not silently adding further dependencies. Get approval for every new crate/package before implementation. Crypto adoption is blocked on cross-language vectors.
- R-phase proposals, progress, file mapping, and review notes stay in `docs/migration/`; at cutover, promote phase notes as ordinary Rust project notes. Root `docs/adr/` remains product documentation.

## Target workspace

All paths below are planned new Rust paths unless explicitly marked existing.

```text
Cargo.toml                         workspace; edition 2024, rust-version = "1.90"
Cargo.lock
crates/stackpad-core/Cargo.toml
crates/stackpad-core/src/lib.rs
crates/stackpad-core/src/{model,detect,process,logstore,store,urlscan,classify,session}.rs
crates/stackpad-core/tests/         ported core integration tests
crates/stackpad-cli/Cargo.toml
crates/stackpad-cli/src/main.rs
app/Cargo.toml                      Tauri app crate
app/build.rs
app/src/main.rs
app/tauri.conf.json
app/ui/index.html
app/ui/src/{main.ts,theme.css}
tests/helpers/testhelper/Cargo.toml
tests/helpers/testhelper/src/main.rs
tests/fixtures/                     existing shared fixtures; stays at root
docs/adr/                           product ADRs; stays at root
docs/proposals/                     new Rust proposals after R0
docs/review-notes/                  ordinary Rust notes after cutover
docs/migration/                     migration-only plan, mapping, progress, proposals, notes
legacy-cpp/                         old C++ project and old proposals/review notes
```

### Exact R0 moves

| Existing path | R0 destination/action |
|---|---|
| `CMakeLists.txt` | `legacy-cpp/CMakeLists.txt` |
| `core/`, `cli/`, `app/`, `tests/helpers/` | Move each directory intact beneath `legacy-cpp/`. |
| `docs/proposals/`, `docs/review-notes/` | Move beneath `legacy-cpp/docs/`; new Rust migration proposals/notes go under `docs/migration/`. |
| `tests/fixtures/` | Leave at repository root; both test suites use it. |
| `docs/adr/`, `AGENTS.md`, `PLAN.md`, `PROJECT_BRIEF.md`, `README.md`, `LICENSE`, `.gitignore` | Leave at root. Only the marked migration section may be added to `AGENTS.md` before cutover. |
| Existing root `build*` directories | Leave untouched and never reuse. Configure the legacy build in a fresh `legacy-cpp/build/`; ignore that output in `.gitignore`. |

R0 updates only relocation-sensitive legacy paths: fixture roots in the moved root and core-test CMake files, plus the moved `tests/helpers/check-scaffold.ps1` root/layout checks. CMake paths local to the moved project remain local. After R0, freeze legacy source except for a narrowly necessary build-preservation fix approved by the maintainer.

## C++ to Rust module and dependency map

| Existing C++ module | Rust equivalent | Crates / implementation |
|---|---|---|
| `core/src/detect.cpp` | `stackpad_core::detect` | `std::fs` + `serde_json`; no detector framework crate. |
| `core/src/process_windows.cpp`, `process_status.cpp` | `stackpad_core::process::{ProcessBackend,windows}` | `ProcessBackend` trait; Windows `CreateProcess`, pipes, Job Objects and process APIs via `windows-sys`; isolate and comment every `unsafe` block. |
| `core/src/logstore.cpp` | `stackpad_core::logstore` | `std::fs`/`std::io`; preserve per-instance naming, timestamps, tags and cap. |
| `core/src/store.cpp` | `stackpad_core::store` | `serde`/`serde_json`; evaluate `argon2` + `chacha20poly1305` + `getrandom` + `zeroize` against the C++ vault vectors before any writes. |
| `core/src/urlscan.cpp` | `stackpad_core::urlscan` | Standard library parsing; no new URL/regex crate unless separately approved. |
| `core/src/classify.cpp` | `stackpad_core::classify` | Standard-library matching; preserve ADR-003 behavior. |
| `core/src/session.cpp` | `stackpad_core::session` | Owns sessions; standard threads/channels; no Tauri dependency. |
| `cli/main.cpp` | `stackpad-cli` crate | `std::env` argument parsing; depends on core; CLI alone prints. No CLI framework crate proposed. |
| `app/` C++ view-models and QML | Tauri app crate + `app/ui/` | Tauri v2, official dialog/opener plugins, JS bindings, Vite and TypeScript. Rust app/controller tests use `cargo test`; browser-test dependency still needs a decision at R10. |
| `tests/helpers/testhelper/` | Rust `stackpad-testhelper` binary | Standard library only; preserve tested subcommands for output, exit, child/grandchild, slow/stubborn, CPU and memory cases. |
| Catch2 / Qt Test / Qt Quick Test | Rust and UI tests | `cargo test --workspace`, plus strict Clippy/format checks. App state and command DTOs get Rust tests; UI gets a manual checklist unless a browser-test dependency is approved. |

The current vault contract is `schemaVersion: 1`: readable project metadata; per-instance encrypted environment records; `argon2id13`, ops limit 2, memory 67,108,864 bytes, 16-byte salt and 32-byte key; XChaCha20-Poly1305 with 24-byte nonce and hex-encoded nonce/ciphertext. Preserve the verifier, key derivation, ciphertext/tag layout, and AAD exactly, including the `StackPad\0environment\0v1\0` prefix and length-prefixed project/instance IDs. Never use real secrets in fixtures or test output.

## Rust workflow translation

- Keep the existing phase/task order, one approved phase at a time, grilling first, and the Architect → Test Author (Red) → Implementer (Green/Refactor) → Reviewer → Explainer sequence. Maintainer stages/commits only.
- Public Rust module contracts use `pub` types/traits. Architect proposes them in `docs/migration/proposals/`; stop at the same gates as the C++ plan: R1 core contracts, R7 store/vault contract and crypto choice, R10 app/view contracts for R10–R13. Maintainer approval freezes each contract; later changes require an approved proposal.
- `ProcessBackend` becomes a Rust trait. Core emits owned events through `mpsc` channels (callback closures only where a synchronous callback is the simpler contract); Tauri adapts events to the UI thread.
- No `unwrap()` or `expect()` in production code. Return typed `Result`s and propagate/handle errors. No `unsafe` without a local safety comment and reviewer approval; keep Win32 unsafe code in the Windows backend.
- Core never imports Tauri, prints, or makes network calls. CLI owns terminal output. Use `Path`/`PathBuf`/`OsStr`; test Windows paths with spaces, `.cmd` launchers, UTF-8 paths, CRLF and ANSI output.
- Never expose environment values/passphrases in logs, diagnostics, errors, tests, or review notes. Zeroize key/plaintext buffers; test that failed unlocks and failed writes do not alter encrypted data.
- Port tests before implementation. Run the full Rust suite, strict lint/format checks, and the legacy suite after every change that could affect shared fixtures or legacy build paths. No skipped tests or sleep-based timing guesses.
- Temporary migration-only phase notes/proposals use `docs/migration/`; R-final promotes rewritten Rust notes to `docs/review-notes/` and removes the marked `AGENTS.md` section.

## Parity strategy and commands

At R0, capture the current C++ test result before moving files, then require a fresh legacy configure/build/test after the move. Re-run unchanged C++ tests against root `tests/fixtures/`; Rust tests read the same fixtures read-only. Port behavior assertions, not implementation details.

For each deterministic fixture, compare C++ and Rust `detect` exit code/stdout/stderr. Normalize only line endings, path separators and trailing whitespace. For process runs, use the compiled helper and compare labeled line order, stream tags, state/exit outcomes and isolation; do not compare PIDs or timestamps. For store parity, use synthetic C++-generated JSON/vault vectors in both directions and verify no rewrite on wrong passphrase, corruption or unsupported schema.

Planned command syntax (source/build targets are created in R0; execute then):

```powershell
cmake -S legacy-cpp -B legacy-cpp/build -G Ninja -DCMAKE_BUILD_TYPE=Debug
cmake --build legacy-cpp/build
ctest --test-dir legacy-cpp/build --output-on-failure
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p stackpad-cli -- detect tests/fixtures/vite-react
```

The Rust toolchain is present in the current environment (`cargo`/`rustc` 1.99.0); CMake and Ninja are present. `rg` is not installed, so R-final uses PowerShell `Get-ChildItem` + `Select-String` for the source/text scan.

## R phases

Task labels below are migration-only. Each numbered task targets 30–60 minutes; split any larger task before starting. “Legacy inputs” are the existing C++ sources to read; all Rust outputs are planned new paths. Each phase ends with full verification and one review note under `docs/migration/review-notes/`.

### R0 — Isolate legacy project and scaffold Cargo

- **Tasks:** R0.1 capture baseline and add a relocation acceptance check (Red); R0.2 move the exact paths above and fix only moved fixture/scaffold paths; R0.3 configure/build/test in fresh `legacy-cpp/build/`; R0.4 add root workspace and core crate with a failing-then-passing trivial test; R0.5 add CLI, app and testhelper workspace members; R0.6 add the marked AGENTS migration instructions and build-output ignore rule.
- **Legacy inputs:** root `CMakeLists.txt`, `core/tests/CMakeLists.txt`, `tests/helpers/check-scaffold.ps1`, root `AGENTS.md`/`PLAN.md`, existing directory inventory.
- **Rust outputs:** root `Cargo.toml`, `Cargo.lock`, `crates/stackpad-core/`, `crates/stackpad-cli/`, `app/`, `tests/helpers/testhelper/`, `docs/migration/` structure.
- **Gate:** none. **Accept:** fresh legacy CMake/CTest green using shared root fixtures; Cargo workspace tests/lints; marker delimiters exact; no old build directory reused.

### R1 — Rust foundation and core contracts (PLAN Phase 1)

- **Tasks:** R1.1 strict Cargo test/lint/format loop; R1.2 port the testhelper commands used by existing process tests; R1.3 Architect proposes model types and module traits; R1.4 maintainer approves/freezes contracts; R1.5 compile/use every public API in integration tests.
- **Legacy inputs:** `core/include/stackpad/{model,detect,process,logstore,store,urlscan,classify,session}.hpp`, `core/tests/{foundation_test,testhelper_test}.cpp`, `tests/helpers/testhelper/main.cpp`.
- **Rust outputs:** `crates/stackpad-core/src/{lib,model,detect,process,logstore,store,urlscan,classify,session}.rs`, core tests, `tests/helpers/testhelper/src/main.rs`, `docs/migration/proposals/R1-core-contracts.md`.
- **Gate:** interface gate after R1.3, before implementation beyond the scaffold. **Accept:** public types compile, helper subcommands have tests, strict warnings clean.

### R2 — Stack detection (PLAN Phase 2)

- **Tasks:** R2.1 fixture-driven Red tests; R2.2 Node/Vite/Expo detection; R2.3 package-manager lockfiles; R2.4 bounded subfolder discovery/skip list; R2.5 malformed, empty, unreadable and spaced-path cases; R2.6 CLI detect output parity.
- **Legacy inputs:** `core/src/detect.cpp`, `core/include/stackpad/{detect,model}.hpp`, `core/tests/detect_test.cpp`, `core/tests/cli_detect_test.cmake`, `cli/main.cpp`, `tests/fixtures/`.
- **Rust outputs:** `crates/stackpad-core/src/{detect,model}.rs`, detection tests, `crates/stackpad-cli/src/main.rs`.
- **Gate:** none. **Accept:** every existing detection fixture returns the same stack, package manager and suggestions; malformed input returns an error/unknown without panic.

### R3 — Start and stream one process (PLAN Phase 3)

- **Tasks:** R3.1 Windows start with cwd/environment and redirected pipes; R3.2 separate stdout/stderr line streaming, CRLF/LF and final partial line; R3.3 exit/force-stop result; R3.4 `.cmd` resolution and quoting with spaces; R3.5 labeled CLI run parity.
- **Legacy inputs:** `core/src/{process_windows,process_status}.cpp`, `core/include/stackpad/process.hpp`, `core/tests/process_test.cpp`, `core/tests/cli_run_test.cmake`, helper source.
- **Rust outputs:** `crates/stackpad-core/src/process/{mod,windows}.rs`, process tests, helper updates, CLI tests.
- **Gate:** none. **Accept:** cwd/env/argv and stream behavior match; no line mixing or quoting regressions.

### R4 — Concurrent instances and state (PLAN Phase 4)

- **Tasks:** R4.1 two concurrent instances with per-instance ordered events; R4.2 tested state transition table and invalid-transition errors; R4.3 isolate one failing process; R4.4 `run-project` detect/start/output parity.
- **Legacy inputs:** `core/src/{session,process_status}.cpp`, `core/include/stackpad/{session,process}.hpp`, `core/tests/{session_test,process_test,cli_run_test.cmake}`.
- **Rust outputs:** `crates/stackpad-core/src/{session,process_status}.rs`, session/process tests, CLI integration tests.
- **Gate:** none. **Accept:** concurrent output is tagged and ordered per instance; failure/stop details do not contaminate peers.

### R5 — Saved logs (PLAN Phase 5)

- **Tasks:** R5.1 per-instance log path/name; R5.2 timestamp and stream tags without changing live events; R5.3 20 MB cap/truncation marker; R5.4 prove environment values never enter headers/metadata.
- **Legacy inputs:** `core/src/logstore.cpp`, `core/include/stackpad/logstore.hpp`, session tests, `docs/adr/010-log-file-cap.md`.
- **Rust outputs:** `crates/stackpad-core/src/logstore.rs`, logstore/session tests.
- **Gate:** none. **Accept:** disk format and cap match current behavior; live output remains available and secrets stay absent.

### R6 — Stop the full Windows process tree (PLAN Phase 6)

- **Tasks:** R6.1 per-instance Job Object, suspended start/assignment/resume and kill-on-close; R6.2 Rust graceful-stop spike from a console-less GUI host; R6.3 graceful stop, bounded wait, job termination fallback; R6.4 stubborn child; R6.5 stop-all/destruction; R6.6 already-exited/double-stop safety; R6.7 maintainer manual real-project port-free check.
- **Legacy inputs:** `core/src/process_windows.cpp`, `core/tests/{process_test,testhelper_test}.cpp`, `tests/helpers/{testhelper,ctrlc_probe}/`, `docs/adr/011-windows-graceful-stop.md`.
- **Rust outputs:** `crates/stackpad-core/src/process/windows.rs`, process tests and helper subcommands; spike evidence in the R6 note.
- **Gate:** no interface gate; stop for maintainer ADR decision if Rust spike changes the mechanism. **Accept:** no orphan remains after stop/close; sibling jobs stay unaffected; R6 note records limits of evidence. ADR-011 remains draft until maintainer acceptance.

### R7 — Project store and encrypted vault (PLAN Phase 7)

- **Tasks:** R7.1 Architect proposes Rust store/vault contract and exact dependency versions; R7.2 maintainer approves contract/dependencies; R7.3 schema-1 metadata round-trip; R7.4 fixed C++↔Rust Argon2id/XChaCha vectors; R7.5 CRUD, corrupt/unknown version and wrong-passphrase non-rewrite behavior; R7.6 atomic writes and multi-instance settings.
- **Legacy inputs:** `core/src/store.cpp`, `core/include/stackpad/store.hpp`, `core/tests/store_test.cpp`, `docs/proposals/003-project-store-vault.md`.
- **Rust outputs:** `crates/stackpad-core/src/store.rs`, store tests, synthetic compatibility vectors under `crates/stackpad-core/tests/`.
- **Gate:** interface/dependency gate before storage implementation. The approved crypto candidates are not adopted until vectors match exactly; mismatch stops work. **Accept:** Rust reads/writes schema 1 and C++ can read Rust output; backups/atomic failures never expose plaintext or overwrite originals.

### R8 — URL scanning and line classification (PLAN Phase 8)

- **Tasks:** R8.1 port captured-log assertions; R8.2 local HTTP URL parsing with ANSI/punctuation; R8.3 Local-vs-Network choice/manual override; R8.4 Expo `exp://`; R8.5 positive/negative error classifier; R8.6 per-instance attribution.
- **Legacy inputs:** `core/src/{urlscan,classify}.cpp`, matching headers/tests, `tests/fixtures/logs/`.
- **Rust outputs:** `crates/stackpad-core/src/{urlscan,classify}.rs`, tests using unchanged log fixtures.
- **Gate:** none. **Accept:** captured samples produce the same URLs and classifications, including false positives and instance isolation.

### R9 — Session and CLI acceptance harness (PLAN Phase 9)

- **Tasks:** R9.1 session lifecycle/events and nonfatal log-open warning; R9.2 per-instance edits and locked-vault launch rules; R9.3 Win32 CPU/memory sampling; R9.4 end-to-end CLI detect/save/run/log/stop; R9.5 maintainer run on 3–5 real projects.
- **Legacy inputs:** `core/src/session.cpp`, `core/include/stackpad/session.hpp`, `core/tests/{session_test,process_test,store_test}.cpp`, `cli/main.cpp`.
- **Rust outputs:** session/store/process tests, `crates/stackpad-cli/src/main.rs`; no metrics crate.
- **Gate:** none. **Accept:** fake-backend tests and real helper processes pass; maintainer records real-project misses as fixtures/tasks.

### R10 — Tauri shell and Projects screen (PLAN Phase 10)

- **Tasks:** R10.1 Architect proposes app command/event/view contracts; R10.2 maintainer approves; R10.3 Tauri window/core integration; R10.4 theme/shared controls; R10.5 shell/search/status bar; R10.6 Projects model and empty/populated screen; R10.7 visual check.
- **Legacy inputs:** `app/main.cpp`, `app/viewmodels/project_list_view_model.{hpp,cpp}`, `app/qml/{Main,Projects,Theme}.qml`, `app/qml/components/`, matching app tests, `docs/migration` design references.
- **Rust outputs:** `app/{Cargo.toml,build.rs,src/main.rs,tauri.conf.json,ui/index.html,ui/src/main.ts,ui/src/theme.css}`, app Rust tests and UI assets.
- **Gate:** interface gate covers Phases 10–13. Resolve a browser UI test runner at the gate; no new test dependency before approval. **Accept:** core builds without Tauri; Tauri UI opens; screen facts/search/actions match current app; manual visual evidence recorded.

### R11 — Add project flow (PLAN Phase 11)

- **Tasks:** R11.1 editable detection draft model; R11.2 folder picker and detected setup UI; R11.3 missing-folder/no-selection/duplicate-name validation.
- **Legacy inputs:** `app/viewmodels/add_project_view_model.{hpp,cpp}`, `app/qml/AddProject.qml`, matching app tests, shared detection fixtures.
- **Rust outputs:** app draft/validation commands and Rust tests; `app/ui/src/` Add Project view/styles.
- **Gate:** covered by R10 contracts. **Accept:** failed detection/save preserves draft and stored data; native folder picker and inline validation work.

### R12 — Project detail and logs (PLAN Phase 12)

- **Tasks:** R12.1 session-backed project state/actions; R12.2 instance table/status/metrics; R12.3 bounded searchable/error-filtered scrollback; R12.4 log panel/open-log action; R12.5 failed-instance isolation.
- **Legacy inputs:** `app/viewmodels/{project_view_model,log_view_model,project_session_registry}.{hpp,cpp}`, `app/qml/{ProjectDetail,LogsPanel}.qml`, matching app tests, core session/log tests.
- **Rust outputs:** app session registry/state tests; `app/ui/src/` project detail/log views.
- **Gate:** covered by R10 contracts. **Accept:** app-owned sessions survive view changes; log memory remains bounded; one instance failure affects only that row/pane.

### R12A — Existing screen visual consistency (PLAN Phase 12A)

- **Tasks:** R12A.1 shared fixed-size controls; R12A.2 Projects populated/empty states; R12A.3 Add Project reference alignment; R12A.4 detail/log layout and one selected-instance viewer; R12A.5 minimum/normal/reference-window verification.
- **Legacy inputs:** current `app/qml/` screens/components, `app/tests/` QML tests, `PROJECT_BRIEF.md` visual direction and existing design references.
- **Rust outputs:** `app/ui/src/{theme.css,main.ts}` and screen components; UI tests only if approved, otherwise manual captures/checklist.
- **Gate:** none. **Accept:** Rust UI matches the current C++ 12A behavior and visual rules; this is the parity checkpoint before new Phase 13 work.

### R13 — Settings, environment, browser and Expo (PLAN Phase 13)

- **Tasks:** R13.1 instance settings/edit/save/discard; R13.2a vault unlock/masking/lock; R13.2b environment edit/remove and launch gating; R13.3 browser opener; R13.4 QR display after a separate dependency approval; R13.5 add a custom/duplicate-folder instance; R13.6 quit confirmation and stop-all.
- **Legacy inputs:** `PLAN.md` Phase 13, core store/session/process contracts, `docs/proposals/004-qt-view-model-contracts.md` after R0 relocation.
- **Rust outputs:** app commands/state tests and `app/ui/src/` settings/environment/Expo/dialog views.
- **Gate:** R10 app contract gate; QR dependency approval at R13.4. **Accept:** settings persist, secrets stay masked/locked, browser/Expo actions are correct, quitting leaves no process tree.

### R13A — Pre-MVP cleanup (PLAN Phase 13A)

- **Tasks:** R13A.1 folder drop plus browse fallback; R13A.2 accessible custom window controls; R13A.3 saved browse folder/log-folder action; R13A.4 responsive sizing at three window sizes; R13A.5 maintainer MVP dogfood check.
- **Legacy inputs:** `PLAN.md` Phase 13A, `PROJECT_BRIEF.md`, existing app shell/theme/screen behavior.
- **Rust outputs:** Tauri config and app UI assets/tests; `docs/migration/review-notes/` manual evidence.
- **Gate:** none. **Accept:** all MVP screens remain readable and usable at minimum, normal and maximized sizes; dogfood issues recorded.

### R14 — Packaging and polish (PLAN Phase 14)

- **Tasks:** R14.1 Tauri Windows bundle configuration; R14.2 portable package and installer choice/verification; R14.3 crash/close Job Object test; R14.4 icon/About/version; R14.5 README quick start and screenshots.
- **Legacy inputs:** `PLAN.md` Phase 14, moved CMake packaging/runtime assumptions for comparison, R6 process tests.
- **Rust outputs:** app Tauri bundle/config/assets, packaging scripts/config, root `README.md`.
- **Gate:** maintainer approves installer technology and any new dependency/tool before R14.2. **Accept:** install/run/uninstall on clean Windows without developer tools; no orphan after crash/close.

### R15 — Named environment profiles (PLAN Phase 15)

- **Tasks:** R15.1 encrypted named profiles/default; R15.2 per-instance profile selection and next-launch/restart behavior.
- **Legacy inputs:** `PLAN.md` Phase 15, store/session contracts, R7 vault vectors/tests.
- **Rust outputs:** store/session profile types/tests and app profile UI/state.
- **Gate:** store contract proposal/approval if schema or public contract changes. **Accept:** different same-folder instances launch with isolated profiles; plaintext never reaches disk/logs.

### R16 — `.env` onboarding (PLAN Phase 16)

- **Tasks:** R16.1 discover `.env.example` as data/placeholders only; R16.2 consent-based import from existing `.env` and Git-tracking warning; R16.3 explicit create-only-if-absent plaintext `.env` warning.
- **Legacy inputs:** `PLAN.md` Phase 16, `PROJECT_BRIEF.md` secrets section, store/vault tests.
- **Rust outputs:** core template/import validation and tests; app onboarding UI/state tests.
- **Gate:** store contract approval if persistence semantics change. **Accept:** existing `.env` is never changed/overwritten; examples never auto-apply; import/create require explicit action.

### R-final — Cutover

- **Tasks:** R-final.1 verify R1–R16 acceptance/review notes and promote notes to ordinary Rust phase names; R-final.2 rewrite `AGENTS.md`, `PLAN.md`, `PROJECT_BRIEF.md`, and `README.md` for the Rust workspace and remove all migration markers/task labels; R-final.3 rewrite ADR-008’s dependency wording and ADR-009 for Rust/MSVC/Tauri, retain ADR-010, and retain ADR-011 only if R6 evidence supports it and maintainer accepts it; R-final.4 remove `legacy-cpp/` and `docs/migration/`; R-final.5 remove temporary ignore rules and references; R-final.6 run clean Cargo tests/build/lints and the repository-wide text/path scan.
- **Legacy inputs:** all of `legacy-cpp/`, root docs, `docs/adr/{008-mit-license,009-windows-toolchain,010-log-file-cap,011-windows-graceful-stop}.md`, migration review notes.
- **Rust outputs:** final Rust-only root documentation and `docs/review-notes/` phase history; no migration-only outputs remain.
- **Gate:** cutover is a separately approved phase; do not delete either tree before its approved R-final task. **Accept:** Rust workspace builds/tests cleanly; legacy source and migration directory are gone; maintainer workflow and future post-MVP roadmap remain intact.

After R-final, retain the remaining Post-MVP roadmap as Rust work for later approved phases; Linux backend, additional stacks, public sharing, theme, keyboard and tray work are not prerequisites for cutover.

## R-final cleanup checklist

- [ ] R1–R16 complete, reviewed and green; promote migration review notes to ordinary Rust phase notes without references to the move.
- [ ] Delete `legacy-cpp/` and `docs/migration/`, including temporary proposals/progress/map/build notes.
- [ ] Remove the exact `<!-- MIGRATION:START -->` … `<!-- MIGRATION:END -->` block from `AGENTS.md`.
- [ ] Rewrite `AGENTS.md` stack/layout/commands/idioms for Cargo, Rust, Tauri and the approved crates; retain the existing workflow, TDD, roles, gates and maintainer-only staging/commits.
- [ ] Rewrite `PLAN.md` stack, workspace, commands and completed Phases 1–12A as Rust history; retain Phase 13 onward and Post-MVP as Rust tasks. Remove C++/Qt/migration task text.
- [ ] Rewrite `PROJECT_BRIEF.md` technical direction and `README.md` setup/build instructions for Rust/Tauri.
- [ ] Apply ADR decisions: ADR-008 no longer names Qt; ADR-009 describes Rust/MSVC/Tauri; ADR-010 remains; ADR-011 is retained only with matching Rust evidence and maintainer acceptance, otherwise replace it.
- [ ] Check all paths/file names and source text, excluding `.git` and generated build/target directories: zero `C++`, `Qt`, `legacy`, or `migrat` matches. For `port`, reject migration-context terms (`porting`, `ported from`, `port to Rust`) but allow actual network-port terminology.
- [ ] Record the scan result and clean `cargo test --workspace`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`; do not stage or commit.

## Rust-specific risks and tests

| Risk | Test |
|---|---|
| Windows Job Object assignment races, escaped children, graceful stop and orphan processes | Start suspended, assign before resume; helper spawns child/grandchild; poll process handles with deadlines; test graceful, stubborn, double-stop, app-close and separate-job isolation. |
| Thread/channel shutdown, ordering, backpressure and Tauri/UI lifetime | High-rate and slow-output helper cases; assert per-instance order, bounded queues/scrollback, explicit shutdown/drain, no UI callback after owner teardown. No sleep-based guesses. |
| Log throughput and truncation | Flood helper with stdout/stderr; assert no mid-line split or cross-instance mix, final partial flush, live delivery, 20 MB disk cap/marker and bounded UI memory. |
| Vault compatibility and secret lifetime | Fixed synthetic C++ vectors for key derivation, verifier, AAD and ciphertext; Rust→C++ and C++→Rust round trips; wrong-pass/tamper/no-rewrite tests; assert secrets absent from logs/errors and zeroize buffers on all exits. |
| Tauri/webview packaging and platform dependencies | Build on clean Windows with approved MSRV; exercise folder dialog, opener, quit confirmation and bundle on a machine without Rust/Node developer tools. |

## Open questions to resolve at the named gates

- R7: exact compatible releases/features for `windows-sys`, `argon2`, `chacha20poly1305`, `getrandom`, and `zeroize`; crypto vector parity is a hard stop, not a format-change invitation.
- R10: whether to approve a TypeScript/browser UI test dependency (for example Vitest or Playwright); until then use Rust app-state tests and a manual visual checklist.
- R13.4: QR generator crate/package and license; obtain approval before adding it.
- R14: installer technology and any external build/signing tools; decide before packaging work.
- R6/R-final: maintainer accepts ADR-011 only if Rust spike evidence supports the same safe behavior.
- Post-MVP: Linux backend and public sharing each need their own ADR/security review as already required by the product plan.
