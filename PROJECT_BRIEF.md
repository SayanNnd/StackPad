# Project Brief: StackPad

**StackPad** is a desktop app that starts, watches, and stops all the parts of a local development project from one window. Executable and data folder name: `stackpad` (for example `stackpad.exe` and `%APPDATA%\stackpad`).

Related files: `AGENTS.md` (how AI agents work on this), `PLAN.md` (what to build, in order).

---

## 1. The problem

When working on a project with a separate frontend and backend (for example a Node/Vite web app plus an API, or an Expo mobile app plus a server), a developer has to:

- open a separate terminal for each part,
- type the start command in each one,
- repeat all of it for every project they switch to.

## 2. The idea

A desktop GUI that manages all of a project's running parts in one place:

1. **Open a project folder.** The app scans it and **auto-detects the stack** (for example Expo, npm/Node, Vite).
2. It finds the runnable parts (for example `frontend/` and `backend/`) and proposes them as **instances**.
3. **One "Run" button** starts all instances of the project together.
4. All instances appear on **one screen**, each with its own live log pane.
5. **Logs are shown and saved** per instance.
6. If one part fails, **errors show only in that instance's pane**, not mixed with the others.
7. The user can **switch to another project and run it with one click**, with no extra terminals.

## 3. Screens and features

**Home (Projects)**
- "Add project" action and a list of all saved projects with name, path, stack badges, instance count, status, last run, and quick Run/Stop actions.

**Add project**
- Pick a folder, review the **detected setup** (instances with name, folder, command, stack), edit or deselect, add custom instances, save.

**Project detail**
- Header with project name, status, and a **Run all / Stop all** button ("Run", not "Deploy": this is local development).
- Instances table: status, name, stack, command, clickable port link, CPU, memory, per-instance actions.
- Per-instance tabs: **Logs** (live terminal view, search, errors-only filter, clear, open log file), **Settings** (command, working folder, flags, optional URL), **Environment** (masked key-value table).
- Optional split view to read two instances' logs side by side.
- **Open in browser** button using the link printed by the dev server. For **Expo**, show the **QR code** and `exp://` address instead.
- **Custom instances** beyond the auto-detected ones (for example two running copies of the frontend).

**Dialogs**
- Quit confirmation when instances are still running.

**Possible later features**
- **Public sharing** button (see section 6).
- **Environment profiles and `.env` onboarding** (see section 7).

## 4. Visual direction

A dark, calm, dashboard-style desktop app.

- Deep navy-charcoal background (around `#0F1823`), slightly lighter panels (around `#16212F`), thin low-contrast borders, no heavy shadows.
- One bright blue accent for primary buttons, active navigation, links and selected tabs. Status colors only for state: green running, red failed, gray stopped, amber starting.
- Rounded panels (8px radius), pill-shaped status badges, small line icons next to labels, generous spacing.
- Clean sans-serif UI font; monospace only in log areas.
- Layout: slim left sidebar with icon navigation, top bar with search, thin bottom status bar showing running count and total CPU and memory.
- All colors, radii and spacing come from one theme definition so the look can be changed in one place.

## 5. Technical direction (decided)

| Area | Decision |
|---|---|
| Language | C++23 (latest standard the toolchain supports) |
| GUI | Qt 6.11+ (Qt Quick / QML), with C++ view-models behind the UI |
| Platform | **Windows 10/11 x64 first**; Linux later behind the same process-backend interface |
| Build | CMake 3.28+, Ninja, MSVC 2022 x64 on Windows; matching Qt kit via Qt Online Installer |
| Tests | Catch2 (core), Qt Test and Qt Quick Test (view-models and QML) |
| Saved data | One versioned JSON file in the user's app-data folder, with environment override values encrypted under a vault passphrase |
| Saved logs | 20 MB cap per log file, with a truncation marker if capped |
| License | MIT for StackPad code; bundled dependencies keep their own licenses |

The Windows installer will include the app's runtime dependencies; users won't need Qt or compiler tools. Each development project still needs its own tools, such as Node.js.

