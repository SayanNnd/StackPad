# Proposal 004: Qt view-model contracts

Status: approved at the Phase 10 interface gate. The Phase 11 locked-save
choice below remains separate; approval does not change a frozen core contract.

Scope: C++/QML-facing contracts for Phases 10–13. These contracts adapt the
approved core interfaces; they do not change them. Phase 13A is context only:
App Settings, folder drop, and custom window controls are not part of these
screens or view-models.

## Shared rules

- `main.cpp` owns `ProjectStore`, `ProcessBackend`, `LogStore`, and the
  application-level session registry. A session belongs to its project ID,
  not to a page or view-model. Screens/view-models may come and go without
  stopping runs. On app shutdown, stop sessions and drain callbacks before
  destroying their services.
- The app serializes every call to the shared `ProjectStore`. It calls all
  public methods on a given `Session` from that session's single owner thread.
  Session calls may block, so the owner thread need not be the GUI thread.
- View-models are `QObject`s exposed to QML. QML reads `Q_PROPERTY` values and
  invokes `Q_INVOKABLE` actions; property changes emit the corresponding
  `NOTIFY` signal. Collections are exposed as `QAbstractListModel` roles, not
  copied into QML-managed state. Keep layout and formatting in QML.
- Core calls that may block or emit events run outside the GUI thread. Copy
  core event payloads while valid, then queue them to the owning view-model
  with a queued Qt invocation. Only the GUI thread mutates view-model state
  or emits its signals. Never call back into a session from its event callback.
  Marshal action results to the GUI thread too. Callback captures belong to
  app-owned state whose lifetime extends through Session teardown; never
  capture a page or view-model. Drain callbacks before destroying that state.
- Fallible actions expose `busy`, `errorText` (empty when no current error),
  and an action-completion signal. Errors are user-readable, non-secret
  summaries; do not include environment values or passphrases. Empty data is
  an empty model/list, not a fabricated row. Loading and error states remain
  distinguishable from valid empty states.
- Phase 10 CMake exposes an opt-in GUI target. With it enabled, Qt 6.11+
  Core, Gui, Quick, and Test are required; core and CLI remain buildable and
  linkable without Qt.

## Phase 10: shell and Projects

`ProjectListViewModel` owns a read-only projection of `ProjectStore`, refreshed
at startup and after successful store mutations. Roles: `projectId`, `name`,
`path`, `stackBadges`, `instanceCount`, `status`, `lastRun`, `runningCount`,
`cpuPercent`, and `memoryBytes`. `lastRun` is absent when the stored
`Project::lastRun` is absent. Phase 10 has no live sessions, so status is
stopped/idle. The footer displays literal zero running instances, CPU, and
memory; these are current-runtime aggregates, not historical data. Row
actions `run` and `stop` are present but disabled until Phase 12.

Properties: `projects` (model), `searchText`, `busy`, `errorText`, and
`selectedProjectId`. Search is one top-bar field, focused by Ctrl+K; it filters
project name, project path, and instance name. It does not create a second
search field or table dropdown. Signals: `projectsChanged`,
`searchTextChanged`, `selectedProjectIdChanged`, `errorTextChanged`, and
`projectSelected(projectId)`. Actions: `refresh()` and `removeProject(id)`.
Removal requires explicit confirmation in the UI and deletes only the saved
project entry—including app-saved settings and overrides—through
`ProjectStore::remove`; it never deletes project files. Distinguish a store
with no projects from a nonempty store whose current search has no matches.
The Projects screen keeps populated and empty states on the same screen;
Projects is the only Phase 10 sidebar destination. Add Project is visible but
disabled until Phase 11.

The shell owns navigation and the single search field. Native Windows title
bar/window controls remain in use. No App Settings destination or
custom window-control contract is introduced here.

## Phase 11: Add Project

`AddProjectViewModel` owns an unsaved draft only. Properties: `folder`,
`instances` (editable draft model), `busy`, `errorText`, and `validationErrors`.
Instance roles: `instanceId` (draft IDs assigned before saving), `name`,
`workingDir`, `stack`, `command`, and `selected`. Actions: `chooseFolder()`,
`setFolder(path)`, `addCustomInstance()`, `save()`, and
`cancel()`. Signals: `folderChanged`, `instancesChanged`,
`validationErrorsChanged`, `busyChanged`, `errorTextChanged`,
`saved(projectId)`, and `cancelled()`.

Setting a folder runs `Detector::suggestInstances` off the GUI thread.
Unrecognized/unreadable folders and folders with no runnable suggestions
produce a usable empty draft plus a visible error or empty-state message;
they do not create a project. Detection results are editable. Save validates
existing folder, at least one selected instance, and unique nonempty names.
Validation errors are inline and keyed to the affected field/form. Draft has
no environment editor. Failed detection or save preserves the draft and does
not mutate stored projects.

