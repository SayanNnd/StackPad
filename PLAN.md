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
| ADR-004 | Closing stops all instances; active runs require quit confirmation. |
| ADR-005 | First stacks: Node, Vite, and Expo. Phase 12B adds Cargo. |
| ADR-006 | Named profiles and `.env` onboarding are pre-MVP. Review and refine the complete app before packaging. Public sharing stays post-MVP. |
| ADR-007 | Windows first; Linux backend after MVP. |
| [ADR-008](docs/adr/008-mit-license.md) | MIT license for StackPad code. |
| [ADR-009](docs/adr/009-windows-toolchain.md) | Windows MSVC x64 build toolchain and desktop prerequisites. |
| [ADR-010](docs/adr/010-log-file-cap.md) | 20 MB log file cap with a truncation marker. |
| [ADR-011](docs/adr/011-windows-graceful-stop.md) | Targeted Ctrl+Break with a bounded owned-job fallback. |

The Cargo workspace contains `crates/stackpad-core`, `crates/stackpad-cli`, `app`, and `tests/helpers/testhelper`. The desktop controller owns project sessions independently of frontend screens. Core uses threads and channels; the Tauri app exposes commands and events. Tests share the sample projects and captured logs in `tests/fixtures/`.

The [visual reference](https://www.figma.com/design/pYiXRRLB1BNOPPlRhdJ3fp/Untitled?node-id=3-208) covers three screens plus states and a dialog. Projects and its empty state share a screen. Project Detail has one selected-instance inspector with Logs, Settings, and Environment tabs; Environment appears only for instances with a marker file in their working folder. Reference size is 1440×900; normal and minimum windows must also work. The sidebar opens Projects and App Settings. The product name is **StackPad**.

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
| [13 — Instance settings, browser button, Expo QR](docs/review-notes/013-phase-13.md) | [x] Editable instance settings, vault controls, browser and Expo QR actions, instance creation from Project Detail, and quit confirmation with process cleanup. |
| [13A — Pre-MVP cleanup](docs/review-notes/013a-phase-13a.md) | [x] Single-folder drag-and-drop, custom Windows controls, App Settings, responsive sizing, and per-instance Environment visibility. |

## Phase 14: Named environment profiles (pre-MVP)

- [x] **14.1 [A] Named profiles:** save multiple named environment configurations in the encrypted vault, including a default profile. Mask saved values by default and never log them.
- [x] **14.2 [A] Per-instance selection:** inject the selected profile at launch without rewriting `.env`. Instances in the same folder can use different profiles concurrently. Changes apply on next launch; users can explicitly restart to apply them now.

## Phase 14A: First-add dependency setup (pre-MVP)

- [x] **14A.1 [A] Detect missing dependencies:** preview setup for selected Node, Vite, and Expo instances being added. Use the project's package manager, skip projects with installed dependencies, and group instances that share a package workspace into one install. Preserve existing lockfiles; explain when a regular install may create one.
- [x] **14A.2 [A] Confirm and run setup:** show each command and working folder before running anything. Let users install, save without installing, or retry failed work without repeating successful installs. Use StackPad's owned process lifecycle.

## Phase 15: `.env` onboarding (pre-MVP)

- [ ] **15.1 [A] Template discovery:** on opening a project, including a fresh clone, read `.env.example` as data. Show keys in a form and example values only as input placeholders. Do not prefill, save, or apply them, or automatically create `.env`.
- [ ] **15.2 [A] Existing `.env`:** leave the file unchanged. Offer to import its values into the default profile only with user consent. Warn if Git tracks the file.
- [ ] **15.3 [A] Explicit `.env` creation:** offer **Write `.env`** for tools that need a file or for running outside StackPad. Warn that the file is plaintext and outside vault protection. Never overwrite an existing `.env`.

## Phase 16: Release review and UI refinement

- [ ] **16.1 [M] Release review:** after all pre-MVP features are implemented, exercise the full app with real projects and review every screen and key state at minimum, normal, and maximized sizes. Record issues in `docs/dogfood.md` and agree on the UI changes.
- [ ] **16.2 [A] Release fixes and UI refinement:** apply the agreed changes, rerun the affected workflows, and complete maintainer review before starting packaging.

## Phase 17: Packaging and polish

Start after Phase 16 finishes. Complete packaging before beginning post-MVP work.

- [ ] **17.1 [A] Windows deployment:** build a portable zip and an approved Tauri installer format (e.g. NSIS or WiX). Decide how the installer provisions WebView2 and any required runtime. Verify the installer on Windows without developer tools.
- [ ] **17.2 [A] Crash safety:** on unexpected app exit, kill-on-close ensures no orphans; a test covers it.
- [ ] **17.3 [A] App icon, About dialog, version number.**
- [ ] **17.4 [A] README with screenshots and a quick start.** Do not mention Cargo support (see post-MVP queue item 7) in the README, screenshots, or release notes; list only the stacks the project advertises.

---

## Post-MVP queue

Ship Phases 15 to 17 first and collect real usage feedback. Everything below is provisional: each item needs its own ADR before work starts, and the design details can change. The order is a proposal. Revisit it after the first release.

**Auto-update (do right after the first release):** add the Tauri updater with signed releases. Open questions: update channel, signing key storage, and behavior when instances are running.

### Early target: Clone from Git on Add Project (provisional; right after the first release, before item 1)

Add a **Clone from URL** option to the Add Project screen, next to Browse Folder and drag-and-drop. The user pastes a GitHub link, picks a destination folder, and StackPad clones the repository and adds it as a project in one flow, without leaving the GUI. After the clone, the existing detection runs and the user reviews the editable instance drafts as usual. Pairs with Phase 15: a fresh clone is exactly when `.env.example` onboarding applies.

- **Flow:** paste URL, choose the parent folder (default from App Settings), confirm the folder name, clone with progress and a cancel button, then detect and review.
- **Accepted input:** HTTPS and SSH repository URLs. Normalize pasted browser URLs (for example a `/tree/<branch>` link) to the repository URL plus branch.
- **Implementation (provisional):** run the user's installed `git`, so their existing credential helper and SSH keys handle private repositories and StackPad never stores tokens or implements authentication. Show clear messages for git missing (link to install; never install it), authentication failed, repository not found, and network errors.
- **Safety:** cloning only fetches. Do not automatically run install, build, or start steps after a clone; the user chooses when to run. Remove a partial clone if the user cancels or the clone fails. Never overwrite or merge into an existing non-empty folder.
- **Tests:** use a local bare repository as the fixture. Core tests never touch the network.
- **Open questions:** full history versus shallow clone (full history matters for item 2 and Run at commit); opt-in submodules and Git LFS; whether to parse `git clone --progress` output for a real progress bar; how this shares git detection and the "git not found" handling with item 2; whether a GitHub account picker (browse your own repositories) is worth adding later.

### 1. MCP server for coding agents (provisional)

Expose StackPad to coding agents so an agent can start a project's stack, read the failing instance's errors, and restart it, instead of blocking on its own terminal.

- **Tools:** list projects, instance status, start, stop, and restart an instance, get logs (tail, errors only), and get URLs and ports.
- **Safety:** local only, token protected, read-only by default, with start and stop behind a per-project permission setting. Never expose vault or environment values. Return logs as bounded, labeled data, never as instructions, because log text is untrusted and may contain prompt injection.
- **Open questions:** local IPC to the running desktop app versus a headless mode; transport (stdio proxy or localhost HTTP); maturity of the available Rust MCP SDKs (verify before choosing); permission and confirmation UX.

### 2. Git integration and dependency change tracking (provisional)

Use Git as the source of truth and show the repository, branch, and commit per project. Record the Git blob hash or commit for each setup input at its last successful run: `package-lock.json`, `pnpm-lock.yaml`, and `yarn.lock`, then Compose files and any environment files they reference. On first open or when a hash changes after a pull, checkout, branch switch, or other change, run the matching setup step before starting instances and tell the user why it ran. Never delete data automatically.

- **Open questions:** content-hash fallback for non-Git folders and untracked or ignored files; how uncommitted edits count; which baseline to use after failed setup.

### 3. Shared project config (provisional)

An optional `stackpad.json` committed in the repository with instances, commands, and setup steps, but no secrets, so a teammate can clone and click Run. Pairs with `.env.example` onboarding from Phase 15.

- **Open questions:** relationship to the central project file (which wins, how conflicts show); schema versioning; whether StackPad offers to create the file from detected instances; trust prompt before running commands from a freshly cloned config.

### 4. Readiness gates and instance ordering (provisional)

Let an instance wait for another to be ready (a port accepting connections, a log pattern, or a health check) before it starts, and allow optional one-shot setup commands such as migrations. Compose support depends on this.

- **Open questions:** declarative syntax; timeouts and failure behavior; how gates appear in the UI.

### 5. Trimmed stack support with declarative definitions (provisional)

Make stack definitions declarative (a rules file mapping marker files to commands and defaults) so new stacks and community contributions don't require core changes. First batch only; the long tail is in the deferred section. Builds on Phase 12B.

- **Package managers and JS fallback:** extend existing npm, pnpm, Yarn, and `bun.lockb` detection to `bun.lock`. Resolve package managers at the workspace root and handle conflicting declarations and lockfiles deterministically. Use manager-appropriate commands for scripts that exist. For otherwise unrecognized JS projects, try `dev`, `start:dev`, `develop`, then `start`.
- **First JS/TS framework:** Next.js, detected from manifest dependencies and config files. Prefer project scripts and locally installed tools; don't download a runner during detection.
- **Monorepos:** Turborepo, Nx, and npm, Yarn, and pnpm workspaces. Use declared workspace packages and configured tasks to suggest either a root orchestration command or independently runnable apps. Avoid starting the same app both ways.
- **First web backends:** Django and FastAPI. Keep ambiguous entry points editable.
- **Open questions:** rules file format and location; precedence between built-in detectors and rules; user-editable overrides.

### 6. Docker Compose support (provisional; builds on 2 and 4)

Detect `compose.yaml`, `compose.yml`, and `docker-compose.yml`; use tracked inputs to decide when to rerun setup. Check that Docker is installed, then that its engine is running. If needed, ask the user to open Docker Desktop and poll for readiness with a timeout and cancel option. On first run, show images and ports and ask for consent. Run `docker compose up -d --wait` before app instances, show services as instance rows with logs, and never run `down -v` automatically.

- **Open questions:** whether closing StackPad stops containers; how to report port conflicts; whether to offer a post-health command such as migrations.

### 7. Native Apps panel for compiled applications (provisional; conditional)

**Condition:** this milestone is built only if StackPad attracts a lot of open-source contributors. Until then it stays a documented idea, and the queue skips it.

A separate panel, with its own sidebar destination, for building and running compiled applications (Cargo and CMake projects). It is not part of the dev-stack instance table, which stays focused on long-running services. Phase 12B's Cargo instances stay in the codebase as shipped, but they are not advertised: no mention in the README, release notes, screenshots, or marketing until this milestone ships a good build. Agents still treat them as part of the product when working on code.

- **Scope:** runnable targets, tests, Build/Dev/Release selection, presets, and the interactive terminal. Task-level ideas are in "Native Apps panel: scope details" below.
- **Open questions:** whether Cargo instances in Project Detail later move into the panel or stay; the CMake support baseline before the panel; panel layout and navigation; how the panel relates to `Session` and the instance model; how the existing Cargo instances appear in the v0.1 UI (unchanged, labeled, or hidden).

### 8. Active Runs, system tray, and notifications (provisional)

A sidebar view of running instances across projects with status, CPU, memory, and shortcuts to instance logs. Add a system tray presence, failure notifications, and optional auto-restart with a retry limit.

- **Open questions:** whether closing the window hides to tray or quits (interacts with ADR-004); notification wording and quiet settings; restart limits.

### 9. Linux backend (provisional; open-source led)

POSIX process control (`setsid`, `killpg`, `SIGTERM` then `SIGKILL`) behind `ProcessBackend`. The same core tests pass unchanged.

**Open-source led:** the maintainers provide the `ProcessBackend` contract, the shared core tests, and a contributor guide. The Linux backend ships when community contributors deliver it.

- **Open questions:** installer formats; per-distro WebView dependencies; any differences in graceful stop.

### 10. Run at commit (provisional; builds on 2 and 6)

From the GUI, use `git worktree` to run an extra instance pinned to a committed branch, tag, or commit. Give it its own free port and clean up on stop. Use the name "Run at commit", never "deploy".

- **Open questions:** dependency install cost per worktree; a separate database per preview using Compose; side-by-side comparison.

### 11. Public sharing

Through a tunnel tool: clear warning, one-click stop, off by default. Needs a security review task before any code.

### Quality-of-life backlog (unordered)

- **Port conflict help:** show which process owns a port, and offer to stop it only if StackPad started it.
- **Log upgrades:** clickable stack traces that open the editor at `file:line`, a merged timeline across instances, and pretty-printed JSON logs.
- **Import:** build instances from `Procfile`, VS Code `tasks.json`, and workspace scripts.
- **Light theme and keyboard shortcuts.**
- **App Settings extensions:** saved-log retention, language, theme, and build notifications. GitHub integrations are a separate, longer-term item.

### Optional in-app AI (lowest priority; only if users ask)

MCP (item 1) covers the agent workflow, so in-app AI mostly duplicates it. If added:

- **Explain this error:** send the failed instance's last log lines to a model of the user's choice (local via Ollama or llama.cpp, or their own API key). Off by default.
- **Setup assistant:** for a folder detection can't recognize, the model proposes instances and commands and the user confirms each. Deterministic detection stays primary.
- **Rules:** never auto-run a command a model suggests; redact vault values and environment keys before sending anything.

### Native Apps panel: scope details (queue item 7)

Task-level ideas for the panel, all provisional. The panel is conditional on strong open-source contributor interest (see queue item 7):

- **Cargo and CMake targets, tests, and presets** (basic Cargo support from Phase 12B stays as shipped; this is the full toolchain layer, after CMake support ships):
  - Discover runnable executables and offer a separate editable instance for each. Include Cargo workspace members, convention-based binaries and `[[bin]]` targets, and CMake executable targets from the configured build. Skip libraries, deduplicate targets, and preserve user-edited instances on refresh.
  - Discover Cargo test suites and cases and CTest tests. Offer whole-project, per-package or per-target, and individual test runs where the toolchain supports them. Use toolchain-reported results for dynamic discovery; ask before a discovery step invokes a build, configure, or test executable.
  - Add a per-instance dropdown for **Build**, **Dev**, and **Release**, plus project-defined profiles and presets where available. Build compiles without launching; Dev and Release use the selected configuration to run the executable or test. Resolve Cargo profiles and CMake configure, build, and test presets or configurations explicitly. Show the effective command and disable unavailable choices with a reason.
  - After an interactive executable or test exits on its own, keep the terminal open with **Press any key to close**. StackPad reports the program's exit status immediately; dismissing the finished terminal does not change it. **Stop** skips the pause and closes the terminal.
  - Improve interactive Logs so each prompt, submitted reply, and subsequent output appears on its own row in order, even when a prompt has no trailing newline. Keep stdout and stderr identifiable and label replies as input. Offer input mirroring as an opt-in for submitted, visibly echoed replies only; never capture raw keystrokes, hidden input, or the key that dismisses the finished terminal. Skip mirroring when echo status cannot be verified, redact known secrets, and keep replies out of saved logs by default.
  - Persist each instance's selection and keep terminal, logs, and stop behavior tied to that run. Verify multi-target projects, mixed preset selections, and refresh after targets or presets are renamed or removed.
### Deferred (may never ship; needs a clear user request)

- **More JS/TS frameworks:** Nuxt, SvelteKit, Astro, Remix, React Router v7, Angular, and NestJS.
- **More web backends:** Flask, Laravel (with its Vite asset runner), Ruby on Rails, and runnable Go projects, including Gin, Echo, and Fiber, plus optional Air.
- **Local infrastructure and web-adjacent tools:** Wrangler/Cloudflare Workers, Supabase local projects, Firebase Emulators, and Plasmo/WXT browser extensions. Define start and stop behavior for services whose lifetimes can outlive the launcher, and only stop services StackPad started.
- **Mobile and desktop toolchains:** bare React Native, Flutter, Ionic/Capacitor, NativeScript, Kotlin Multiplatform/Compose, and .NET MAUI, plus Tauri, Electron, Wails, Neutralinojs, and PySide6. Offer target selection where supported (web, desktop, device, or emulator); show host and toolchain constraints before launch. For CMake, resolve configure and build presets and runnable targets explicitly, and reuse the interactive launch mode.
- **Game and creative tools:** Godot, Bevy, and LÖVE projects with their local run commands.

## Working agreement

- One task at a time; checkpoint rules are in [AGENTS.md](AGENTS.md#1-how-work-is-split).
- If a task stays red or the Implementer and Reviewer disagree after two rounds, stop and discuss.
- If scope has to shrink, drop work from the end of the plan, never the test-first step.
- Public-facing text (README, release notes, screenshots, marketing) lists only advertised features. Features the plan marks as not advertised, such as Cargo support, stay out of it.
