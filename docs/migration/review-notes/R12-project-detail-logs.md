# R12: Project detail and logs

## What changed

- Added per-instance start and stop, project details, metrics, ports, and exit status.
- Added bounded per-instance log scrollback, search, errors-only filtering, Clear, follow, and saved-log opening.
- Distinguished failed instances and their selection in the detail view.

## Why it is built this way

Project sessions remain app-owned across navigation; instance actions use the existing project worker so peer runs remain independent. Logs come from redacted session events and have bounded memory retention. Clear affects scrollback, not the saved disk log. Opening a log resolves its path from validated IDs rather than accepting a frontend path. Failed rows retain their error tint while selection uses an underline and `aria-current`, rather than replacing the error tint with the selection background.

## Tests by task: what they prove, and what they do NOT prove

- **R12.1:** Focused tests cover validated instance actions, peer runs, and metrics. Ten focused tests passed. An initial workspace store-schema failure passed in isolation, six parallel repetitions, and a full workspace retry.
- **R12.2:** Tests cover detail data, detected loopback ports, and port clearing on stop. Native UI Automation verified Projects → Detail → Projects via the breadcrumb. Browser preview exercised navigation and project actions at 720×480, 1100×720, and 1440×900 without horizontal overflow. The sidebar button did not navigate from Detail; track it in the final shell visual pass.
- **R12.3:** Tests cover per-instance scrollback, search, errors-only filtering, and Clear. Retention is limited to 2,000 lines and 2 MiB of text; Clear leaves the disk log byte-for-byte unchanged.
- **R12.4:** Tests cover validated selected-instance log path resolution and error handling. Windows WebView2 showed real helper output, instance switching, and Open availability after Clear. Browser checks covered search, Errors only, Clear, and Open IPC containing only instance identifiers. They did not verify opening an actual default editor.
- **R12.5:** Backend characterization covers one unexpected exit with code 3 and an error log while its peer remains running and clean. Browser checks covered filtering, errors, and recovery: healthy rows were transparent, failed rows `#2c202c`, the failed inspector showed code 3, and switching to the healthy instance left zero error-tinted rows.

Final verification: 216 locked workspace tests passed, along with formatting, strict Clippy, and the frontend build. The locked Rust 1.90 check and no-bundle release build passed earlier in R12.4. These checks do not establish pixel-perfect visual parity; R12A remains pending.

## Red evidence by task

- **R12.1:** `cargo test -p stackpad-app --test runtime_sessions --locked` failed with eight `E0599` errors for missing `AppState::instance_start` and `instance_stop`.
- **R12.2:** Three `E0599` errors reported missing `AppState::project_detail`. A follow-up port test timed out until a test-held sender was corrected.
- **R12.3:** Eleven `E0599` errors reported missing `instance_logs` and `clear_instance_logs`. The byte-limit test initially timed out polling full snapshots; it was changed to wait for filtered markers with a bounded deadline.
- **R12.4:** Six `E0599` errors reported missing `instance_log_path`; browser inspection also found neither Search logs nor Open log file.
- **R12.5:** Backend characterization already passed. Browser Red showed the focused row with a blue background instead of the reference failure tint.

## Reviewer findings and how each was resolved

R12.1–4 reviews approved after corrections recorded in `docs/migration/MIGRATION_PROGRESS.md`, including bounded waits and preserving backend, refresh, and navigation errors. For R12.5, the reviewer requested a distinct selected-failed state and appropriate selection semantics. The selected row now uses an underline and `aria-current` while retaining its failure tint; review approved.

## Manual check

Open a project with multiple instances. Start and stop one without disturbing its peer; inspect status, metrics, ports, and exit code. Select each instance and check logs, search, Errors only, Clear, follow, and Open availability after Clear. Check that a failed selected row remains visibly failed and selected, and that switching to a healthy instance removes the error tint. Verify actual default-editor opening separately.

## Things to look at first

1. Per-instance actions and peer isolation.
2. Scrollback retention, Clear, and validated saved-log opening.
3. Failed-row tint and selection semantics.

## Open questions

- R12A's requested 1:1 visual work remains pending, including the final shell visual pass and the Detail sidebar navigation issue.
- Actual opening in the default editor was not verified.