**Maintainer decision required before Phase 11 implementation:** the current
store contract cannot atomically add a project with instances while locked:
`add` requires unlock, `addMetadata` only accepts a project with no instances,
and `addInstanceMetadata` writes one instance at a time. Do not combine these
operations as a partial multi-write or implicitly change vault state. Choose
either (A) separately approve a narrow core proposal for atomic, locked,
metadata-only project-plus-instances add, or (B) require explicit setup/unlock
during Phase 11, moving vault UX earlier. This decision does not block Phase
10.

## Phase 12: Project detail and logs

`ProjectViewModel` is bound to one project ID and the app-owned session
registry. It exposes project name/status, instance model, aggregate runtime
metrics, `busy`, and `errorText`. Instance roles include `instanceId`, `name`,
`stack`, `command`, `state`, `browserUrl`, `expoUrl`, `cpuPercent`,
`memoryBytes`, and `logPath`. Unavailable URLs, metrics, and log paths are
absent; stopped or never-started instances do not imply metrics. Actions:
`runAll()`, `stopAll()`, `startInstance(id)`, `stopInstance(id)`,
`restartInstance(id)`, and `openLog(id)`. Signals report property/model
changes, action errors, and `logOpenRequested(path)`. Batch errors do not hide
successful per-instance state transitions; failures are shown on the affected
instance only.

`LogViewModel` binds to project and instance IDs, not a widget. It exposes a
bounded scrollback model with roles `timestamp`, `stream`, `text`, and
`errorLooking`; properties `searchText`, `errorsOnly`, and `autoScroll`.
Actions: `clear()`, `setSearchText(text)`, `setErrorsOnly(bool)`,
`setAutoScroll(bool)`. New session events append in arrival order; clear only
clears the in-memory view and never deletes the saved log. Search/filter affect
visible rows, not the underlying session/log file. Saved-log open uses
`Session::logPath`; absent path or open failure reports an error while live
output remains available. Split view creates two log view-model instances
over the same session, each with independent filters and scroll state.

Session callback events may arrive on worker threads. App-owned callback state
copies each event and queues it to the GUI-thread view-model; state, log, URL,
and warning updates then emit normal Qt property/model signals. Metrics are
read by sampling `Session::metrics` on that Session's owner thread and
marshaled to the GUI thread; they are not `SessionEvent` payloads. Callback
state remains valid through Session teardown. Starting/stopping view-models
does not transfer session ownership.

## Phase 13: instance settings, environment, browser and quit

Settings are instance-scoped within Project Detail. `InstanceSettingsViewModel`
exposes editable `name`, `workingDir`, `command`, `flags`, `manualUrl`, plus
`busy` and `errorText`; `save()` calls `Session::updateInstance` (or the
store's matching update path when no session exists). Persist first; failed
save retains the current persisted settings and reports the error. Running
instances continue with their current launch settings until next start, per
the core contract.

`EnvironmentViewModel` exposes environment key names and masked values by
default, `isUnlocked`, and `busy`/`errorText`. Actions: `unlock(passphrase)`,
`lock()`, `setValue(key,value)`, `removeValue(key)`, and explicit
`reveal(key,bool)`. Never place passphrases or plaintext values in error text,
logs, signals, diagnostics, or persisted UI state. Clear revealed values on
lock and view-model teardown. While locked, metadata remains accessible;
launches requiring saved overrides are blocked with an explicit unlock
request, while launches not requiring them remain allowed. Locking does not
alter running process environments. Vault unlock/authentication failures are
distinguished from generic storage errors without disclosing secrets.

Browser action opens only the current detected/manual browser URL via the
platform URL opener; no URL means disabled. Expo state displays the `exp://`
address and QR representation instead of offering that address as a browser
URL. Quit confirmation is app-level: when any session is running, offer
cancel or stop-all-and-quit; quit only after all sessions have stopped and
callbacks drained. Stop failures keep the app open and visible for recovery.

## Rationale and open decisions

These contracts keep QML declarative, put persistence/session ownership above
screens, and route all core worker events through one explicit GUI-thread
handoff. Models expose core facts without inventing values, while core remains
Qt-free and unchanged. They also preserve the locked-vault boundary and make
destructive project removal distinct from filesystem deletion.

Resolve the separate locked-add decision before implementing Phase 11 save.
Phase 13 environment editing must use existing unlocked ProjectStore/session
update semantics. Exact QML naming and user-facing error wording do not
change ownership or behavior.
