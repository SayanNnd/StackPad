# StackPad implementation plan

Workflow: [AGENTS.md](AGENTS.md). Product and visual direction: [PROJECT_BRIEF.md](PROJECT_BRIEF.md).

**Stack:** Rust 2024 (MSRV 1.90), Cargo, Tauri v2, TypeScript, and Vite. Windows 10/11 x64 first; Linux later behind `ProcessBackend`.

**Roles:** `[A]` = agent workflow; `[M]` = maintainer approval or manual check. Keep tasks reviewable in about 30–60 minutes; split larger tasks.

## Decisions

| Decision | Outcome |
|---|---|
| ADR-001 | UI-free Rust core; Tauri desktop app. Core and CLI build without Tauri. |
| ADR-002 | Project data in `%APPDATA%\stackpad\projects.json`; encrypted environment overrides and readable metadata. |
| ADR-003 | Nonzero exit means Failed unless intentionally stopped. Keyword matching only highlights log lines. |
| ADR-004 | Closing stops all instances; confirmation for active runs is planned in Phase 13. |
| ADR-005 | First stacks: Node, Vite, and Expo. Phase 12B adds Cargo. |
| ADR-006 | Named profiles and `.env` onboarding are pre-MVP. Review and refine the complete app before packaging. Public sharing stays post-MVP. |
| ADR-007 | Windows first; Linux backend after MVP. |
| [ADR-008](docs/adr/008-mit-license.md) | MIT license for StackPad code. |
| [ADR-009](docs/adr/009-windows-toolchain.md) | Windows MSVC x64 build toolchain and desktop prerequisites. |
| [ADR-010](docs/adr/010-log-file-cap.md) | 20 MB log file cap with a truncation marker. |
| [ADR-011](docs/adr/011-windows-graceful-stop.md) | Targeted Ctrl+Break with a bounded owned-job fallback. |

The Cargo workspace contains `crates/stackpad-core`, `crates/stackpad-cli`, `app`, and `tests/helpers/testhelper`. The desktop controller owns project sessions independently of frontend screens. Core uses threads and channels; the Tauri app exposes commands and events. Tests share the sample projects and captured logs in `tests/fixtures/`.

