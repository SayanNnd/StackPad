# StackPad

StackPad is a Windows desktop app for developers who run several local services at once or switch between projects throughout the day. Save the commands you normally open in separate terminals, then launch them together and see which ones are running, which ports they use, and what they’ve logged.

For example, save a Vite frontend and a Node API as one project. StackPad starts both from their own folders, keeps their logs separate, and lets you restart the API without touching the frontend. It also works as a project launcher for a single dev server, an Expo app, or a custom command.

![StackPad Projects showing saved projects, live runs, and the Add project button at the bottom of the sidebar](docs/screenshots/projects.png)

## How StackPad works

A **project** is a folder you save in StackPad. An **instance** is one command you can run inside that project. For example, a single project can have a Vite frontend in `apps/web` and a Node API in `apps/api`, each with its own working folder, arguments, and logs. Run them together or restart just the one you’re working on.

### Projects and live runs

The **Projects** screen shows saved projects, detected stacks, running instance counts, and each project's last successful launch. Search by project name, folder path, or instance name. The sidebar lists active projects so you can jump back to them, and the footer shows total running instances, CPU, and memory.

### Add a project

Choose a local folder or clone a GitHub repository by URL. StackPad proposes commands for Node, Vite, and Expo projects. Review the proposals, deselect anything you don't need, or add a custom command. Each project still needs its own runtime and package manager. Cloning uses your installed Git and its existing credentials.

To preview a standalone `.html` file, choose **Open local HTML** from **Add project**. That action opens the file without setting up a project or starting a dev server.

### Project Detail and logs

Open a project to start, stop, or restart individual instances. If the API fails, the frontend can keep running. Select an instance to inspect its output, search the logs, filter to errors, or open the saved log file. Open a detected local URL in your browser, or use the QR code when an Expo URL is available.

![Project Detail showing instance controls and logs for the selected instance](docs/screenshots/project-detail.png)

### Environment profiles and app settings

Use the **Environment** tab to keep named profiles in the local encrypted vault. Choose a profile per instance, even when two instances share a folder. Profile changes apply on the next launch or restart without rewriting `.env`. You can explicitly import values from an existing `.env`; StackPad leaves the original file in place.

In **App Settings**, choose the starting folder for **Add project**, open the logs folder, or check the app version. StackPad stores project metadata and logs under `%APPDATA%\stackpad`. When you quit with instances running, StackPad asks for confirmation before stopping its runs.

## Run from source

Use Windows 10 or 11 (x64). Install Rust 1.90 or newer for `x86_64-pc-windows-msvc`, Visual Studio 2022 Build Tools with the MSVC x64 toolchain and a Windows SDK (`Microsoft.VisualStudio.Workload.VCTools`), Microsoft Edge WebView2 Runtime, and Node.js 22.12+ with npm. Git must be on your `PATH` to clone from the app.

From the repository root, run:

```powershell
cd app
npm ci
npm run tauri:dev
```

1. Click **Add project** at the bottom of the sidebar. Choose a local folder or switch to **Clone from URL**.
2. Review the proposed commands and save. StackPad installs project dependencies only when you choose **Install** and confirm.
3. Click **Run** from Projects, or open the project for per-instance controls and logs.

## Build and launch the release executable

From `app/` in PowerShell:

```powershell
npm run tauri:build -- --no-bundle
& '..\target\release\stackpad-app.exe'
```

## Package Windows release

Install the prerequisites above, plus NSIS and the locked npm dependencies (`npm ci` in `app`). Download the official cloudflared v2026.12.0 Windows x64 executable separately and verify its SHA-256 against `app/src/sharing/provider.rs`. From the repository root, use a fresh package destination:

```powershell
pwsh -NoProfile -File scripts/package-windows.ps1 `
  -Executable 'C:\path\to\cloudflared.exe' `
  -Destination "$PWD\artifacts"
```

The script checks the pinned executable and canonical notices before building, uses the locked offline Cargo cache, and creates an x64 NSIS installer plus a root-layout `StackPad_<version>_x64-portable.zip` in the destination directory. It never overwrites an existing destination. To update cloudflared, obtain maintainer approval, verify the new official binary and notice file independently, then update the runtime and stager pins, canonical notices and their checksum, and the distribution test expectations together.

The [Windows workflow](.github/workflows/windows.yml) checks Rust and the frontend on pushes and pull requests. Successful push or manual runs also build and verify both Windows packages. Download them from the run's **StackPad-Windows-x64** artifact. This workflow does not publish a GitHub Release or open a public tunnel.

## Try the CLI

From the repository root, inspect a project without launching it or run a saved or newly detected project:

```powershell
cargo run --locked -p stackpad-cli -- detect tests/fixtures/monorepo-front-back
cargo run --locked -p stackpad-cli -- run-project 'C:\path\to\your-project'
```

Press Ctrl+C to stop a CLI project run.

## Contributing

Bug reports and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) for what to include in a report, where to make changes, and which checks to run.

## License

StackPad is released under the [MIT License](LICENSE). You may use, modify, and redistribute it, including commercially, provided you keep the copyright and license notice in copies or substantial portions of the software. It is provided without warranty.
