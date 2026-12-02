# R12A: Existing screen visual consistency

## What changed

- Standardized fixed-size action controls and aligned Projects, Add Project, and Project Detail/Logs with local references 01/02/03/04/08.
- Corrected the Projects Open control to one accessible button with a decorative chevron; sidebar navigation returns from Detail.
- Matched the Add Project setup layout and detail/log panels, retaining approved Open and automatic-log controls.

## Why it is built this way

Shared fixed action slots prevent label changes from shifting nearby controls. Local PNG exports supplied the visual reference because live Figma retrieval was rate-limited. This is measured alignment, not a claim of pixel-perfect parity.

## Tests by task: what they prove, and what they do NOT prove

- **12A.1:** Browser measurements at 720×480, 1100×720, and 1440×900 confirmed fixed 72 px detail Start/Stop controls and no horizontal page overflow. Project and log action slots also remained fixed. This does not establish native window-chrome parity.
- **12A.2:** All three sizes checked populated and empty Projects states, a single accessible Open/chevron control, and sidebar return navigation. No horizontal page overflow.
- **12A.3:** Browser checks covered setup at all three sizes, detected-row editing, and Ctrl+K. At 1440×900 the folder card began at x=128, y=227, size 1272×112; the first setup card began at y=437 and its command column at x=602.
- **12A.4:** At 1440×900 the detail stats panel measured x=128, y=219, 1272×92; table x=129, y=379, height 144; log panel x=128, y=546, 1272×296; output y=677, height 164. Browser checks covered selected-instance logs and layout.
- **12A.5:** All five browser fixture states were checked at 720×480, 1100×720, and 1440×900: no horizontal page overflow, fixed footer, and toolbar wrapping at 720 without clipping. The empty panel at 1440×900 measured x=128, y=224, 1272×546. Native WebView2 with the R12 helper confirmed helper output and selected-log switching/clear behavior.

The locked workspace suite passed all 217 tests. Formatting, strict Clippy, the locked Rust 1.90 all-target check, frontend build, and Tauri no-bundle release build passed. These checks do not prove pixel-perfect parity or every display scale.

## Red evidence by task

- **12A.1:** The detail Start/Stop and Run all/Stop all controls changed width with their labels.
- **12A.2:** Initial browser run exposed two Open buttons per project row.
- **12A.3:** Initial browser measurement found the Add Project shell search at 0×0.
- **12A.4:** Detail content was double-inset (x=168 instead of reference x=128); initial uptime regression compile also reported seven missing `uptime_seconds` field errors.
- **12A.5:** Toolbar/footer clipping and layout offsets were corrected through viewport and reference measurements. Live Figma retrieval was rate-limited.

## Reviewer findings and how each was resolved

Reviews approved after the duplicate Open control, hidden setup search, sizing/alignment issues, and navigation behavior were corrected. Browser review covered the five fixture states at all three window sizes. A dark button treatment was retained for 4.5:1 text contrast. Native window chrome, StackPad labels, actual statuses/paths/live values, and the additional approved Open/automatic-log controls differ from the references; these differences are intentional and are not presented as pixel-perfect matching.

## Manual check

Native WebView2 showed real helper output and selected-log switching/clear behavior. The release smoke test found the Uptime card, started the compiled helper, and confirmed Open log file opened the selected log in the Windows default editor.

## Things to look at first

1. Toolbar wrapping and fixed footer at 720×480.
2. Detail/log panel offsets at 1440×900.
3. Native default-editor behavior.

## Open questions

- Exact typography, all display scale factors, and native chrome parity were not verified.

## Pre-commit cleanup

The Project — Logs export guided the Instances heading, inline description, and table layout. The table uses larger type and taller rows. The empty log message uses the UI font and sits at the center of the output area.

Red: clicks outside project and instance names did nothing, the two explicit Back buttons were missing, and the empty message was 12 px monospace at the top left.

Green: browser checks at 720×480, 1100×720, 1440×900, and 1920×1080 covered Back and focus restoration, full-row and keyboard activation, separate runtime actions, and log filtering from populated to empty and back. A follow-up narrowed the Command column at minimum width so CPU and memory values fit. No horizontal page overflow. Frontend build, all 217 locked Cargo tests, formatting, strict Clippy, and the locked Rust 1.90 all-target check passed. Browser checks used mocked Tauri commands.
