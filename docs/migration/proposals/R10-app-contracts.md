# R10.1: Tauri shell and Projects contracts

Status: proposal for the R10.2 maintainer interface/dependency gate. Contracts
are bounded to the shell and Projects screen (R10); Add Project and detail/log
views remain R11/R12. No implementation or dependency adoption is implied.

## Scope and design

App crate owns the Tauri boundary, serializable view DTOs, application state,
and commands. Core remains Tauri-free. The UI receives snapshots and events,
never core objects or secrets. Figma reference
https://www.figma.com/design/pYiXRRLB1BNOPPlRhdJ3fp/Untitled?node-id=3-208
controls visual fidelity; Qt behavior is the behavioral baseline.
Verified Figma node `3:208` is the `01 Projects` frame at 1440×900 and
includes a `Desktop shell` instance and populated Projects table. Its
decorative “All projects” control adds no behavior. Three action icons do not
change semantic Run/Stop/Delete behavior or fixed action-slot sizing.
The local Figma exports `figma-images/01 Projects.png` and
`figma-images/02 Projects — empty.png` are the visual comparison inputs.
Figma MCP rate-limited live lookup of the empty-state frame; use its local
export for comparison.

The command surface below is only what R10 needs. Commands return explicit
results rather than throwing stringified errors. Internal errors retain typed
sources; frontend-facing errors use stable, secret-free codes and generic
messages. IDs are validated against the current saved project set before
mutation.

## App ownership and session lifetime

Proposed `AppState` owns the Tauri boundary, `ProjectStore`, `LogStore`, and
`Box<dyn ProcessBackend>`. Current `stackpad_core::session::Session<'a>`
borrows `&'a mut ProjectStore` for its entire lifetime, as well as backend and
log store; multiple live sessions cannot borrow one shared store, even behind
a mutex.

The app coordinator owns the metadata store and a registry of project worker
handles. On first Run, a project worker opens its own locked
`ProjectStore::open` on the same path and constructs a local `Session`
borrowing that store and shared backend/log services. The worker owns the
session until removal or shutdown. Multiple workers can retain sessions at
once; no session borrow crosses a worker or Tauri boundary.

R10 has one store writer: the coordinator. Workers use only the session's
launch, stop, and runtime APIs. Launch re-reads metadata from disk via
`ProjectStore::list`; neither `start` nor `run_all` writes project records.
The coordinator serializes mutations with worker launch requests, so
`remove` cannot race an app-initiated start. The store stays locked; runs
without saved overrides can launch, and the core rejects affected instances
without launching them with missing overrides. This does not establish a
vault-sharing contract or permit worker-side project writes in later phases.
No core API change or lifetime extension is needed for R10.

Registry persists across shell view changes and is not keyed to a webview
component. Later R12 extends queries for detail/logs. Main-window close uses
Tauri's close-request lifecycle, not a frontend invoke: prevent new work, stop
sessions/process trees, drain/join event forwarders, then allow close. On stop
error, keep close blocked and report a generic retryable error; never silently
drop ownership while children may run. No close command or global event
carries a project ID. No confirmation dialog or unsaved-draft behavior is
defined here.

## Frontend DTOs

All DTOs derive serde serialization and use camelCase JSON keys. No DTO
contains instance environment values, passphrases, vault keys, encrypted
payloads, or command arguments.

```rust
struct ProjectsSnapshot {
    projects: Vec<ProjectRow>,
    total_count: usize, // unfiltered saved count
    running_count: usize, // running instances across all projects
    cpu_percent: f64, // sum of available running-instance samples; default 0
    memory_bytes: u64, // sum of running-instance working sets
}

struct ProjectRow {
    id: String,
    name: String,
    path: String, // display-only UTF-8 path
    stack_badges: Vec<String>, // unique known stacks in instance order
    instance_names: Vec<String>, // instance order; no launch settings
    instance_count: usize,
    running_count: usize, // Running instances only
    status: ProjectStatus,
    last_run_unix_seconds: Option<i64>, // signed timestamps are valid
}

enum ProjectStatus { Stopped, Starting, Running, Stopping, Failed }

struct CommandError { code: String, message: String }
struct AppEvent {
    kind: AppEventKind,
}
enum AppEventKind { ProjectsInvalidated }
```

Project status reduction matches the existing view model: Running if at least
one instance runs; else Starting if any starts; else Failed if any failed;
else Stopped. Show Stopping while a stop request is pending. Project and
aggregate running counts count Running instances only. Aggregate CPU and
memory cover all projects, not filtered rows. Preserve last-run behavior.

## Commands and events

Register these Tauri commands. Frontend invokes the literal command name;
argument object keys are camelCase.

```text
projects_list() -> Result<ProjectsSnapshot, CommandError>
project_run(project_id: String) -> Result<(), CommandError>
project_stop(project_id: String) -> Result<(), CommandError>
project_remove(project_id: String) -> Result<(), CommandError>
```

`projects_list` loads saved metadata and returns the initial view. Store read
failure returns error without replacing a previously valid UI snapshot.
Run loads the saved project and calls `Session::run_all`; preserve an already
started peer if another instance cannot launch. Stop calls `Session::stop_all`
for that project only. Reject conflicting pending actions and validate IDs.
Remove deletes only the saved entry, never project files. Reject removal while
an instance is Starting/Running, and release the inactive worker only after
successful store removal. Commands wait off the webview thread.