The [visual reference](https://www.figma.com/design/pYiXRRLB1BNOPPlRhdJ3fp/Untitled?node-id=3-208) covers three screens plus states and a dialog. Projects and its empty state share a screen. Project Detail has one selected-instance inspector; Logs is implemented, with Settings and Environment planned. Reference size is 1440×900; normal and minimum windows must also work. Projects is the only sidebar destination until App Settings in Phase 13A. The product name is **StackPad**.

## Completed phases

| Phase | Delivered |
|---|---|
| 0 — Setup | [x] MIT license and decisions for Windows tooling and the log cap. |
| [1 — Foundation](docs/review-notes/001-phase-1.md) | [x] Cargo workspace, strict checks, compiled test helper, approved core contracts, and public API compile coverage. |
| [2 — Stack detection](docs/review-notes/002-phase-2.md) | [x] Node/Vite/Expo drafts, lockfile precedence, bounded subfolder discovery, malformed and unreadable inputs, Unicode paths, and CLI `detect`. |
| [3 — One process](docs/review-notes/003-phase-3.md) | [x] Windows launch with cwd and environment, suspended Job Object assignment, separate line streams, exit details, `.cmd` resolution, and CLI `run`. |
| [4 — Concurrent instances](docs/review-notes/004-phase-4.md) | [x] Ordered instance events, checked state transitions, isolated failures, and basic CLI `run-project`. |
| [5 — Saved logs](docs/review-notes/005-phase-5.md) | [x] Per-run files, timestamps and stream tags, 20 MB cap, and environment override redaction. |
| [6 — Clean stop](docs/review-notes/006-phase-6.md) | [x] Targeted graceful stop, whole-job grace and fallback, stubborn-process coverage, repeat-safe stop, and real-project port release check. |
| [7 — Project store and vault](docs/review-notes/007-phase-7.md) | [x] Approved storage contract, schema-1 JSON and vault compatibility, CRUD, corrupt-file recovery, atomic replacement, and independent instance settings. |
| [8 — URL and error recognition](docs/review-notes/008-phase-8.md) | [x] Captured-log checks, loopback and Expo address scanning, Local/Network priority, manual override, error classification, and instance attribution. |
| [9 — Session and CLI](docs/review-notes/009-phase-9.md) | [x] Instance lifecycle and URL events, next-launch settings, locked-vault launch rules, Windows metrics, full CLI lifecycle, and maintainer real-project check. |
| [10 — Desktop shell](docs/review-notes/010-phase-10.md) | [x] Approved desktop contracts, native window, shared theme, sidebar/search/status bar, Projects list and actions, and native visual verification. |
| [11 — Add Project](docs/review-notes/011-phase-11.md) | [x] Editable detection drafts, native folder picker, custom instances, selection and naming validation, and metadata save. |
| [12 — Detail and logs](docs/review-notes/012-phase-12.md) | [x] Session-backed detail and actions, instance metrics, bounded and searchable scrollback, saved-log opening, and failure isolation. |
| [12A — Visual consistency](docs/review-notes/012a-phase-12a.md) | [x] Fixed action sizes, Projects and Add Project alignment, one selected-instance Logs panel, and minimum/normal/reference-size checks. |
| [12B — Extensible stack detection](docs/review-notes/012b-phase-12b.md) | [x] Shared stack detection, Cargo discovery and saved commands, and desktop Cargo terminals with interactive input, mirrored logs, and isolated stop behavior. |

## Phase 12B: Extensible stack detection

Goal: add new toolchains without changing how StackPad starts, stops, or monitors processes. Keep custom commands working for projects that have no built-in detector.

- [x] **12B.1 [A] Propose the detector and storage contracts.** Define what each toolchain rule receives and returns, how multiple matches are resolved, and how new stack IDs are stored. Preserve existing saved IDs and encrypted records. Stop for maintainer approval before changing public contracts or adding a dependency.
- [x] **12B.2 [A] Separate directory scanning from toolchain rules.** Keep traversal, exclusions, ordering, and error handling shared. Move Node, Vite, and Expo detection and command selection behind the same detector interface. Existing fixtures and CLI/UI suggestions must remain equivalent.
- [x] **12B.3 [A] Add Cargo as the first non-Node rule.** Use `Cargo.toml` to identify runnable packages and suggest `cargo run` with package or binary arguments where needed. Cover a single binary, a workspace, multiple binaries, a library-only package, and a folder that also matches a Node rule. When a target is ambiguous, preserve the choice for the user rather than guessing. Detection does not run builds or require installed toolchains.
- [x] **12B.4 [A] Verify the normal flow.** Check that a Cargo suggestion appears in Add Project, survives save and reload, and reaches the existing process backend as an executable, arguments, and working directory. Verify mixed-toolchain projects, existing saved projects, and manual commands. Use fixtures and the compiled helper for automated tests; smoke-test a real Cargo binary on Windows.

- [x] **12B.5 [A] Run desktop Cargo instances in interactive terminals.** Open one Windows terminal per Cargo instance for keyboard input and mirror program output into StackPad Logs, including prompts without a newline. Closing the terminal stops only its instance and reports it as Stopped. Stop in StackPad closes the terminal and cleans up its owned process tree. Keep Node and CLI launch behavior unchanged. Verify with a Cargo program that prompts for input and with Windows process lifecycle tests. Stop for maintainer approval of any public contract or module boundary change before implementation.

CMake can follow under “More stacks”: selecting a configure/build preset and resolving a built target is separate work. Reuse the interactive launch mode when CMake support is added. No plugin system is needed for Phase 12B.

## Phase 13: Instance settings, browser button, Expo QR

- [x] **13.1 [A] Settings tab:** edit command, working folder, flags, manual URL; saved through the store. When leaving an instance with unsaved edits, offer Save, Discard, or Keep editing.
- [x] **13.2 [A] Environment tab and vault controls:** key-value table with values masked by default and an eye toggle; never log values. Unlock on demand to view or change secrets or launch an instance that needs them. Lock manually or on app exit. Locking leaves project metadata accessible and does not affect running instances.
- [x] **13.3 [A] Open-in-browser button** using the detected or manual URL.
- [x] **13.4 [A] Expo card:** QR code and the `exp://` address instead of the browser button. Get approval for any QR dependency.
- [x] **13.5 [A] Add instance from the project screen,** including a second copy of an existing folder.
- [x] **13.6 [A] Quit confirmation:** dialog when instances are running; "Stop all and quit" ends every job, verified with the compiled helper.

## Phase 13A: Pre-MVP cleanup

- [ ] **13A.1 [A] Folder drag-and-drop:** accept a local folder on Add Project and reuse the folder picker's detection and validation. Keep Browse Folder available.
- [ ] **13A.2 [A] Custom window controls:** match the minimize, maximize/restore, and close buttons in the visual reference. Keep keyboard access, resize, and Windows snap working.
- [ ] **13A.3 [A] App Settings:** add a sidebar destination for a saved default Add Project browse folder (does not scan automatically) and an action that opens StackPad's logs folder in Windows Explorer. Use the existing shell, spacing, and theme; no new mockup required.
- [ ] **13A.4 [A] Scale the UI with the window:** across MVP screens, adapt text, spacing, and control sizes as the window grows or shrinks. Keep layouts readable and controls usable without clipping or overlap at the minimum, normal, and maximized sizes. Use shared theme sizing and verify at all three sizes. Animation polish is not required for MVP.
- [ ] **13A.5 [A] Show vault controls only where needed:** show Environment when the project root or an instance working folder contains `.env` or `.env.example`, when overrides are already saved, or when the user explicitly enables overrides. Check file presence only; do not read or import values. Projects without these signals should not see a vault password prompt. Saved overrides still require unlock when launching.

## Phase 15: Named environment profiles (pre-MVP)

- [ ] **15.1 [A] Named profiles:** save multiple named environment configurations in the encrypted vault, including a default profile. Mask saved values by default and never log them.
- [ ] **15.2 [A] Per-instance selection:** inject the selected profile at launch without rewriting `.env`. Instances in the same folder can use different profiles concurrently. Changes apply on next launch; users can explicitly restart to apply them now.

## Phase 16: `.env` onboarding (pre-MVP)

- [ ] **16.1 [A] Template discovery:** on opening a project, including a fresh clone, read `.env.example` as data. Show keys in a form and example values only as input placeholders. Do not prefill, save, or apply them, or automatically create `.env`.
- [ ] **16.2 [A] Existing `.env`:** leave the file unchanged. Offer to import its values into the default profile only with user consent. Warn if Git tracks the file.
- [ ] **16.3 [A] Explicit `.env` creation:** offer **Write `.env`** for tools that need a file or for running outside StackPad. Warn that the file is plaintext and outside vault protection. Never overwrite an existing `.env`.

## Phase 16A: Release review and UI refinement

- [ ] **16A.1 [M] Release review:** after all pre-MVP features are implemented, exercise the full app with real projects and review every screen and key state at minimum, normal, and maximized sizes. Record issues in `docs/dogfood.md` and agree on the UI changes.
- [ ] **16A.2 [A] Release fixes and UI refinement:** apply the agreed changes, rerun the affected workflows, and complete maintainer review before starting packaging.

## Phase 17: Packaging and polish

Start after Phase 16A finishes. Complete packaging before beginning post-MVP work.

- [ ] **17.1 [A] Windows deployment:** build a portable zip and an approved Tauri installer format (e.g. NSIS or WiX). Decide how the installer provisions WebView2 and any required runtime. Verify the installer on Windows without developer tools.
- [ ] **17.2 [A] Crash safety:** on unexpected app exit, kill-on-close ensures no orphans; a test covers it.
- [ ] **17.3 [A] App icon, About dialog, version number.**
- [ ] **17.4 [A] README with screenshots and a quick start.**

## Post-MVP (each needs its own ADR before starting)

- **Active Runs:** sidebar view of running instances across projects, with status, CPU, memory, and shortcuts to instance logs. No pre-MVP mockup.
- **App Settings extensions:** saved-log retention, language, theme, and build notifications. GitHub integrations are a separate, longer-term item.
- **Linux backend** (POSIX: `setsid`, `killpg`, `SIGTERM` then `SIGKILL`) behind `ProcessBackend`; the same core tests pass unchanged.
- **More stacks** (build on Phase 12B; Cargo is covered there):
  - **Package managers and JS fallback:** Extend existing npm, pnpm, Yarn, and `bun.lockb` detection to `bun.lock`. Resolve package managers at the workspace root and handle conflicting declarations/lockfiles deterministically. Use manager-appropriate commands for scripts that exist. For otherwise unrecognized JS projects, try `dev`, `start:dev`, `develop`, then `start`.
  - **JS/TS frameworks:** Detect Next.js, Nuxt, SvelteKit, Astro, Remix, React Router v7, Angular, and NestJS from manifest dependencies and framework config files. Prefer project scripts and locally installed tools; don't download a runner during detection.
  - **Monorepos:** Detect Turborepo, Nx, and npm/Yarn/pnpm workspaces. Use declared workspace packages and configured tasks to suggest either a root orchestration command or independently runnable apps. Avoid starting the same app both ways.
  - **Web backends:** Detect Django, FastAPI, Flask, Laravel, Ruby on Rails, and runnable Go projects, including Gin, Echo, and Fiber. Keep ambiguous entry points editable. Support Laravel plus its Vite asset runner, and optional Air for projects that configure it.
  - **Local infrastructure and web-adjacent tools:** Detect Docker Compose manifests, Wrangler/Cloudflare Workers, Supabase local projects, Firebase Emulators, and Plasmo/WXT browser extensions. Define start/stop behavior for services whose lifetimes can outlive the launcher, and only stop services StackPad started.
  - **Mobile and desktop toolchains:** Detect bare React Native, Flutter, Ionic/Capacitor, NativeScript, Kotlin Multiplatform/Compose, and .NET MAUI, plus Tauri, Electron, Wails, Neutralinojs, and PySide6. Offer target selection where supported (web, desktop, device, or emulator); show host/toolchain constraints before launch. For CMake, resolve configure/build presets and runnable targets explicitly.
  - **Game and creative tools:** Detect Godot, Bevy, and LÖVE projects and suggest their local run commands.
- **Cargo and CMake targets, tests, and presets** (after CMake support ships):
  - Discover runnable executables and offer a separate editable instance for each. Include Cargo workspace members, convention-based binaries and `[[bin]]` targets, and CMake executable targets from the configured build. Skip libraries, deduplicate targets, and preserve user-edited instances on refresh.
  - Discover Cargo test suites and cases and CTest tests. Offer whole-project, per-package or per-target, and individual test runs where the toolchain supports them. Use toolchain-reported results for dynamic discovery; ask before a discovery step invokes a build, configure, or test executable.
  - Add a per-instance dropdown for **Build**, **Dev**, and **Release**, plus project-defined profiles and presets where available. Build compiles without launching; Dev and Release use the selected configuration to run the executable or test. Resolve Cargo profiles and CMake configure, build, and test presets or configurations explicitly. Show the effective command and disable unavailable choices with a reason.
  - After an interactive executable or test exits on its own, keep the terminal open with **Press any key to close**. StackPad reports the program's exit status immediately; dismissing the finished terminal does not change it. **Stop** skips the pause and closes the terminal.
  - Improve interactive Logs so each prompt, submitted reply, and subsequent output appears on its own row in order, even when a prompt has no trailing newline. Keep stdout and stderr identifiable and label replies as input. Offer input mirroring as an opt-in for submitted, visibly echoed replies only; never capture raw keystrokes, hidden input, or the key that dismisses the finished terminal. Skip mirroring when echo status cannot be verified, redact known secrets, and keep replies out of saved logs by default.
  - Persist each instance's selection and keep terminal, logs, and stop behavior tied to that run. Verify multi-target projects, mixed preset selections, and refresh after targets or presets are renamed or removed.
- **Public sharing** through a tunnel tool: clear warning, one-click stop, off by default. Needs a security review task before any code.
- **Light theme, keyboard shortcuts, system tray.**

## Working agreement

- One task at a time; checkpoint rules are in [AGENTS.md](AGENTS.md#1-how-work-is-split).
- If a task stays red or the Implementer and Reviewer disagree after two rounds, stop and discuss.
- If scope has to shrink, drop work from the end of the plan, never the test-first step.
