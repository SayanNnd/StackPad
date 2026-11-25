# R0 path mapping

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
- `tests/helpers/testhelper/Cargo.toml`, `tests/helpers/testhelper/src/`

These Rust `app/` and `tests/helpers/testhelper/` paths are new; they do not replace or rename their legacy C++ counterparts.
