# StackPad

StackPad is a desktop launcher for starting, monitoring, and stopping local development projects. Windows 10/11 x64 is the first target.

The desktop app detects Node, Vite, and Expo projects. Review the detected instances, save the project, then run and stop instances and inspect their logs from one window.

## Run the desktop app

Install Rust stable (1.90 or newer) for `x86_64-pc-windows-msvc`, Visual Studio 2022 Build Tools with the MSVC x64 toolchain and a Windows SDK (workload `Microsoft.VisualStudio.Workload.VCTools`), the Microsoft Edge WebView2 Runtime, and Node.js 22.12+ with npm.

From the repository root:

```powershell
cd app
npm ci
npm run tauri:dev
```

From `app/`, run `npm run tauri:build -- --no-bundle` to build the release executable at `target/release/stackpad-app.exe` relative to the repository root. Use the Tauri scripts to include the full frontend; direct Cargo builds use the setup page.

## Try the CLI

From the repository root, inspect a project without launching it or run a saved or newly detected project:

```powershell
cargo run --locked -p stackpad-cli -- detect tests/fixtures/monorepo-front-back
cargo run --locked -p stackpad-cli -- run-project 'C:\path\to\your-project'
```

Press Ctrl+C to stop a CLI project run. Each project needs its own runtime and package manager. StackPad stores project metadata and logs under `%APPDATA%\stackpad`.

See the [project brief](PROJECT_BRIEF.md), [implementation plan](PLAN.md), and [verification commands](AGENTS.md#8-commands).
