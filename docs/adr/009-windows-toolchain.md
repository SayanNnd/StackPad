# ADR-009: Windows build toolchain

Use stable Rust 2024 (MSRV 1.90) and Cargo on `x86_64-pc-windows-msvc`. Use MSVC v143 and a Windows SDK from Visual Studio 2022 or Build Tools 2022 for native linking.

The desktop app uses Tauri v2 with the Microsoft Edge WebView2 Runtime. Node.js and npm build the TypeScript/HTML/CSS frontend with Vite. Core and CLI builds require neither Node.js nor WebView2. Windows-specific process code stays behind `ProcessBackend`, leaving the Linux toolchain open.

Packaging will provision required runtimes so users can run StackPad without developer tools. See [README.md](../../README.md) for setup and build commands.
