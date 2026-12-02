# Project Brief: StackPad

StackPad starts, watches, and stops the parts of a local development project from one desktop window. A project with a frontend and an API can run both with one action, without reopening a set of terminals.

## 1. Project model

A **project** has a root folder and one or more runnable **instances**. An instance has its own name, working folder, command, flags, environment overrides, optional manual URL, and logs. Two instances can share a folder and keep independent settings.

## 2. Workflow

Select a folder; StackPad proposes runnable instances for Node, Vite, and Expo. Edit or deselect suggestions, or add a custom command. Save the project, then run or stop all instances together or act on one at a time. A failed instance leaves peers running.

## 3. Screens and roadmap

- **Projects:** saved projects, stack badges, instance counts, last run, and Run/Stop, Open, and Delete actions. Search matches project names, paths, and instance names.
- **Add Project:** native folder picker, editable detected setup, custom instances, and inline validation.
- **Project Detail:** project status, uptime, resource totals, instance rows, and one selected-instance Logs panel. Logs can be searched, filtered to errors, cleared from the viewer, followed, or opened from disk.
- **Planned MVP:** Cargo detection, instance settings, vault controls, browser and Expo QR actions, adding instances from Detail, quit confirmation, and desktop polish. See [PLAN.md](PLAN.md) for sequencing.

## 4. Visual direction

Dark navy surfaces, thin borders, rounded panels, and one blue accent. Use status colors for state and monospace for logs. Keep the sidebar, top search, and bottom runtime totals consistent across screens. Buttons in a shared action slot retain their size when their labels change.

Use the [design reference](https://www.figma.com/design/pYiXRRLB1BNOPPlRhdJ3fp/Untitled?node-id=3-208) at 1440×900 for alignment. Keep controls readable and usable at minimum and normal window sizes.

## 5. Technical direction

Rust 2024 with MSRV 1.90, Cargo, and Tauri v2 with TypeScript, HTML, CSS, and Vite. Target Windows 10/11 x64 first; a later Linux backend implements the same process trait. Core owns stack detection, process trees, storage, logs, URL scanning, classification, and session events, independently of the desktop app. The CLI exercises core without a webview.

Each Windows instance runs in a separate kill-on-close Job Object. [ADR-011](docs/adr/011-windows-graceful-stop.md) defines targeted graceful stop and the bounded fallback. Closing the app stops its owned runs; a confirmation dialog for active instances is planned.

Project metadata lives in `%APPDATA%\stackpad\projects.json`. Saved logs are per instance and capped at 20 MB. Nonzero exit means Failed unless the run was intentionally stopped. Error-looking lines are highlighted separately from process state.

## 6. Public sharing

Public sharing is post-MVP and off by default. Exposing a local dev server requires an explicit action, a clear access warning, one-click stop, and a separate security review.

## 7. Secrets

One user-chosen passphrase encrypts all saved environment override values. Project metadata stays readable. Commands, flags, and URLs are outside vault protection. StackPad does not store the passphrase or send it to a service; encrypted backups can be restored with the same passphrase.

A locked vault prevents launches that need its saved overrides. It does not prevent reading project metadata or running instances without saved overrides. Running processes retain their launch environment. Values are masked by default when vault controls are added and must stay out of logs and diagnostics.

Named profiles and `.env` onboarding are post-MVP. Read `.env.example` only as a template; never apply example values. Import an existing `.env` only with consent and leave it unchanged. Explicit creation will warn that the file is plaintext and must never overwrite a file.

## 8. Working on StackPad

See [AGENTS.md](AGENTS.md) for phase approval, frozen contracts, test-first implementation, independent review, and maintainer-only commits.
