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
