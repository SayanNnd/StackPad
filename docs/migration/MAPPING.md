# Migration path mapping

R0 relocation follows the exact move table in [MIGRATION_PLAN.md](MIGRATION_PLAN.md). Old C++ paths are under `legacy-cpp/`; new Rust workspace paths remain at repository root. In particular, old C++ `app/` and `tests/helpers/testhelper/` moved beneath `legacy-cpp/`, while new Rust Tauri `app/` and Rust `tests/helpers/testhelper/` are separate workspace members.

| Existing path | R0 destination/action |
|---|---|
| `CMakeLists.txt` | `legacy-cpp/CMakeLists.txt` |
| Old C++ `core/` | `legacy-cpp/core/`, intact |
| Old C++ `cli/` | `legacy-cpp/cli/`, intact |
| Old C++ Qt `app/` | `legacy-cpp/app/`, intact |
| Old C++ `tests/helpers/` (including C++ testhelper and scaffold check) | `legacy-cpp/tests/helpers/`, intact |
| Existing `docs/proposals/` | `legacy-cpp/docs/proposals/` |
| Existing `docs/review-notes/` | `legacy-cpp/docs/review-notes/` |
| `tests/fixtures/` | Remains shared at repository root |
| `docs/adr/` | Remains at repository root |
| `AGENTS.md`, `PLAN.md`, `PROJECT_BRIEF.md`, `README.md`, `LICENSE`, `.gitignore` | Remain at repository root; `AGENTS.md` contains the migration block and `.gitignore` contains build-output ignores |
| Existing root `build*` directories | Left untouched and not reused; fresh legacy build output is `legacy-cpp/build/` |

R0 relocation-sensitive fixture roots, core-test CMake paths, and the moved scaffold check were updated; CMake paths local to the moved project remain local.

## New Rust workspace paths

- `Cargo.toml`, `Cargo.lock`
- `crates/stackpad-core/Cargo.toml`, `crates/stackpad-core/src/`, `crates/stackpad-core/tests/`
- `crates/stackpad-cli/Cargo.toml`, `crates/stackpad-cli/src/`
- `app/Cargo.toml`, `app/build.rs`, `app/src/`, `app/tauri.conf.json`, `app/ui/`
- `tests/helpers/testhelper/Cargo.toml`, `tests/helpers/testhelper/src/`, `tests/helpers/testhelper/tests/`

These Rust `app/` and `tests/helpers/testhelper/` paths are new; they do not replace or rename their legacy C++ counterparts.

## R1 mappings

The helper implementation and executable-boundary tests are migrated; core contract mappings below remain proposals pending the R1.4 maintainer gate.

| Legacy input | Rust destination/status |
|---|---|
| `legacy-cpp/tests/helpers/testhelper/main.cpp` | `tests/helpers/testhelper/src/main.rs`; referenced helper modes ported and reviewed in R1.2 |
| Legacy helper behavior exercised by `legacy-cpp/core/tests/` | `tests/helpers/testhelper/tests/cli.rs`; executable-boundary coverage |
| `legacy-cpp/core/include/stackpad/model.hpp` | Proposed `crates/stackpad-core/src/model.rs` |
| `legacy-cpp/core/include/stackpad/detect.hpp` | Proposed `crates/stackpad-core/src/detect.rs` |
| `legacy-cpp/core/include/stackpad/process.hpp` | Proposed `crates/stackpad-core/src/process.rs` |
| `legacy-cpp/core/include/stackpad/logstore.hpp` | Proposed `crates/stackpad-core/src/logstore.rs` |
| `legacy-cpp/core/include/stackpad/store.hpp` | Proposed `crates/stackpad-core/src/store.rs` |
| `legacy-cpp/core/include/stackpad/urlscan.hpp` | Proposed `crates/stackpad-core/src/urlscan.rs` |
| `legacy-cpp/core/include/stackpad/classify.hpp` | Proposed `crates/stackpad-core/src/classify.rs` |
| `legacy-cpp/core/include/stackpad/session.hpp` | Proposed `crates/stackpad-core/src/session.rs` |

The core modules contain approved public contracts, not feature behavior. R1.4 froze these contracts; R1.5 compile-checks the public API. Behavior remains deferred to R2–R9. See [R1-core-contracts.md](proposals/R1-core-contracts.md) for contracts and the interface-test plan.