### Architecture

- **The core is separate from the GUI.** Stack detection, starting and stopping processes, log capture, project storage and URL detection form a library that does not depend on Qt. It is testable from a terminal, and the UI can be replaced later.
- **Stopping processes cleanly is the hard part.** Commands like `npm run dev` start child processes of their own, and killing only the parent leaves orphans holding ports. On Windows, each instance runs inside its own **Job Object**, and stopping ends the whole tree.
- **Stack detection** is mostly reading files: `package.json` scripts, Expo config, lockfiles to find the package manager, and workspace folders in monorepos. First supported stacks: plain Node, Vite, Expo.
- **URL detection** scans each instance's output for local addresses such as `http://localhost:<port>`, with a manual URL field as fallback. Expo's `exp://` address is parsed and a QR code is drawn by the app.
- **Error recognition:** a nonzero exit marks an instance as failed unless it was intentionally stopped. Keyword matching (for example `error`, `ERR!`) only highlights suspicious log lines.
- **Log availability:** if the app cannot open a log file, it warns and keeps the instance and its live output available.
- **Saved project fields** per instance: name, working folder, command, flags, environment overrides, optional URL. Instances sharing a folder keep independent settings.
- **App close:** all instances are stopped when the app closes, with a confirmation if any are running.

## 6. Public sharing (later, off by default)

A button to let people outside the developer's network open the running sites.

- Opening a router port directly is fiddly and risky; tunnel tools (such as Cloudflare Tunnel or ngrok-style services) are the safer route.
- Exposing a dev server publicly means anyone with the link can reach it, so the app must show a clear warning and make it easy to stop sharing.
- Requires its own security review before implementation.

## 7. Secrets

`.env` files and environment values contain secrets. They are never written to saved logs, masked by default in the UI, and never included in test output or documentation.

**Vault (MVP).** One user-chosen passphrase encrypts every saved environment override value. StackPad does not store the passphrase. Project metadata stays readable; commands, flags, and URLs are not protected by the vault. Encrypted backups can be restored on another machine with the same passphrase. No cloud sync or passphrase recovery; if the passphrase is lost, values must be re-entered.

Unlock on demand and lock manually or at app exit. Locking blocks access to saved values and launches that need them, but not project browsing or launches that don't use saved secrets. Running processes keep their launch environment.

**Post-MVP.** When opening a project, StackPad can read `.env.example` and show example values only as placeholders, never as prefilled or active values. Store multiple named profiles in the vault and select one per instance; two instances sharing a folder can launch with different profiles. Profile changes apply on the next launch or an explicit restart, without rewriting `.env`.

If `.env` exists, leave it untouched, warn if Git tracks it, and offer to import its values into the default profile with consent. If no file exists, users can explicitly create one for tools that need it or for running outside StackPad. Warn that the file is plaintext and outside vault protection; never overwrite an existing `.env`.

## 8. Existing tools (for comparison)

`concurrently` and `npm-run-all` (run several npm scripts), `overmind`, `foreman` and `honcho` (run a `Procfile`), `mprocs` (terminal app with a log pane per command), Docker Compose, and Turborepo/Nx. None combine **auto-detection, a one-click Run, and project switching** in a GUI. That combination is the intended differentiator.

## 9. How the project is built

- **AI agents write nearly all of the code**, including tests; the maintainer sets direction, approves interfaces, and reviews.
- **Test-driven development** is mandatory: failing tests first, then the minimum code to pass.
- **Subagent workflow:** an orchestrator runs an Architect (interfaces), a Test Author, an Implementer, an independent Reviewer, and an Explainer (review notes) for each small task.
- Work is split into small tasks, one module or screen at a time, so each is quick to review.
- Details: `AGENTS.md` and `PLAN.md`.

## 10. Remaining open questions

1. The graceful-stop mechanism on Windows for a console-less GUI app (resolved by a short spike in the plan).
2. How reliable log-based URL detection is across Vite, Next.js, Expo and others (resolved by testing against captured real output).
