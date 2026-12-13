# Proposal 005: Environment tab and vault controls

Status: maintainer approved for Phase 13.2, including the targeted store and launch resolver interfaces. Environment edits apply on the next launch.

## Existing contracts and constraints

Schema-1 `ProjectStore` already separates readable project/instance metadata from encrypted per-instance environment records. `ProjectSummary` exposes only `has_saved_overrides`; `list_unlocked` decrypts values after passphrase verification. The vault uses Argon2id and XChaCha20-Poly1305 and zeroizes store key material on lock/drop. `update_metadata` preserves encrypted records. No schema migration or dependency is proposed.

`AppState` currently owns one metadata `ProjectStore`, while every project worker opens a distinct locked `ProjectStore` and owns its `Session`. A passphrase sent to the metadata store would not unlock workers; independent stores also make a shared unlocked state unsafe and confusing. The vault key/passphrase must not be copied into workers or retained by the controller. Core remains UI-free. Proposal 004's instance-settings saves immediately restart a running process; Phase 13.2 must not implicitly inherit that behavior for environment saves.

## Proposed controller/IPC contract

Add typed desktop operations, all identified by `project_id` and `instance_id` where applicable:

- `vault_get_state() -> VaultState { configured, unlocked }`: metadata and current process-wide vault state only; never passphrase, key, names of secret keys, or values.
- `vault_unlock(passphrase) -> VaultState`: accept passphrase transiently, verify/create vault using the existing store contract, then discard/zeroize the input buffer as far as Rust ownership permits. First unlock on a new vault initializes the existing vault format. Failed authentication leaves vault locked and returns a stable error code, not the passphrase or crypto details.
- `vault_lock() -> VaultState`: lock vault and clear all UI-held environment values. Does not stop or mutate already-running instances/process environments.
- `instance_environment_list(project_id, instance_id) -> Vec<String>`: require unlocked vault; return names only.
- `instance_environment_reveal(project_id, instance_id, key) -> String`: require unlocked vault; return only the requested value to this direct caller.
- `instance_environment_save(project_id, instance_id, changes) -> EnvironmentSaveResult`: require unlocked vault; validate and atomically apply explicit set/remove changes to that instance's encrypted overrides. Omitted keys stay unchanged. Preserve metadata and other instances' encrypted records.
- `instance_start` checks the selected instance before starting it. Desktop `project_run` preflights the whole set it is about to start: if any selected instance requires saved overrides while locked, return `vault_locked` before starting any of that set. Leave already-running instances alone. Core/CLI launch behavior is unchanged.

Changes are typed `Set { key, value }` or `Remove { key }` operations. Reject empty names, names containing `=` or NUL, values containing NUL, and duplicate keys under Windows case-insensitive comparison. Preserve values literally, including empty strings, spaces and `=`. Validate in the trusted controller/core. Avoid returning full `Project` or `Instance` DTOs.

### Shared access decision

Preferred option: use the app-owned, serialized `ProjectStore` as the only holder of unlocked vault state. Approve two narrow core seams: targeted reads and an atomic update of one instance's encrypted environment; and a Session launch resolver used at start time to obtain that instance's saved configuration through the same store. Existing `ProjectStore::update` rebuilds all environment records for a project, and Session's current start reads through its private worker store, so neither can meet this contract as-is. Preserve existing constructors and behavior for core/CLI callers. The desktop resolver hands the launch configuration only to the existing Session start and redaction path; it does not copy the vault key or passphrase to workers. Validate this design with a controller test before wiring IPC.

Alternative: send an unlock command to every worker and keep independent keys in every worker store. Rejected: worker creation/removal races can leave inconsistent lock state, multiply key copies and lifetimes, and complicate quit/failure handling. Maintainer approval covers the targeted store and launch resolver seams above, without a general store/session rewrite.

Launch integration must not place plaintext overrides in session snapshots, worker commands, event payloads, logs, diagnostics, errors, persisted metadata, or telemetry. Preferred coordinator should provide the environment only transiently to the existing session start path, with secret-bearing temporary data wiped on drop where supported. Existing session log redaction remains defense in depth, not authorization to log values.

## UI behavior

