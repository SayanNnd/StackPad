# Proposal 004: Instance settings and restart

Status: maintainer approved for Phase 13.1.

## Existing contracts

The desktop exposes typed Tauri commands using `project_id` and `instance_id`. `AppState` owns project/session coordination. The core `Instance` already stores command executable and arguments, flags, working folder, and optional manual URL; schema-1 project metadata persists these fields. Environment overrides are encrypted separately. Session already exposes start, stop, and restart; ADR-011 governs owned-run cleanup.

This proposal extends desktop IPC and orchestration only. It does not change the core `Instance`/store representation or encrypted override records.

## Proposed IPC

Use serde `rename_all = "camelCase"` for DTO fields, matching existing desktop snapshots. Add `instance_settings_get(project_id, instance_id) -> InstanceSettings`; `InstanceDetail.command` is display-only and cannot preserve argv boundaries. `InstanceSettings` is the shared read/write payload:

- `command`: executable plus `args: Vec<String>` (never shell-split);
- `working_directory`: path;
- `flags: Vec<String>`;
- `manual_url: Option<String>`.

Keep the reference's two-row Command/Working folder and Flags/URL layout. Represent argv and flags literally as one token per editable row/line, with add/remove row controls; labels and layout remain aligned to the reference. The project and instance IDs identify the persisted instance; clients cannot submit IDs in the settings payload. Save updates only these four fields, preserving name, stack, environment overrides, and all other metadata.

Add `instance_settings_save(project_id, instance_id, settings) -> InstanceSettingsSaveResult`, with distinct outcomes `SavedOnly`, `Restarted`, and `SavedButRuntimeError { stage, message }`. No-op returns current settings as `SavedOnly`. Persist via existing `ProjectStore::update_metadata`, constructing metadata-only project data so encrypted records remain untouched. Then coordinate with the current app worker/session and status lock; do not change core contracts unless a separate proposal explicitly identifies that need. For a running instance, stop its owned run and wait for confirmed cleanup before starting exactly one replacement. For idle/stopped instances, persist only and leave them stopped. A known locked-vault launch preflight that requires saved overrides preserves the old running instance and returns a saved-but-not-restarted notice. Stop failure must not claim the old run stopped or start another run.

## Validation and failure behavior

Validate at the IPC/controller boundary and in existing store invariants: nonblank executable; on changed working folder, require an absolute existing directory; preserve compatibility for existing paths and untouched fields. Reject Windows NULs in executable, arguments, flags, path, and URL. Manual URL must use `http`, `https`, or `exp` and have a nonempty host. Keep arguments and flags as literal vectors. Do not impose project-root containment. Validation must not launch a process.

Validation or persistence failure leaves the draft in the UI and the existing run untouched. After persistence, report restart stages accurately: cleanup failure does not assert the run stopped; start failure after confirmed cleanup reports saved settings and failed replacement, then permits retry through normal Start. Never report save failure after metadata was committed.

## UI flow

Use the existing selected-instance inspector, matching the Instance settings frame on the Project Detail page of the [UI reference](../StackPad%20UI.fig): Command/Working folder and Flags/URL rows. The reference footer says changes apply on next start; this proposal intentionally deviates because approved behavior immediately restarts a running instance after Save. An idle instance remains idle. Browser opening remains Phase 13.3 scope.

When switching instances, leaving detail, or quitting with a dirty settings draft, offer **Save**, **Discard**, or **Keep editing**. Keep editing cancels navigation/quit. Discard drops only the draft. Save waits for the result before navigation; validation/persistence errors keep the draft, while saved runtime errors retain stored edits and show the failure. Quit Save semantics match other exits: resolve the save before allowing quit; active-run confirmation remains Phase 13.6.

The app currently intercepts native `CloseRequested` and directly shuts down workers and destroys the window, so a frontend-only dialog cannot guard close. Add the smallest single-main-window handshake: native close emits a close-request event and prevents default; UI resolves dirty-draft Save/Discard/Keep editing and replies once through a typed command; native code allows close only after an affirmative resolution, otherwise keeps the window alive. Coalesce repeated close requests while pending; cancellation clears pending state idempotently. No-dirty close follows the existing Rust shutdown path and still stops owned jobs. Active-run confirmation itself is not part of 13.1.

## Pending and race handling

Serialize settings saves and lifecycle operations per instance through the existing controller/session ownership. Reject or disable a second save while one is pending. A save must use the latest persisted instance identity and must not overwrite fields outside its DTO. If a run exits while Save is pending, persist settings and do not launch a replacement unless the instance was still active when the coordinated operation took ownership. Stop must complete before any restart; stale UI completions must not navigate away from a newer selection.

## Acceptance checks

- Editing each field persists through reload while encrypted overrides and unrelated metadata remain unchanged.
- Invalid input and store failure preserve the draft and leave the current run untouched.
- No-op save has no lifecycle or persistence side effects.
- Saving a running instance waits for owned cleanup, then starts exactly one replacement with saved settings; stopped instances remain stopped.
- Stop/restart errors are distinguishable from save errors; saved settings remain available and retry uses normal Start. Known locked-vault preflight preserves the old run.
- Save/Discard/Keep editing behaves consistently for instance switch, detail exit, and quit, including native close handshake, repeated requests, failure, and pending states.
- Settings layout matches the 1440×900 reference except for the documented next-start footer behavior. Browser action and Expo QR remain out of scope.

## Task 13.1 verification

- Red: the first controller tests failed with missing settings types and methods (E0432/E0433/E0599). Later regressions exposed an idle target starting when only a sibling was running, a malformed URL being accepted, Discard reopening its own dialog, Escape leaving native quit pending, and Discard remaining enabled during Save.
- Green: 267 workspace tests passed, none ignored. Formatting, strict Clippy, Rust 1.90 all-target check, and the Tauri release build passed. Independent controller and UI reviewers approved after fixes.
- Chromium verified literal argument removal, draft preservation, Save/Discard/Keep editing, failure feedback, and in-flight action blocking. At 720×480, 1100×720, and 1440×900, the Save button stayed 146×38 and main content had no horizontal overflow. The shared inspector matches the reference structure; argument and flag disclosures preserve literal values, and the footer reflects immediate restart.
- Native WebView2 checks used a compiled helper process tree: saving ended the old descendant before launching its replacement. Escape and Keep editing preserved a dirty draft; separate Save and Discard quit checks shut down the owned process tree and persisted only the expected settings.
