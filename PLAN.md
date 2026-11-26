# PLAN.md

Build plan for **StackPad**, a local dev environment launcher.
Workflow: see `AGENTS.md` (TDD + subagents). Product details: `PROJECT_BRIEF.md`.

**Stack:** C++23, Qt 6.11+ (Qt Quick), CMake 3.28+ and Ninja. **Windows x64 first** with MSVC 2022; Linux later.
**Who does what:** `[A]` = AI agent cycle (Test Author, Implementer, Reviewer, Explainer). `[M]` = maintainer action (approval, a manual check, or supplying something only they have). Almost everything is `[A]`.
**Task size:** each task is reviewable in about 30-60 minutes. If it feels bigger, split it.

---

## Decisions (already made)

| # | Decision |
|---|---|
| ADR-001 | C++23 core with no Qt dependency; Qt 6 (Qt Quick/QML) for the GUI; CMake build |
| ADR-002 | Projects saved in one central JSON file: `%APPDATA%\stackpad\projects.json` (Linux later: `~/.config/stackpad/projects.json`) |
| ADR-003 | Nonzero exit means `Failed` unless the run was intentionally stopped. Keyword matching (`error`, `ERR!`, `Traceback`) only marks log lines as error-looking for display |
| ADR-004 | Closing the app always stops all instances (confirmation if any are running). Detaching can be a later option |
| ADR-005 | First stacks: plain Node (`package.json` scripts), Vite, Expo. Others after the MVP |
| ADR-006 | MVP = Phases 1-13 plus Phase 13A (core + Qt GUI + pre-MVP cleanup). Public sharing, named environment profiles, and `.env` onboarding are post-MVP |
| ADR-007 | Windows first; Linux backend after the MVP behind the same `ProcessBackend` interface |
| [ADR-008](docs/adr/008-mit-license.md) | MIT license for StackPad's own code |
| [ADR-009](docs/adr/009-windows-toolchain.md) | MSVC 2022 x64 with the matching Qt kit from the Qt Online Installer; Qt 6.11 minimum, 6.11.3 verified locally |
| [ADR-010](docs/adr/010-log-file-cap.md) | 20 MB cap on each instance log file; add a truncation marker if capped |

## Project structure

One CMake project. `stackpad-cli` and the Qt app (`stackpad`) both link to `stackpad_core`; neither depends on the other. Core, CLI, and Catch2 tests build without Qt. Add directories as their phases need them, not all at once.

```text
StackPad/
├── CMakeLists.txt
├── core/
│   ├── include/stackpad/     # Public contracts and data types
│   ├── src/                  # detect, process, logstore, store, urlscan, classify, session
│   │   └── process/         # Win32 launch, pipes, Job Objects, stop, metrics
│   └── tests/                # Catch2 unit and process integration tests
├── cli/                      # stackpad-cli; core acceptance harness
├── app/
│   ├── main.cpp              # Wires up Qt and owns app services
│   ├── viewmodels/           # ProjectList, AddProject, Project, Log
│   ├── qml/
│   │   ├── Main.qml          # Shared sidebar, search, and status bar
│   │   ├── Theme.qml         # Colors, typography, spacing, and radii
│   │   ├── components/      # Shared buttons, badges, pills, cards, and tabs
│   │   ├── screens/         # Projects, Add Project, Project Detail
│   │   ├── panels/          # Instance Logs, Settings, Environment, and Expo
│   │   └── dialogs/         # Quit confirmation
│   └── tests/                # Qt Test and Qt Quick Test
├── tests/
│   ├── fixtures/             # Sample project folders and captured logs
│   └── helpers/testhelper/    # Compiled process fixture
└── docs/
    ├── adr/                  # Architecture decisions
    ├── proposals/            # Interface proposals
    └── review-notes/         # One note per finished task
```

