#![cfg(target_os = "windows")]

use std::{
    env, fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const TIMEOUT: Duration = Duration::from_secs(10);

#[test]
fn desktop_entry_point_opens_visible_stackpad_window() {
    let app_data = AppDataDir(isolated_app_data());
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-app"))
            .env("APPDATA", &app_data.0)
            .env("LOCALAPPDATA", &app_data.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("launch desktop entry point"),
    );
    let deadline = Instant::now() + TIMEOUT;

    loop {
        if let Some(status) = child.0.try_wait().expect("check desktop process") {
            panic!("StackPad desktop entry point exited ({status}) before opening its main window");
        }
        if has_visible_main_window(child.0.id()) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "StackPad desktop entry point did not open a visible main window within {TIMEOUT:?}"
        );
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn caption_row_uses_native_maximize_hit_region() {
    let app_data = AppDataDir(isolated_app_data());
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-app"))
            .env("APPDATA", &app_data.0)
            .env("LOCALAPPDATA", &app_data.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("launch desktop entry point"),
    );
    wait_for_main_window(&mut child);

    let result = caption_hit_test(child.0.id());
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        result.status.success() && stdout.contains("maximize=9"),
        "caption maximize button must return HTMAXBUTTON (9) for Windows Snap Layouts; exit={}, stdout={stdout:?}, stderr={stderr:?}",
        result.status
    );
}

fn wait_for_main_window(child: &mut ChildGuard) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(status) = child.0.try_wait().expect("check desktop process") {
            panic!("StackPad desktop entry point exited ({status}) before opening its main window");
        }
        if has_visible_main_window(child.0.id()) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "StackPad desktop entry point did not open a visible main window within {TIMEOUT:?}"
        );
        thread::sleep(Duration::from_millis(100));
    }
}

fn caption_hit_test(process_id: u32) -> std::process::Output {
    let script = format!(
        r#"
Add-Type -TypeDefinition '
using System;
using System.Runtime.InteropServices;
public static class StackPadHitTest {{
   [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
   [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
   [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT rect);
   [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hwnd, ref POINT point);
   [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
   [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam, uint flags, uint timeout, out IntPtr result);
   [StructLayout(LayoutKind.Sequential)] public struct RECT {{ public int Left, Top, Right, Bottom; }}
   [StructLayout(LayoutKind.Sequential)] public struct POINT {{ public int X, Y; }}
}}'
[StackPadHitTest]::SetThreadDpiAwarenessContext([IntPtr](-4)) | Out-Null
$hwnd = (Get-Process -Id {process_id}).MainWindowHandle
if ($hwnd -eq 0) {{ throw 'StackPad main window not found' }}
# Reference at 1440x900: 36 DIP caption row; maximize center ~81 DIP from right.
$scale = [StackPadHitTest]::GetDpiForWindow($hwnd) / 96.0
$stable = 0
$last = 'no geometry'
$deadline = [DateTime]::UtcNow.AddSeconds(5)
while ([DateTime]::UtcNow -lt $deadline -and $stable -lt 3) {{
  $client = New-Object StackPadHitTest+RECT
  if (-not [StackPadHitTest]::GetClientRect($hwnd, [ref]$client)) {{ throw 'GetClientRect failed' }}
  $point = New-Object StackPadHitTest+POINT
  $point.X = [int]($client.Right - (81 * $scale))
  $point.Y = [int](36 * $scale)
  if (-not [StackPadHitTest]::ClientToScreen($hwnd, [ref]$point)) {{ throw 'ClientToScreen failed' }}
  $x = $point.X
  $y = $point.Y
  $lParam = [IntPtr](([long]($y -band 0xffff) -shl 16) -bor ($x -band 0xffff))
  $hitResult = [IntPtr]::Zero
  $sent = [StackPadHitTest]::SendMessageTimeout($hwnd, 0x0084, [IntPtr]::Zero, $lParam, 0x0002, 2000, [ref]$hitResult)
  if ($sent -eq [IntPtr]::Zero) {{ throw "WM_NCHITTEST timed out at ($x,$y)" }}
  $hit = $hitResult.ToInt32()
  $last = "maximize=$hit point=($x,$y) client=$($client.Right)x$($client.Bottom) dpi=$([StackPadHitTest]::GetDpiForWindow($hwnd))"
  if ($hit -eq 9) {{ $stable++ }} else {{ $stable = 0 }}
  if ($stable -lt 3) {{ Start-Sleep -Milliseconds 100 }}
}}
$last
"#
    );
    Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap_or_else(|error| panic!("launch PowerShell hit-test helper: {error}"))
}

fn isolated_app_data() -> PathBuf {
    let base = env::temp_dir();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is after Unix epoch")
        .as_nanos();
    for attempt in 0..100 {
        let path = base.join(format!(
            "stackpad-r10-window-{}-{nonce}-{attempt}",
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => return path,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("create isolated app-data directory: {error}"),
        }
    }
    panic!("could not allocate unique isolated app-data directory");
}

fn has_visible_main_window(process_id: u32) -> bool {
    let script = format!(
        "$p = Get-Process -Id {process_id} -ErrorAction SilentlyContinue; \
         if ($p -and $p.MainWindowHandle -ne 0 -and $p.MainWindowTitle -ceq 'StackPad') {{ exit 0 }}; exit 1"
    );
    Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            // Terminate and wait only for the child this test spawned.
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

struct AppDataDir(PathBuf);

impl Drop for AppDataDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
