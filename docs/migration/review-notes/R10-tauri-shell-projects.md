# Phase R10: Tauri shell and Projects

## What changed
R10.1–R10.2 approved the app contracts and pinned Tauri/frontend dependencies.
R10.3–R10.6 built the Tauri shell, themed Projects screen, saved-project rows, and live Run/Stop lifecycle.
R10.7 checked native WebView2 layouts and safe fixture interactions at 720×480, 1100×720, and 1440×900.
Add Project remains disabled; R11 owns that flow.

## Why it is built this way
The app crate owns Tauri commands and UI DTOs; core remains Tauri-independent. Figma local exports define visual comparison, while Qt is the behavioral reference. Project workers own their sessions, allowing independent runs without extending core lifetimes or sharing mutable stores. Delete removes saved metadata only, never project files.

## Tests by task: what they prove, and what they do NOT prove
- **R10.3:** The desktop-window test verifies the native entry opens; app tests and locked Rust checks cover the shell integration. This does not prove visual parity.
- **R10.4–R10.5:** Frontend build and browser preview verify themed controls, layout, and browser Ctrl+K focus/selection. Browser Ctrl+K coverage is separate from native WebView2 interaction; no native Ctrl+K keystroke was sent.
- **R10.6:** Rust tests cover snapshot fields and status/totals, saved metadata actions, isolated project sessions, Run/Stop behavior, and shutdown handling. Runtime tests use a fake backend; native IPC and the compiled helper were exercised in R10.7. JSON casing and secret exclusion are defined by the serialized DTOs but have no dedicated serialization test.
- **R10.7:** Windows UI Automation checked instance-name search, cancelling Delete, Run/Stop against the compiled helper, and closing while it was active; both app and helper exited. It also checked minimum/normal/reference native sizes. This does not establish broad accessibility or behavior on other platforms.
- **Final verification:** 192 workspace tests passed; `cargo fmt --all -- --check`, strict Clippy, and `cargo +1.90.0 check --workspace --locked --all-targets` passed. Frontend and production Tauri builds passed.

## Red evidence by task
- **R10.3:** `desktop_window` failed because the entry point exited with code 0 before opening its main window.
- **R10.4:** Manual inspection found a plain heading without the shared theme or controls.
- **R10.5:** Manual inspection found no Projects sidebar, search, Ctrl+K handling, or status bar.
- **R10.6 metadata:** Tests exposed a missing `stackpad_app` import, then missing row status and error message.
- **R10.6 runtime:** Tests exposed missing Run/Stop APIs, stale `Running` state during blocked Stop, and missing CPU sample aggregation.
- **R10.6 UI:** Manual inspection found no IPC commands, saved rows, filtering, actions, live totals, or close handling.
- **R10.7:** Native captures showed clipped project actions at 720×480 and Retry still visible after successful load.

## Reviewer findings and how each was resolved
Review follow-ups removed startup `expect`, tightened CSP and local event permissions, and corrected action sizing and disabled contrast. Runtime reviews addressed stale events, disconnected workers, pending Stop cleanup, and preserving action/shutdown errors across refreshes. UI reviews added retry/refresh for unavailable snapshots or events. R10.7 fixed the Retry visibility rule and aligned the populated table to Figma's five-column layout. Final Reviewer approved R10.1–R10.7.

## Manual check
Native WebView2 empty and populated captures were taken at 720×480, 1100×720, and 1440×900. Actions and timestamps remained visible; Retry was absent after successful load. A long path ellipsized at minimum size, and a timestamp wrapped at normal size. UI Automation used the safe compiled helper for Run/Stop and active-window close, confirmed both processes exited, and cancelled Delete. Browser-preview Ctrl+K focus and text selection were separately verified in R10.5. Captured files are in the approved scratch location, not the repository.

## Things to look at first (max 3)
1. `app/src/lib.rs`
2. `app/ui/src/main.ts`
3. `app/ui/src/theme.css`

## Open questions
R11 Add Project is disabled and not implemented. No Phase 13 work or quit-confirmation behavior is included; close follows the approved stop-and-join lifecycle without a confirmation dialog.
