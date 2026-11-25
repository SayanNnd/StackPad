# Proposal 006: Project-scoped log viewer factory

Status: Approved. Supplements the Phase 12
contracts in [Proposal 004](004-qt-view-model-contracts.md); does not change
core interfaces.

## Contract

Add this QML-invokable operation to `ProjectViewModel`:

```cpp
Q_INVOKABLE QObject* createLogViewModel(const QString& instanceId);
```

Each successful call returns a newly allocated `LogViewModel` parented to that
`ProjectViewModel`. The method verifies that `instanceId` identifies an
instance in this project's current instance model. Unknown or empty IDs return
`nullptr` and set the existing user-readable `errorText`; no viewer is created.
The returned object is directly usable as a QML object property and exposes the
existing `LogViewModel` properties and actions.

Each call creates an independent viewer, even for the same instance. Viewers
read the same per-instance retained log buffer, bounded by the registry; each
has independent search, error-only, and auto-scroll settings. Flickable scroll
position belongs to each QML view. Clearing any viewer clears the shared
in-memory buffer for that instance, not its saved log file. Do not cache viewers:
construction is cheap.

The parent relationship bounds viewer lifetime to the project detail. QML clears
its property/reference first, then calls the viewer's public `deleteLater()` slot
when no pane uses it; this prevents per-viewer copies of the bounded buffer from
accumulating during repeated instance switches. In split view, retain the viewer
until both panes have released or been removed, then clear the final QML reference
and call `deleteLater()`. Closing or replacing detail destroys any remaining
viewers with the `ProjectViewModel`, which already belongs to
`ProjectListViewModel` and is explicitly deleted by `closeProjectDetail()`.
Project parenting is the safety bound. Neither viewer nor project-view-model
destruction, nor navigation, stops or otherwise changes sessions; those remain
owned by the app-level registry.

## QML usage

```qml
property var primaryLog: projectDetail.createLogViewModel(instanceId)
property var secondaryLog: projectDetail.createLogViewModel(instanceId)

LogsPanel { logViewModel: primaryLog }
LogsPanel { logViewModel: secondaryLog }
```

The two returned objects bind to the same project/instance output, with
independent filters, auto-scroll settings, and Flickable positions. Create them
when entering the log view. When switching instances, clear each pane's binding
and the corresponding QML property before calling `deleteLater()` on its viewer.
In split view, do this only after both panes stop using that viewer; project close
remains the fallback cleanup for viewers not explicitly released.

## Rationale

The existing `LogViewModel` constructor already binds by project and instance
IDs and registry reference. A factory on the project-bound owner avoids
duplicating project identity in QML and makes ownership explicit. Parenting
viewers to `ProjectViewModel` prevents them from surviving the registry
reference they use; caching would add lifecycle and identity rules without
benefit. `nullptr` plus the existing error property follows the app's current
failure-reporting contract.
