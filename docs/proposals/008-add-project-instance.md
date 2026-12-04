# Proposal 008: Add instance from project screen

Status: maintainer approved for Phase 13.5.

## Scope

Add a runnable instance to an existing project from Project Detail. Reuse Add Project's folder detection, editable suggestion/custom-instance draft, validation, and visual patterns; save one selected instance without creating another project. A user may add a second instance whose working directory equals the existing instance's folder. Do not deduplicate by root, working folder, command, or stack. Keep existing projects and instances unchanged.

## Existing contracts

`ProjectDraft` and `InstanceDraft` carry folder, editable command, arguments, stack, and selection. `detect_project` validates a folder and calls `Detector::suggest_instances`. `AppState::project_add` validates selected drafts, allocates project and instance IDs, and persists metadata through `ProjectStore::add_metadata`.

`ProjectStore::add_instance_metadata(project_id, instance)` already appends a metadata-only instance, rejects duplicate IDs, and preserves encrypted environment records. `Session` snapshots project instances and initializes its status map at construction; `start` and `stop` reject IDs absent from that snapshot. The desktop worker is lazy per project and may remain alive while sibling instances run.

## Proposed controller and IPC

Keep `detect_project(folder)` and `add_project_pick_folder` unchanged. Add `AppState::project_instance_add(project_id, draft) -> Result<InstanceId, AddProjectError>` and typed Tauri command `project_instance_add(project_id, draft) -> Result<String, AddProjectError>`. The payload is an existing `InstanceDraft`; clients cannot submit project or instance IDs. Require `selected == true`, validate name, working directory, and command with the existing Add Project rules, and parse `edited_command` with the existing literal command parser. Preserve current stack, args, and name rules.

Allocate one fresh instance ID, checking against that project's stored IDs; never derive identity from folder or command. Construct only that instance with empty flags/environment and no manual URL, then append it with existing `ProjectStore::add_instance_metadata`. No project ID, project root, schema, or vault-format changes. Existing independently saved projects with the same root remain allowed as well.

If a worker for the project already exists, send a serialized `WorkerCommand::AddInstance(instance, reply)` and wait for acknowledgement before reporting success. Handle it on the worker thread by adding the instance to the existing `Session` project snapshot and initializing its status as Idle; initialize matching `WorkerView` entries as needed. Ensure command ordering means a later start sees the instance, while running peers retain their current handles, status, logs, URL scanners, and launch environment. If no worker exists, metadata alone suffices; the normal lazy worker loads the updated project on its next start. A store write followed by worker synchronization failure must not report a clean success: return a distinct error and leave durable metadata intact so reload/retry can reconcile it. Serialize the operation with existing project operations.

Expose the Tauri command in the invoke handler. Add an **Add instance** action in Project Detail. It opens the existing picker/detection draft for the selected project's root, supports detected and custom commands, and saves exactly one selected draft through the new command. On success refresh detail and project snapshots, select the new instance, and leave all peers running. On cancel/error preserve screen state and report the error.

## Acceptance checks

- Detected and custom instances can be appended to an existing project; saved fields and unique ID survive reload.
- A second instance may use the same working folder, command, and stack as an existing instance; both IDs remain distinct and both appear in Detail.
- Adding an instance does not create a second project, rewrite existing settings, or alter vault ciphertext, including with a locked vault.
- With sibling instances running, adding leaves their runs untouched; the new instance appears Idle and can be started/stopped normally in the same live worker.
- A worker-sync failure is surfaced without claiming success; durable metadata remains recoverable and a later project reload shows the saved instance.
- Invalid/empty drafts and store failure add nothing; command parsing, naming uniqueness, and folder errors match Add Project behavior.
- Cancel, selection, validation feedback, detail refresh, and UI fit/accessibility work at reference, normal, and minimum window sizes.

## Task 13.5 verification

- Red: both new integration targets failed with E0599 for missing `AppState::project_instance_add`.
- Green: 288 workspace tests passed, none ignored. Formatting, strict Clippy, Rust 1.90 all-target check, and the Tauri release build passed. Independent review approved. Tests cover same-folder reload, invalid drafts, locked ciphertext preservation, and adding, starting, and stopping a new instance without touching its running sibling.
- Headless WebView2: the form detected the project root, canceled back to Detail, then saved a second instance from the same folder with a distinct ID. Reference, normal, and minimum captures show the reused Add Project layout with single selection; the minimum window scrolls to the Save button.
