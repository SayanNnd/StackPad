# R0 progress: legacy isolation and Cargo scaffold

| Task | Red evidence | Green evidence / result |
|---|---|---|
| R0.1 | Pre-move CMake baseline stopped before build/tests: libsodium stable archive expected SHA `e5c4112f...67521d1`, but official Minisign-verified archive SHA was `db8ba717...a402f9`. No tests ran during this baseline. | Pin updated to the verified hash. This was a dependency-integrity correction, not a build or test result. |
| R0.2 | No separate Red result recorded. | Exact R0 moves completed; see [MAPPING.md](MAPPING.md). |
| R0.3 | Pre-move configure was blocked by the hash mismatch above; build and tests did not run. | Fresh post-move Release Qt build succeeded; 132/132 legacy CTest tests passed. Debug attempt had 6 QML failures because Qt Release `qmltestrunner` cannot load a Debug plugin. Release profile is required for Qt test-runner compatibility. |
| R0.4 | `cargo test --workspace` failed because root Cargo manifest was missing. | One smoke test passed; review approved. |
| R0.5 | Three Cargo member manifests/workspace members were missing. | Workspace tests, `cargo fmt --all -- --check`, strict Clippy, and scaffold checks passed; review approved. |
| R0.6 | Required migration markers were absent. | Migration markers/build-output ignore rule added; scaffold and review approved. |
| R0.7 | `MIGRATION_PROGRESS.md` and `MAPPING.md` were missing. | Both documents created; scaffold check passed after creation. |

## Verification notes

- CMake baseline did not reach build or tests; no pre-move test result is claimed.
- Post-move Qt verification used Release configuration. Debug QML failures were a runner/plugin configuration mismatch, not a passing test result.
- Rust scaffold checks are not evidence of later migration phases or behavioral parity.
