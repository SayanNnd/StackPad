# Phase 14A: First-add dependency setup

## What changed
- Detect missing dependencies for selected Node, Vite, and Expo instances; group shared package workspaces and preserve lockfiles.
- Show install commands and folders for consent; support save-without-installing, retries, and owned process lifecycle.

## Why it is built this way
Setup readiness is a first-add heuristic, not lockfile-change tracking. A failed regular install can create a lockfile; switching to the locked command requires fresh approval.

## Tests by task: what they prove, and what they do NOT prove
- **14A.1:** focused tests cover project eligibility, package-manager selection, exclusions, lockfile behavior, and grouping shared workspaces. They do not prove installs execute successfully.
- **14A.2:** focused tests cover outcomes, changed input, active shutdown behavior, and independent installs/retry state. Fake backends do not prove real package-manager execution or shutdown behavior.

## Red evidence by task
- **14A.1:** initial compile Red reported E0432 for missing `DependencySetupStep` and E0599 for missing `preview` (5 errors). Runtime Reds caught scripts-only false positives, npm brace grouping (3 vs. 2), pnpm trailing comments (2 vs. 1), unsupported declared managers proposing competing installs, and exclusion regression (1 vs. 2). Fixed; final focused suite: 7 passed.
- **14A.2:** initial compile Red reported E0432/E0599 for missing outcome/install behavior (7 errors). Runtime Reds caught changed input reusing a success count (1 vs. 2), `shutdown_if_idle` incorrectly true during active work, and a second independent install rejected as stale after the first created its expected lockfile. Fixed; corrected the fake fixture to supply its explicit second success (the initial fake exited 17); final focused suite: 6 passed.

## Reviewer findings and how each was resolved
- Both task reviewers approved; findings were fixed before approval.

## Manual check
Debug native Tauri app checked with isolated APPDATA/WebView2 and synthetic Node project. Add Project → native folder browse → consent modal showed full `npm install`, folder, package script, and lockfile notice. Back returned to editing. Save without install saved the project and created neither lockfile nor `node_modules`; existing App Settings opened. Consent panel fit at 1440×900, 1102×722, and 722×482 against Add Project Figma 3:292 and local export. No project script or network install ran; execution, retry, and shutdown were tested only with fake backends. Isolated app and WebView2 were closed; screenshots are outside the repository.

## Things to look at first
- Dependency setup detection and grouping tests.
- Consent and retry flow tests.
- Add Project consent panel and manual-check evidence.

## Open questions
None for this phase. Lockfile change tracking is post-MVP; after a failed regular install creates a lockfile, approval is required before changing to the locked command.

## Verification
- Final workspace: 319 passed, 0 ignored.
- `cargo fmt --all -- --check`, strict Clippy, Rust 1.90 all-target check, and npm frontend build passed.
