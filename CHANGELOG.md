# Changelog

## StackPad v0.2.0

### Added

- **Share build** gives a running web build a temporary HTTPS link. Copy it from Project Detail and stop sharing without stopping the local build. The Share panel explains who can access the link and that it may include your public IP address.
- Open a local HTML site from Add Project. Detect Next.js static exports as runnable web builds.

### Fixed

- Active shares no longer expire at the startup deadline. Stop sharing still works after the panel refreshes, and cancelling during startup leaves the local build running.
- Empty Add Project hides Detected setup until a project is detected or a clone is ready to review. Projects shows the last run time, and saved logs have clearer names.

### Notes

- Cloudflare Quick Tunnel remains the default. Its assigned hostname did not resolve in a test run. Tunnelmole is available as an opt-in preview by setting `STACKPAD_SHARE_PROVIDER=tunnelmole` before starting StackPad. The compiled Next.js sharing and revocation check used Tunnelmole; separate-network verification was not recorded.
- Expo Go phone sharing is planned separately. This release shares browser builds over HTTP, including an eligible Expo web build; it does not generate a shareable Expo Go QR code.