Core `Session` coordinates one project. App-level code owns active sessions independently of screens, so destroying a view cannot stop its processes. C++ view-models marshal core events to the UI thread; QML handles layout, bindings, and styling.

The [Figma reference](https://www.figma.com/design/pYiXRRLB1BNOPPlRhdJ3fp/Untitled?node-id=3-208) maps to three screens plus states and a dialog. Projects and its empty state share a screen. Project Detail shares one instance inspector across Logs, Settings, and Environment; Expo and stopped are detail states. Split view reuses the log panel twice. Use 1440×900 as a visual reference, not a fixed window size. The sidebar starts with Projects only; App Settings joins it in Phase 13A. No standalone destinations for instance logs or settings. Use **StackPad** as the product name.

---

## Phase 0: Setup decisions

- [x] **0.1 [M] Confirm license, Windows toolchain and Qt setup, and the log file cap.** Agents record the decisions as ADRs in `docs/adr/`.
- [x] **0.2 [A] Create the repo skeleton:** folders from `AGENTS.md` section 3, `.gitignore`, `README.md` stub, license file.

---

## Phase 1: Foundation

Goal: a working build and test loop, and approved module contracts.

- [x] **1.1 [A] CMake scaffold + Catch2 + `ctest`.** Targets: `stackpad_core` (library), `stackpad_core_tests`, `testhelper`. Acceptance: one trivial test runs through `ctest`; strict warnings on (`-Wall -Wextra` or `/W4`); C++23 enabled; commands filled into `AGENTS.md` section 8.
- [x] **1.2 [A] `testhelper` program** (one small C++ file) with subcommands: `print-lines <n>` (stdout and stderr), `exit <code>`, `slow-output` (a line every 100 ms), `spawn-grandchild` (starts a sleeping child and prints its pid), `ignore-term` (survives graceful stop until force-killed). Acceptance: each subcommand has a test.
- [x] **1.3 [A] Interface gate: Architect drafts the headers** in `core/include/stackpad/`: `Project`, `Instance` (name, working dir, command, flags, env vars, optional URL), `DetectedStack`, `InstanceState`, and contracts for `Detector`, `ProcessBackend`, `LogStore`, `ProjectStore`, `UrlScanner`, `LineClassifier`, `Session`.
- [x] **1.4 [M] Approve or request changes to the headers.** Headers are frozen after approval.
- [x] **1.5 [A] Header compile check:** every public header compiles standalone and the data structs can be constructed.

---

## Phase 2: Stack detection (no processes)

- [x] **2.1 [A] Fixtures** in `tests/fixtures/`: small realistic project layouts: `vite-react`, `plain-node-api`, `expo-app`, `monorepo-front-back` (frontend and backend subfolders), `empty`, `unknown`. Only files detection reads. *(Optional [M]: add one or two real projects as extra fixtures, secrets stripped.)*
- [x] **2.2 [A] Detect one folder's stack** from `package.json`: Node, Vite (dependency or script), Expo (`expo` dependency or `app.json`). Acceptance: each fixture returns the expected stack and suggested run command.
- [x] **2.3 [A] Package manager detection** from lockfiles (`package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `bun.lockb`), npm as default.
- [x] **2.4 [A] Scan subfolders and propose instances.** `monorepo-front-back` yields two instances with working dirs; depth limit 2; skip `node_modules`, `.git`, build dirs.
- [x] **2.5 [A] Robustness:** malformed JSON, missing scripts, unreadable or empty folders, paths with spaces. Returns "unknown" or an error value, never crashes.
- [x] **2.6 [A] Tiny CLI `stackpad-cli detect <path>`** that prints the result.

---

## Phase 3: Running one process (Windows backend)

- [x] **3.1 [A] `ProcessBackend::start` (Windows):** `CreateProcess` with redirected pipes, a given working directory and env vars; returns a handle. Acceptance: process runs in the right directory; env vars arrive.
- [x] **3.2 [A] Stream output line by line** via callback, stdout and stderr tagged separately; handles `\r\n` and `\n`; no mid-line splits; the partial last line is flushed on exit.
- [x] **3.3 [A] Exit detection:** exit code, and whether the process was force-terminated. Acceptance: `testhelper exit 3` yields 3.
- [x] **3.4 [A] Command resolution:** `npm`, `pnpm`, `yarn` resolve to their `.cmd` launchers (or run via `cmd.exe /c`) without quoting bugs; paths with spaces work.
- [x] **3.5 [A] `stackpad-cli run <cmd>`** prints labeled output (`[name] line`).

---

## Phase 4: Several processes at once

- [x] **4.1 [A] Run two instances concurrently** without mixing: each line carries its instance id; order within one instance is preserved.
- [x] **4.2 [A] Instance state machine:** `Idle, Starting, Running, Exited(code), Stopped, Failed`. Acceptance: transition table tested, invalid transitions rejected, and an intentional stop of an active run reports `Stopped` without losing its exit details.
- [x] **4.3 [A] One instance failing does not affect the others.**
- [x] **4.4 [A] `stackpad-cli run-project <path>`:** detect, then start all proposed instances with labeled output.

---

## Phase 5: Log files

- [x] **5.1 [A] `LogStore` writes one file per instance** under a logs directory, named by project, instance and start time.
- [x] **5.2 [A] Timestamp and stream tag per line** in the file; the in-memory callback is unaffected.
- [x] **5.3 [A] Size cap and truncation marker** per the decision in Phase 0.
- [x] **5.4 [A] Secret safety:** env var values never appear in log headers or metadata.

---

## Phase 6: Clean stop (hardest part, review carefully)

- [x] **6.1 [A] Assign each instance to its own Job Object** with kill-on-close, started in a new process group. Acceptance: the instance and its children are in that job; two instances are in different jobs.
- [x] **6.2 [A] Graceful-stop spike:** try Ctrl+Break to the process group from a console-less GUI-style host, measure what works, and record the chosen mechanism and fallback in an ADR. Acceptance: ADR written, a test proves the chosen mechanism.
- [x] **6.3 [A] `stop(instance)`:** graceful stop, wait a grace period, then `TerminateJobObject`. Acceptance: `testhelper spawn-grandchild` leaves no process alive after stop (checked by pid, with polling and a timeout).
- [x] **6.4 [A] Stubborn process:** `testhelper ignore-term` is force-killed after the grace period.
- [x] **6.5 [A] `stopAll` and stop-on-destruction:** the backend never leaves orphans if the app exits or the object is destroyed normally; closing the job handle kills the tree.
- [x] **6.6 [A] Already-exited and double-stop are safe** (no error, no action against a reused pid).
- [x] **6.7 [M] Manual check** with a real `npm run dev` project: start, stop, then confirm the port is free (`netstat -ano | findstr :<port>`).

---

## Phase 7: Saving projects

**Interface gate:** The Architect proposes changes to the frozen `ProjectStore` contract for vault access. Stop for maintainer approval of the contract and any new cryptography dependency before implementation.

- [x] **7.1 [A] Versioned JSON serialization** of `Project` and `Instance`. One user-supplied vault passphrase encrypts all saved environment override values, not just passwords. Do not store the passphrase or fall back to plaintext. Keep project metadata readable. Round-trip with the same passphrase on another machine without relying on the original OS account or device.
- [x] **7.2 [A] `ProjectStore`:** add, list, update, remove in the central file; creates the file and folder if missing.
- [x] **7.3 [A] Corrupt or unknown-version file:** keep a backup and return a clear error without overwriting the original. Backups of StackPad data retain encrypted values. A wrong passphrase must not trigger a rewrite or destructive recovery.
- [x] **7.4 [A] Atomic writes:** write to a temp file then rename; never write environment values in plaintext to the temp file.
- [x] **7.5 [A] Custom instances** (including two instances of the same folder) survive save and load with distinct settings and environment overrides.

---

## Phase 8: URL detection and error recognition

- [x] **8.1 [A] Capture real output samples** from Vite, Next.js, Expo and a plain Node server into `tests/fixtures/logs/` (nothing private). *(Optional [M]: add samples from your own projects.)*
- [x] **8.2 [A] `UrlScanner`:** extract `http(s)://localhost:<port>` and `127.0.0.1` URLs; handle ANSI color codes and trailing punctuation. Each sample log yields the expected URL.
- [x] **8.3 [A] Choose the right URL when several appear** (for example Vite "Local" vs "Network"); a manual URL field overrides.
- [x] **8.4 [A] Expo:** parse the `exp://` address from output and return it.
- [x] **8.5 [A] `LineClassifier`** per ADR-003. Table of positive and negative samples, including false positives such as "0 errors".
- [x] **8.6 [A] Errors are attributed per instance only:** a test with two instances where only one emits errors.

---

## Phase 9: Session layer and CLI harness

Goal: one object the GUI can drive, so the GUI stays thin.

- [x] **9.1 [A] `Session`:** holds a project's instances; `runAll`, `stopAll`, `start/stop/restart(instance)`; emits events (state change, log line, URL detected, error-looking line). If a log file cannot open, emit a warning and continue with live output.
- [x] **9.2 [A] Per-instance flags and env edits** applied on next start; saved through `ProjectStore`. If the vault is locked, block launches that need saved overrides rather than launching without them. Launches that do not need saved secrets still work.
- [x] **9.3 [A] Process metrics:** CPU and memory per instance (Win32), sampled on an interval, exposed through `Session`.
- [x] **9.4 [A] `stackpad-cli` end-to-end:** detect, save, run all, show labeled logs, stop all, with real processes. This is the core's acceptance test.
- [x] **9.5 [M] Run `stackpad-cli` on 3-5 real projects** and report misses; new fixtures come from that.

---

## Phase 10: Qt app shell

Interface gate first: the Architect proposes the view-model contracts for Phases 10-13.

- [x] **10.1 [A] CMake integration for Qt 6** (Core, Gui, Quick, Test); an empty Qt Quick window opens; core is linked without Qt leaking into it.
- [x] **10.2 [A] `Theme.qml` singleton** (colors, radii, spacing, fonts) and reusable components: `Button`, `StatusPill`, `Badge`, `Card`, `TableRow`, `TabBar`, `IconButton`. Dark theme per `PROJECT_BRIEF.md` section 4.
- [x] **10.3 [A] App shell:** native Windows window controls, left sidebar with Projects, one top-bar search for project names, paths, and instance names (`Ctrl+K` to focus), bottom status bar (running count, total CPU, memory).
- [x] **10.4 [A] `ProjectListViewModel`** backed by `ProjectStore` (tested without a window).
- [x] **10.5 [A] Projects screen:** table with status, name and path, stack badges, instance counts, last run, row actions; empty state.
- [x] **10.6 [M] Visual check against the design frames** (from the Figma outline); list requested tweaks. App-wide UI scaling deferred to Phase 13A.

---

## Phase 11: Add project flow

- [x] **11.1 [A] `AddProjectViewModel`:** folder chosen, calls detection, exposes editable detected instances.
- [x] **11.2 [A] Add project screen:** folder picker, "Detected setup" cards (checkbox, name, folder, command, stack badge), "Add custom instance", Save.
- [x] **11.3 [A] Validation:** missing folder, no instances selected, duplicate names; clear inline errors.

---

## Phase 12: Project detail and logs

- [x] **12.1 [A] `ProjectViewModel`** wrapping `Session`: instance rows with state, port link, CPU, memory, actions.
- [x] **12.2 [A] Project detail screen:** header with status and "Run all" / "Stop all", stat cards, instances table with one-click actions.
- [x] **12.3 [A] `LogViewModel`:** bounded in-memory scrollback per instance, search, errors-only filter, clear, auto-scroll toggle.
- [x] **12.4 [A] Logs tab:** monospace log view, toolbar, error lines tinted, "Open log file".
- [x] **12.5 [A] Split view:** two instances' logs side by side.
- [x] **12.6 [A] Failed-instance state** shown only on that instance (pill, highlighted lines); others unaffected.

---

## Phase 12A: Existing screen visual consistency

- [x] **12A.1 [A] Shared controls:** fixed button dimensions per variant/action slot, stable across label changes; document the rule and `de-slop` skill use in `AGENTS.md`.
- [x] **12A.2 [A] Projects screen:** align populated and empty states to the existing references; labeled Run/Stop and Delete actions; stable columns and one-decimal fractional metrics.
- [x] **12A.3 [A] Add Project screen:** align existing folder selection, detected-instance editing, and save flow to its reference without adding features.
- [x] **12A.4 [A] Project Detail and Logs:** align the existing layout; use Run/Stop/Open project actions, per-instance Start/Stop, fixed columns, one-decimal fractional metrics, and one log viewer for the selected instance; remove split-view UI and state.
- [x] **12A.5 [A] Visual verification:** check all in-scope screens at minimum, normal, and reference-sized windows; record automated and manual evidence.

---

## Phase 12B: Extensible stack detection (Rust, after cutover)

Goal: add new toolchains without changing how StackPad starts, stops, or monitors processes. Keep custom commands working for projects that have no built-in detector.

- [ ] **12B.1 [A] Propose the detector and storage contracts.** Define what each toolchain rule receives and returns, how multiple matches are resolved, and how new stack IDs are stored. Preserve existing saved IDs and encrypted records. Stop for maintainer approval before changing public contracts or adding a dependency.
- [ ] **12B.2 [A] Separate directory scanning from toolchain rules.** Keep traversal, exclusions, ordering, and error handling shared. Move Node, Vite, and Expo detection and command selection behind the same detector interface. Existing fixtures and CLI/UI suggestions must remain equivalent.
- [ ] **12B.3 [A] Add Cargo as the first non-Node rule.** Use `Cargo.toml` to identify runnable packages and suggest `cargo run` with package or binary arguments where needed. Cover a single binary, a workspace, multiple binaries, a library-only package, and a folder that also matches a Node rule. When a target is ambiguous, preserve the choice for the user rather than guessing. Detection does not run builds or require installed toolchains.
- [ ] **12B.4 [A] Verify the normal flow.** Check that a Cargo suggestion appears in Add Project, survives save and reload, and reaches the existing process backend as an executable, arguments, and working directory. Verify mixed-toolchain projects, existing saved projects, and manual commands. Use fixtures and the compiled helper for automated tests; smoke-test a real Cargo binary on Windows.

CMake can follow under “More stacks”: selecting a configure/build preset and resolving a built target is separate work. No plugin system is needed for Phase 12B.

---

## Phase 13: Instance settings, browser button, Expo QR

- [ ] **13.1 [A] Settings tab:** edit command, working folder, flags, manual URL; saved through the store. When leaving an instance with unsaved edits, offer Save, Discard, or Keep editing.
- [ ] **13.2 [A] Environment tab and vault controls:** key-value table with values masked by default and an eye toggle; never log values. Unlock on demand to view or change secrets or launch an instance that needs them. Lock manually or on app exit. Locking leaves project metadata accessible and does not affect running instances.
- [ ] **13.3 [A] Open-in-browser button** using the detected or manual URL.
- [ ] **13.4 [A] Expo card:** QR code (vendored QR library) and the `exp://` address instead of the browser button.
- [ ] **13.5 [A] Add instance from the project screen,** including a second copy of an existing folder.
- [ ] **13.6 [A] Quit confirmation:** dialog when instances are running; "Stop all and quit" ends every job, verified with `testhelper` processes.

---

## Phase 13A: Pre-MVP cleanup

- [ ] **13A.1 [A] Folder drag-and-drop:** accept a local folder on Add Project and reuse the folder picker's detection and validation. Keep Browse Folder available.
- [ ] **13A.2 [A] Custom window controls:** match the minimize, maximize/restore, and close buttons in Figma. Keep keyboard access, resize, and Windows snap working.
- [ ] **13A.3 [A] App Settings:** add a sidebar destination for a saved default Add Project browse folder (does not scan automatically) and an action that opens StackPad's logs folder in Windows Explorer. Design in the app using the existing Figma shell, spacing, and theme; no new Figma mockup required.
- [ ] **13A.4 [A] Scale the UI with the window:** across MVP screens, adapt text, spacing, and control sizes as the window grows or shrinks—not just column widths. Keep layouts readable and controls usable without clipping or overlap at the minimum, normal, and maximized sizes. Use shared theme sizing and verify at all three sizes. Animation polish is not required for MVP.
- [ ] **13A.5 [M] MVP check:** review the polished screens against the visual reference, use the app with real projects, and record issues in `docs/dogfood.md`.

---

## Phase 14: Packaging and polish

- [ ] **14.1 [A] Windows deployment:** `windeployqt` step in CMake, a portable zip, and an installer (e.g. NSIS or WiX). Bundle the Qt runtime and QML dependencies; have the installer install the official x64 Visual C++ Redistributable if needed. Verify the installer on Windows without developer tools.
- [ ] **14.2 [A] Crash safety:** on unexpected app exit, kill-on-close ensures no orphans; a test covers it.
- [ ] **14.3 [A] App icon, About dialog, version number.**
- [ ] **14.4 [A] README with screenshots and a quick start.**

---

### Phase 15: Named environment profiles

- [ ] **15.1 [A] Named profiles:** save multiple named environment configurations in the encrypted vault, including a default profile. Mask saved values by default and never log them.
- [ ] **15.2 [A] Per-instance selection:** inject the selected profile at launch without rewriting `.env`. Instances in the same folder can use different profiles concurrently. Changes apply on next launch; users can explicitly restart to apply them now.

### Phase 16: `.env` onboarding

- [ ] **16.1 [A] Template discovery:** on opening a project, including a fresh clone, read `.env.example` as data. Show keys in a form and example values only as input placeholders. Do not prefill, save, or apply them, or automatically create `.env`.
- [ ] **16.2 [A] Existing `.env`:** leave the file unchanged. Offer to import its values into the default profile only with user consent. Warn if Git tracks the file.
- [ ] **16.3 [A] Explicit `.env` creation:** offer **Write `.env`** for tools that need a file or for running outside StackPad. Warn that the file is plaintext and outside vault protection. Never overwrite an existing `.env`.

---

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
  - **Mobile and desktop toolchains:** Detect bare React Native, Flutter, Ionic/Capacitor, NativeScript, Kotlin Multiplatform/Compose, and .NET MAUI, plus Tauri, Electron, Wails, Neutralinojs, and Qt/PySide6. Offer target selection where supported (web, desktop, device, or emulator); show host/toolchain constraints before launch. For CMake, resolve configure/build presets and runnable targets explicitly.
  - **Game and creative tools:** Detect Godot, Bevy, and LÖVE projects and suggest their local run commands.
- **Public sharing** through a tunnel tool: clear warning, one-click stop, off by default. Needs a security review task before any code.
- **Light theme, keyboard shortcuts, system tray.**

## Working agreement

- One task at a time; checkpoint rules are in `AGENTS.md` section 1.
- If a task stays red or the Implementer and Reviewer disagree after 2 rounds, stop and discuss rather than looping.
- If scope has to shrink, drop work from the end of the plan, never the test-first step.
