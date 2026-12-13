# Proposal 007: Expo QR card

**Status:** Maintainer approved, including `qrcode` 0.14.1 with default features disabled.  
**Scope:** Phase 13.4 only. 13.3 remains unchanged for non-Expo instances.

## Acceptance covered

PLAN 13.4 names the deliverable, not detailed behavior: replace Expo's browser action with a QR code and `exp://` address; obtain approval for any QR dependency. The current UI already hides the browser button for `stack === "Expo"`, but exposes no Expo URL in the snapshot and renders no Expo card. `UrlScanner` already extracts `exp://` candidates from run output and accepts a manual `exp://` URL at construction; it strips ANSI and trims common trailing punctuation. Its Expo choice is first-valid-candidate-wins within a run. No separate Expo acceptance criteria found.

## Proposed snapshot contract

Add `expo_url: Option<String>` to `InstanceDetail`, serialized as `expoUrl`.

- For Expo instances, expose a valid manual `exp://` URL when configured; otherwise expose the current run's detected Expo URL.
- A detected URL is available only while the matching run is active and its requested run generation has been observed. Clear it on stop, exit, restart, or replacement; never reuse a previous run's URL.
- For non-Expo instances, `expoUrl` is always `None`.
- `can_open_browser` remains false for Expo. No browser opener is invoked for an Expo URL.

Reuse scanner behavior, but validate manual and detected values at the controller boundary before snapshot exposure. Accept only `exp://` with a non-empty authority and no whitespace, control characters, or backslashes; reject credentials, malformed authorities, and invalid ports where a port is present. Do not treat `http(s)` manual URLs as Expo URLs. Manual URL takes precedence regardless of run state; detected URL is fallback only. A QR is generated only from this validated string.

No new command or Tauri opener capability. Existing snapshot refresh/event flow supplies changes.

## QR implementation recommendation — approval required

Approve `qrcode = { version = "=0.14.1", default-features = false }` in `app/Cargo.toml`. This Rust crate returns the QR matrix directly, allowing the thin TypeScript UI to render local SVG/canvas without a generated image, network request, or new frontend dependency. Cargo's crate manifest metadata at `https://crates.io/api/v1/crates/qrcode/0.14.1` reports MSRV 1.67.1 and default features `image`, `svg`, and `pic`; disabling defaults avoids all three and their optional image/output dependencies. Version 0.14.1 is compatible with workspace MSRV 1.90. This is a new dependency and must not be added before approval.

Expose only a compact matrix (or equivalent row-major booleans) as part of the instance snapshot alongside `expoUrl`, generated in Rust from the validated URL. Do not expose an arbitrary SVG/image string or accept QR contents from the frontend. Keep QR encoding errors non-fatal: omit the QR, retain readable URL, and surface no misleading ready state. If the maintainer prefers frontend QR generation, that requires a separately approved pinned npm dependency; none is proposed here.

## UI and safety behavior

- Replace the browser action with an Expo card only for the selected Expo instance. Match the Expo QR frame on the Project Detail page of the [UI reference](../StackPad%20UI.fig): “Open in Expo Go”, brief scan/Wi-Fi guidance, selectable `exp://` address, QR aligned at right, and readiness/status text where supported by existing state. Do not invent readiness from URL presence alone.
- Hide the card when there is no validated URL; keep layout stable as URLs/status change.
- Render a dark module matrix on a light background, with at least four quiet-zone modules on every side, integer module sizing, and no rounded/smoothed module edges. Verify rendered codes at reference and minimum window sizes with an independent decoder or phone scanner.
- QR has an accessible name identifying Expo Go and the URL; expose the URL as readable/selectable text. Preserve keyboard access and visible focus. QR is not a button.
- Keep the browser button's fixed dimensions and existing behavior for non-Expo instances. Never call Tauri's browser opener for Expo.
- QR creation and rendering are local-only. No network, clipboard, process launch, or process-control behavior is added. URL remains run-scoped and belongs to its instance; scanning does not alter process ownership or isolation.

## Approval requested

Approval covers the Expo URL and QR-matrix snapshot, validation and run lifetime, and `qrcode` 0.14.1 with defaults disabled.

## Task 13.4 verification

- Red: the focused controller suite failed with E0609 because `InstanceDetail` had no `expo_url` or `expo_qr`.
- Green: 284 workspace tests passed, none ignored. Formatting, strict Clippy, Rust 1.90 all-target check, and the Tauri release build passed. Independent review approved after tests explicitly covered natural exit and replacement on Settings save, in addition to stop and restart.
- Headless WebView2: jsQR independently decoded the exact synthetic Expo address from screenshots at reference, normal, and minimum window sizes (1442×932, 1102×752, and 722×512 captured pixels). Normal and minimum windows required vertical scrolling to see the full card. Selecting a non-Expo instance removed the card. The isolated app and its test terminals were closed.
- The card keeps the reference's copy-left/code-right layout. It leaves log controls below the code and uses whole-module sizing rather than scaling each QR to the reference's fixed square.