Use `stackpad://app-event` carrying only `ProjectsInvalidated`; publish after
saved-row and visible runtime changes, including independent exits and changed
metrics. The global event has no project ID and carries no log output.
Race-safe reconciliation: subscribe before initial snapshot; allow one list
request at a time and track a dirty bit. Invalidation
sets dirty; if no request is active, start one. On response, apply success,
clear in-flight, then immediately refresh if dirty was set during the request.
On failure retain last good snapshot and show error; retry on next
invalidation or explicit refresh. Ignore stale responses using request
generation. Invoke result is the only action outcome; event is not a duplicate
completion. Internal runtime events remain associated with project and
instance IDs; invalidation is sent after applying the changed projection.

## Shell and Projects behavior

- Window starts on Projects. Sidebar Projects navigation returns to the list;
  top bar provides project search; `Ctrl+K` focuses and selects search text.
- Search is UI-local and case-insensitive over project name, display path, and
  instance names. Keep `total_count` unfiltered; filtering never changes
  backend state or runtime totals.
- Loading, storage error, empty saved-projects, no search matches, and populated
  list are distinct states. Empty state offers Add Project navigation, but
  actual add flow is R11.
- Rows show status, name/path, unique stack badges, instance names/count,
  per-project running count, last run, Run/Stop, and Delete. Match populated
  Figma layout while keeping fixed-size semantic action slots; decorative
  controls/icons add no behavior. Qt enables Run only for projects with
  instances not running/starting/stopping and no pending project action; Stop
  only while running/starting and no pending action. Delete requires UI
  confirmation; Qt rejects when an instance is
  starting/running, then removes saved metadata/settings but keeps project
  files. Reject stale/unknown IDs regardless of UI.
- Status bar displays total running instance count, CPU percent to one decimal,
  memory in MiB to one decimal, and StackPad label.
- Search text, selection, filtering, and view navigation are transient UI
  state; no persistence contract.
- All visible fields are plain text, escaped by the webview; paths are not
  interpreted as HTML. Accessible names identify actions and project rows.

## Errors and secrets

Stable error codes proposed: `store_unavailable`, `project_not_found`,
`project_active`, `action_in_progress`, `no_instances`, `vault_locked`,
`run_failed`, `stop_failed`, `invalid_request`, `shutdown_failed`.
User messages are generic. Do not serialize `Debug` output,
raw OS errors, commands, environment maps, passphrases, vault material, or
process output into command errors/events. Avoid project paths in diagnostic
logs; displaying the saved path in its row is explicitly allowed. Existing
core event/log redaction remains mandatory.

## Verification contract

Rust app tests cover DTO serialization/key casing and secret exclusion; status
reduction/aggregate totals; action eligibility and stale IDs; two active
projects with isolated stops; partial runs with locked overrides; active
removal rejection and preservation of project files; and close lifecycle
stopping sessions and propagating failure.
Use fake `ProcessBackend` and temporary synthetic store data, never real
secrets. Search matching/case folding remain manual UI checks unless a
Rust-side projection is explicitly defined and tested. Core tests remain
Tauri-independent.

Manual Windows/WebView2 checklist: clean MSRV-compatible build and launch;
initial/empty/populated/error states; Ctrl+K and search fields; Run/Stop/Delete
with disposable fixture projects; runtime
totals/status display; close while idle and while a process is active,
confirming no owned child
survives; inspect frontend payloads/logs for secret absence; compare shell and
populated Projects visuals against verified Figma node `3:208` at minimum,
normal, and reference window sizes; use the corresponding local Figma export
for the empty state. No browser UI test dependency is proposed.

## Dependency decision candidates for gate

Reuse approved `serde` 1.x. Proposed direct pins, verified against crates.io
and npm registry metadata on 2026-11-27:

| Package | Pin | Purpose |
|---|---|---|
| `tauri` | `=2.12.7` | Windows webview with `default-features = false`, `wry` and `common-controls-v6`; enable `tauri/custom-protocol` via the app's `custom-protocol` feature for production assets |
| `tauri-build` | `=2.7.6` | Build integration with default JSON configuration support; satisfies Tauri's `^2.7.6` build dependency |
| `@tauri-apps/api` | `2.12.5` | JS invoke and event listener |
| `@tauri-apps/cli` | `2.12.6` | Repeatable desktop dev/build entry point |
| `vite` | `8.4.0` | Plain TypeScript/HTML/CSS dev and build |
| `typescript` | `6.0.3` | Type checking |

Both Rust crates declare MSRV 1.90. Vite's Node range
(`^20.19.0 || >=22.12.0`) includes local Node 24.19.0, which also meets
the CLI and TypeScript minimums. npm 11.17.0, Rust MSVC 1.90.0, and WebView2
are present. Direct metadata is not a lock/build result. After approval,
resolve both lockfiles and verify a locked Windows Rust 1.90 build and a
WebView2 launch before claiming compatibility; return to the gate if the
proposed pins or feature set need changes.

No dialog/opener plugin or browser test runner is needed for R10. Keep
webview permissions limited to the one local main window and the app/event
APIs required by the documented commands; do not expose shell, opener,
filesystem plugins, or commands to remote origins.

## Gate decisions requested

1. Approve/freeze the DTOs, commands/events, per-project session ownership,
   and close lifecycle.
2. Approve the listed pins and limited feature/permission scope, conditional
   on locked Windows/1.90 and WebView2 verification.
