# Phase 12A: Existing screen visual consistency

## What changed
Standardized fixed-size actions and aligned Projects, Add Project, and Detail/Logs with local visual references.
Corrected single accessible Open action, sidebar navigation, setup layout, detail panels, and selected-instance log presentation.

## Why it is built this way
Fixed action slots prevent label changes from shifting controls. Local image exports supplied reference measurements. This is measured alignment, not pixel-identical parity; native chrome and required product controls remain.

## Tests by task: what they prove, and what they do NOT prove
- Browser checks at 720×480, 1100×720, and 1440×900 covered populated/empty Projects, setup editing, Detail/Logs, and stopped Detail; no horizontal overflow and footer stayed pinned.
- Measurements confirmed action widths, aligned panels, visible setup search, and no clipped controls. Native chrome, all display scales, and exact typography are not established.
- Native WebView2 verified uptime, live helper output, and opening the selected saved log in the default editor.
- Final verification: 217 locked workspace tests, formatting, strict Clippy, locked Rust 1.90 all-target check, frontend build, and release build passed.

## Red evidence by task
- Action controls resized with labels; Projects initially showed duplicate Open buttons.
- Setup search measured 0×0; Detail was double-inset and uptime coverage referenced a missing field.
- Initial visual checks found overlapping/clipped content and toolbar/footer alignment issues.

## Reviewer findings and how each was resolved
Fixed duplicate controls, hidden search, layout offsets, and navigation. Preserved readable contrast and required live controls. Review approved. Follow-up cleanup added full-row/keyboard activation, Back navigation, improved Instances typography, and centered empty-log text; responsive checks and full verification passed.

## Manual check
Native release smoke test verified Uptime, helper output, and opening the selected log in the default editor. Browser checks used mocked app commands and covered four viewport sizes for the cleanup.

## Things to look at first
1. Toolbar wrapping and fixed footer at 720×480
2. Detail/log panel alignment at 1440×900
3. Native window chrome and display scaling

## Open questions
Exact typography, every display scale factor, and native chrome parity remain unverified.