Use the selected-instance inspector and the Environment page of the [UI reference](../StackPad%20UI.fig). Show masked rows with an eye toggle; each reveal fetches only that value. Hiding drops that reveal's plaintext from UI state; locking or leaving the current instance clears all reveal state and resolved drafts. Send only explicit changes; mask text and untouched rows never become submitted values. Use the unsaved-draft guard before any UI action that would discard edits.

Unlock is on demand, prompted only when reading/changing values or when launch preflight requires saved overrides. Failed unlock keeps the editor closed, clears passphrase input, leaves vault locked, and permits retry without discarding unrelated metadata. Save/remove failures retain the draft but never expose values in errors. Lock is explicit; app exit always locks. Locking must not affect running processes, their inherited environment, or project metadata.

Serialize vault operations with launch and environment saves. Reject or disable overlapping unlock/lock/save/reveal operations; invalidate stale command completions after lock, project/instance switch, or app shutdown. Lock during pending retrieval/save must not leave values visible; report whether a write committed without echoing entries. On quit, resolve any dirty environment draft before shutdown using Save / Discard / Keep editing semantics consistent with 13.1; app shutdown then locks the vault. Failed unlock, canceled quit, repeated lock, and worker creation/removal must be idempotent and race-safe.

Environment changes apply on the next launch by default. Do not immediately restart an active instance: Phase 13.2 explicitly says locking leaves active processes alone, but does not specify save/restart semantics; Proposal 004's immediate settings restart is specific to command/cwd/flags/URL. If maintainer wants an explicit restart action or environment-save restart, decide and approve separately. Default save leaves the current run and its inherited values unchanged; next start uses saved overrides.

## Acceptance checks

- Existing schema-1 stores open unchanged; metadata and encrypted records survive metadata edits and unrelated environment save/remove.
- Metadata/state reads while locked reveal only configured/unlocked status and saved-override presence; no key names or values leak.
- Correct passphrase unlocks; wrong passphrase leaves vault locked, exposes stable error only, and does not poison later retry.
- List returns names only after unlock. Reveal returns one value after explicit activation. Hiding, locking, selection change, and app exit clear applicable plaintext from UI state; stale responses never repopulate it.
- Untouched sentinels never reach IPC/storage as values; editing one row preserves untouched encrypted values exactly.
- Save/remove require unlock, validate boundary input, affect only the selected instance, and persist across restart without plaintext appearing in store metadata, logs, test output, errors, events, diagnostics, or telemetry.
- Locked launch requiring saved overrides fails preflight without disturbing an existing run; unlocked launch receives expected overrides. Instances without saved overrides retain existing locked-vault launch behavior.
- Explicit lock clears coordinator key/material and UI plaintext, while project metadata and running instances remain available/running; app exit locks even with no workers or after worker shutdown failure.
- Concurrent unlock/lock/save/reveal/start, worker creation/removal, stale UI responses, and quit while dirty have deterministic serialized outcomes; no stale response repopulates locked UI.
- Environment save does not restart a running instance; after stop/relaunch, new environment applies. Any alternate restart behavior requires separate maintainer decision.
- Environment tab matches local reference layout at 1440×900 and minimum/normal sizes; export UI remains out of scope.

## Task 13.2 verification

- Red: targeted storage tests failed on missing methods (E0432/E0599). Desktop tests then failed on missing controller methods (E0599). A later authenticated-record corruption test failed because Run all launched an earlier peer before discovering the unreadable record.
- Green: 275 workspace tests passed, none ignored. Formatting, strict Clippy, the Rust 1.90 all-target check, and the Tauri release build passed. Independent store, controller, and UI reviewers approved. The controller prepares all eligible launches before starting any and prepares a settings replacement before stopping an existing run. Tests distinguish a launch with updated overrides from one with old overrides, verify locking leaves an active instance running, and check that other encrypted records are unchanged.
- Native WebView2 via headless `agent-desktop`: an isolated project unlocked, saved an encrypted override, and revealed and hid one value. Starting the saved instance while locked prompted for its passphrase before spawning the compiled helper. The running instance remained shown as running after explicit lock. Native screenshots were captured at minimum, normal, and reference window sizes. The Environment inspector follows the reference's masked rows and action slots; lock and Save are added for the approved vault flow. The smallest window scrolls vertically.
- `agent-desktop` graceful-close verification timed out on a minimized test window; its headless policy blocked restoring the window. No headed or forced close was used.
