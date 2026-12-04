# Phase 13A: Pre-MVP cleanup

## What changed
- Added single-folder drag-and-drop to Add Project, custom native window controls, and App Settings for the default browse folder and logs-folder action.
- Made UI sizing responsive across minimum, normal, and maximized windows.
- Made Environment visibility depend on marker files in the selected instance's working folder, without reading values or removing saved overrides.

## Why it is built this way
The existing folder detection, controller, native window, and theme remain the sources of behavior; additions reuse those seams rather than duplicating validation or lifecycle logic. Environment availability checks only marker presence in the instance working directory, so a project-root file cannot expose another instance's Environment tab.

## Tests by task: what they prove, and what they do NOT prove
- **13A.1:** three detector integration tests cover single-folder parity and rejection of files and multiple items. The browser checked edited drafts and stale drop responses. Headless WebView2 injected a drop payload into the registered listener and exercised actual Rust IPC. It does not prove a physical Explorer drag.
- **13A.2:** the native integration test asserts the maximize hit region. The headless WebView2 check also probed the resize border and verified keyboard access, minimize, maximize/restore, close confirmation, and owned-process cleanup. These checks do not prove physical Snap Layout hover, resize drag, or an OS DPI change.
- **13A.3:** controller tests cover settings save/reopen/clear, invalid input preserving saved state, and the configured logs-folder opener. Native WebView2 verified settings rendering and clearing. The chooser was not driven and Explorer was not launched.
- **13A.4:** browser checks passed 32 screen/state/size configurations; native WebView2 verified six screens/tabs at minimum, normal, reference, and maximized sizes. Fixed controls remained stable and content did not overflow horizontally. It does not prove behavior on every display or DPI configuration.
- **13A.5:** tests cover marker-file availability by instance working directory, including root, peer example, absent marker, and a directory named `.env`. Native WebView2 confirmed visibility and fallback behavior; an existing saved vault override still prompted for unlock when launching the hidden instance. No real secrets were used.

## Red evidence by task
- **13A.1:** integration test failed with E0432: `no detect_dropped_project in the root`.
- **13A.2:** corrected native hit-test failed: expected `HTMAXBUTTON` (9), got `HTCLIENT` (1). The initial probe was invalid because it normalized Win32 coordinates; the corrected probe used signed screen pixels at window DPI.
- **13A.3:** tests failed with E0599 for missing `app_settings_get`, `app_settings_set_default_add_project_folder`, and `open_logs_folder`.
- **13A.4:** the browser exercised eight states at four sizes; three scaling assertions failed because base text, heading, and Add Project button height stayed fixed. Native baseline also failed `maxFont > minFont`.
- **13A.5:** targeted test failed with E0609: `InstanceDetail` had no `environment_available` field. Native pre-change check also timed out waiting for Environment to hide when switching to an instance without a marker.

## Reviewer findings and how each was resolved
- **13A.1:** review found stale picker/drop/save interleavings, edited-draft overwrite risk, overly broad drop scope, and silent multi-item rejection. These were corrected; rendered review also found and resolved folder-card overlap. Behavior and layout reviewers approved.
- **13A.2:** review found CSS/Win32 scale assumptions. Bounds now use WebView device-pixel ratio and validate against native size; topbar space is reserved at minimum size and resize regions are disabled when maximized. Reviewer approved.
- **13A.3:** review found settings writes racing through one temporary path, malformed settings being ignored, and competing UI operations. These were corrected; screenshot review found and resolved duplicate Projects rendering. Final reviewer approved.
- **13A.4:** review requested compact sizing as well as maximized enlargement. Shared sizing tokens now cover both; the caption hit-test probe was made per-monitor aware and bounded without changing the required native hit region. Reviewer approved.
- **13A.5:** reviewer approved the final implementation. No unresolved findings.

## Manual check
Headless native WebView2 checks used synthetic projects, settings, and process helpers. Folder drop used an injected Tauri event payload; settings log opening used an injected opener. Caption hit regions and keyboard quit guard were verified. Screenshots were captured at 720×480, 1100×720, 1440×900, and, where applicable, the actual maximized viewport (1920×1199). No physical Explorer drag, native chooser interaction, Explorer launch, physical Snap Layout hover/resize gesture, or OS DPI change was performed.

## Things to look at first
- `app/src/main.rs`: native window controls and settings integration.
- `app/src/lib.rs` and `app/tests/`: controller behavior and regression coverage.
- `app/ui/src/main.ts` and `app/ui/src/theme.css`: responsive UI, drop handling, and Environment visibility.

## Open questions
None for this phase. Physical Explorer drag, chooser interaction, Snap Layout hover/resize, and OS DPI change remain unverified.

## Verification
- Final workspace: 306 tests passed, none ignored.
- `cargo fmt --all -- --check`, strict Clippy, Rust 1.90 all-target check, and Tauri release build passed.

## Maintainer follow-up
- Follow-up requests: center the full-width search, distinguish the restore glyph, allow titlebar dragging, make project rows one-click, refine Settings gear/spacing, and clean up the Environment toolbar with masked monospace fields.
- Red checks measured off-center search at 720, 1100, and 1920 widths; a live project snapshot arriving between pointer-down and pointer-up consumed the row click; Environment copy and geometry assertions failed.
- Browser checks passed. Native release WebView2 verified search centering at 720, 1100, 1440, and maximized sizes; the distinct restore glyph; synthetic drag-handler activation only from titlebar/wordmark; one-click rows; 24px Settings spacing; and native caption actions.
- Phase-end `agent-desktop` inspection covered Projects, Settings, and Environment screenshots. Headless mode did not exercise a physical titlebar drag gesture.
- Visual verification caught Add variable overlapping the first environment row when Unlock was hidden. The button now stays in normal layout flow; native checks confirmed clear separation at 720×480, 1100×720, and 1440×900.
- Further polish moved Add below the rows; reveal updates the same input with focus retained, while Hide clears the saved-only value. Native Red reproduced detached input and focus loss; final headless WebView2 passed same-element keyboard reveal/hide, retained focus, and empty masked saved input. `agent-desktop` Environment and Settings screenshots were inspected. Settings gear center is closed and centered; symmetry refinement remains in progress.
