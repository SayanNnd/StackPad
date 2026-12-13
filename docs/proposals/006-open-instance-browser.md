# Proposal 006: Open instance in browser

Status: maintainer approved for Phase 13.3.

## Scope

Add a desktop action to open the selected instance's usable browser URL in the user's default browser. The app controller resolves the address; the frontend never supplies a URL. No core network access, Expo browser action, or new dependency. Phase 13.4 owns the Expo QR/address card instead.

## Proposed IPC

Add `instance_open_browser(project_id, instance_id) -> Result<(), CommandError>`.
The typed IDs identify a persisted instance. Resolve the target from trusted controller state in this order:

1. A configured manual URL, only if it is `http` or `https` and has a nonempty host.
2. Otherwise the current detected browser URL for that instance's active session.

Do not accept a raw URL or URL override from the frontend. Missing instance, no usable URL, and opener failure return a typed command error; do not fall back to stale or arbitrary UI state. A valid configured manual URL remains eligible while stopped. Detected URLs are eligible only while current for that instance's present run.

Open through the already-installed `tauri-plugin-opener` (`open_url`); do not invoke a shell or add a dependency. Keep opener invocation in the desktop app, not core.

## Address validation and lifecycle

Before handing any address to the OS, parse it and require scheme exactly `http` or `https` and a nonempty host. Reject credentials, malformed authority/port, control characters, and any other scheme. This prevents `file:`, `javascript:`, and arbitrary protocol dispatch. Preserve the scanner's existing acceptance: it recognizes `localhost` and `127.0.0.1` with a valid port and uses `Local:` and `Network:` to rank eligible candidates. Manual addresses follow the same HTTP(S)+host safety check and may intentionally name LAN hosts.

Detected URL state must be scoped to the current instance run. Clear it when that run ends, fails, is stopped/restarted, or is replaced; late events from an older run must not repopulate it. A changed manual URL takes effect from persisted settings immediately; removing it must reveal only a current run's detected URL, never the removed manual value or an old run's URL. Existing session URL events can supply detected state; do not change core URL-scanner contracts unless implementation proves that necessary, then return for a separate approval.

## UI

Place **Open in browser** beside the URL field in the selected instance's Settings tab, as shown on the Project Detail page of the [UI reference](../StackPad%20UI.fig). Do not add it for Expo instances; 13.4 supplies Expo-specific UI. Add a `canOpenBrowser` boolean to each instance detail snapshot; it reflects the latest saved manual URL or detected URL for the current run. Disable the action while opening or when eligibility disappears. The command rechecks eligibility, so stale UI state cannot open a stale address. Show a concise inline error on failure.

## Test seam and acceptance

Test resolution, validation, and stale-run behavior through an injectable opener closure or a narrow existing app wrapper. Unit/controller tests assert the exact address passed to the seam and that invalid/missing/stale addresses never reach it. Do not launch a real external browser in automated tests.

- Manual HTTP(S) takes precedence over detected; removing it uses only the current detected URL.
- A detected URL is usable only for its live run and is cleared on stop, exit, failure, and restart; stale events cannot restore it.
- Reject invalid schemes, empty hosts, malformed addresses, credentials, and unsafe parsed URLs before opener invocation.
- Preserve scanner-accepted addresses and label priority; manual LAN addresses remain eligible.
- IPC accepts only project and instance IDs; UI enablement tracks eligibility; Expo has no browser button.
- Opener errors are reported without exposing a frontend-controlled URL or affecting the instance.

Approval covers this desktop interface and its validation rules. Core interface changes require separate approval.

## Task 13.3 verification

- Red: the initial run failed with E0599 for the missing controller method. The maintainer approved repairing the test fixture: it now queues a late line after exit and closes the fake sender before restart, so the existing drain can finish. The test also waits for initial URL detection before asserting the opener payload.
- Green: 279 workspace tests passed, none ignored. Formatting, strict Clippy, Rust 1.90 all-target check, and the Tauri release build passed. Independent review approved. The injected opener verified manual and detected URLs, stale-run rejection, unsafe address rejection, and Expo exclusion without opening an external browser.
- Native WebView2 via headless `agent-desktop`: the Settings action was enabled with a saved URL on a stopped instance, disabled without a URL, and hidden on Expo. Screenshots at minimum, normal, and reference sizes showed the fixed-width action beside the URL input. The minimum window scrolls vertically. The isolated test app was removed after verification.
