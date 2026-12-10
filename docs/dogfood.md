# Phase 16 dogfood and release review

## Status

The Phase 16 development checkpoint covers the real-project smoke tests and automated checks below. The outstanding integration checks are explicitly deferred to release sign-off; this is not packaging approval or a claim that every workflow ran on real hardware.

## Checks performed

- Original projects were preserved; checks used isolated copies.
- Vite About-Me and webring were browsed, detected, saved without installing dependencies, and read back. webring has two Node instances.
- About-Me ran using copied installed dependencies. The sidebar showed the live run and the Vite log showed its URL. HTTP responded before Stop all and was unavailable afterward.
- The isolated webring frontend ran with its development command bound to loopback using copied dependencies and served HTTP 200. The backend's detected `npm run start` exited with code 1 because its compiled `dist/src/server.js` did not exist in the scratch copy; the frontend continued serving. Stop all released its port. The original command and files were not changed, and no database or secrets were used.
- A live HTTPS clone of GitHub's public Hello-World in the native app opened editable setup. The clone contained `.git`, no `node_modules`, and no implicit run. Headless UIA could not activate the Clone switch; the check used a real isolated WebView2 CDP workaround.
- The 14 targeted Expo/controller tests passed, including QR generation, address changes, and clearing the QR when a run ends. No physical device scan was performed.
- Native Projects, Add, Clone, Detail, Environment, and Settings were sampled at 720×480, standard size, 1440×900, and maximized 1920×1200. Clipping was fixed; the table scrolls internally. This is not pixel-parity verification.

No fresh dependency installs were performed. Native test close sometimes timed out; the exact synthetic process tree or in-app Close was used for cleanup. No windows remained.

## Remaining checks

- Verify a healthy webring backend with an isolated build and disposable database. The current run verified failure isolation, not backend health.
- Exercise an authenticated private-repository clone.
- Exercise Expo QR on a device.
- Exercise the installer when packaging is authorized.
- Review these outstanding integration checks and rerun affected workflows before approving deployment.

The local bare-repository automated clone tests do not substitute for authenticated private-repository testing. The public clone check does not establish private authentication or device QR behavior.
