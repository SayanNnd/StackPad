# Proposal 007: Log open failure feedback

**Status:** Approved

## Context

Proposal 004, phase 12, requires a failed attempt to open a saved instance log to report an error while keeping live output available. The current `ProjectViewModel::errorText` is read-only from QML, `setError` is private, and the main callback only logs a warning when `QDesktopServices::openUrl(QUrl::fromLocalFile(path))` returns `false`. Proposal 006 already approves creating the `LogViewModel`.

## Proposal

Add this app-layer method to `ProjectViewModel`:

```cpp
Q_INVOKABLE void reportLogOpenFailure();
```

Its implementation sets the existing user-readable error text to `Could not open the instance log.` The main callback calls it only when `openUrl` returns `false`. A successful open leaves the error state unchanged. Do not include the path in the error; do not change the registry, session, or log storage. The log panel and live output remain available.

## Validation

- Test that calling `reportLogOpenFailure()` sets `errorText` to the specified message.
- Test callback failure mapping through an injected opener seam if this can be done without adding public API. Otherwise, review the callback's false-return connection and test the view-model method directly.
- Confirm successful open does not report this failure.
