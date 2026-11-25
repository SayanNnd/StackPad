#![cfg(windows)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stackpad run-project {} {}",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("create temporary directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn helper() -> PathBuf {
    let path = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(path.is_file(), "build stackpad-testhelper before this test");
    path
}

fn project(root: &Path, relative: &str, code: i32) -> PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(&path).expect("create project directory");
    fs::write(
        path.join("package.json"),
        r#"{"scripts":{"dev":"test helper"}} "#,
    )
    .expect("write package.json");
    fs::write(path.join("exit-code"), code.to_string()).expect("write helper exit code");
    path
}

fn run_project(root: &Path, path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_stackpad-cli"))
        .arg("run-project")
        .arg(path)
        .current_dir(root)
        .env("PATH", root.join("bin"))
        .output()
        .expect("run stackpad-cli run-project")
}

fn install_npm_alias(root: &Path) {
    let bin = root.join("bin");
    fs::create_dir_all(&bin).expect("create fake package-manager directory");
    fs::copy(helper(), bin.join("npm.exe")).expect("install npm helper alias");
}

fn install_npm_cmd_shim(root: &Path) {
    let bin = root.join("bin");
    fs::create_dir_all(&bin).expect("create fake package-manager directory");
    let helper = helper();
    let script = format!(
        "@echo off\r\n\"{}\" package-command %*\r\n",
        helper.display()
    );
    fs::write(bin.join("npm.cmd"), script).expect("install npm.cmd shim");
}

fn normalized(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec())
        .expect("CLI output is UTF-8")
        .replace("\r\n", "\n")
        .replace('\\', "/")
}

#[test]
fn run_project_starts_all_drafts_and_disambiguates_duplicate_names() {
    let temp = TempDir::new();
    install_npm_alias(&temp.0);
    let root = temp.0.join("workspace");
    fs::create_dir_all(&root).expect("create workspace");
    project(&root, "alpha/frontend", 0);
    project(&root, "alpha/backend", 0);
    project(&root, "beta/frontend", 0);
    project(&root, "beta/backend", 0);

    let output = run_project(&temp.0, &root);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        normalized(&output.stdout),
        normalized(&output.stderr)
    );
    let stdout = normalized(&output.stdout);
    assert!(stdout.contains("frontend (alpha/frontend)"), "{stdout}");
    assert!(stdout.contains("backend (alpha/backend)"), "{stdout}");
    assert!(stdout.contains("frontend (beta/frontend)"), "{stdout}");
    assert!(stdout.contains("backend (beta/backend)"), "{stdout}");
    assert!(stdout.contains("frontend package stdout"), "{stdout}");
    assert!(stdout.contains("backend package stdout"), "{stdout}");
    let stderr = normalized(&output.stderr);
    assert!(stderr.contains("frontend package stderr"), "{stderr}");
    assert!(stderr.contains("backend package stderr"), "{stderr}");
}

#[test]
fn run_project_launch_failure_does_not_prevent_peer_start() {
    let temp = TempDir::new();
    install_npm_alias(&temp.0);
    let root = temp.0.join("workspace");
    let frontend = project(&root, "frontend", 0);
    fs::write(frontend.join("skip-peer-wait"), b"").expect("skip peer wait");
    let pnpm = project(&root, "backend", 0);
    fs::write(pnpm.join("pnpm-lock.yaml"), b"").expect("select missing pnpm executable");

    let output = run_project(&temp.0, &root);
    assert_eq!(output.status.code(), Some(1));
    let stdout = normalized(&output.stdout);
    assert!(stdout.contains("frontend package stdout"), "{stdout}");
    assert!(!stdout.contains("backend package stdout"), "{stdout}");
    assert!(!output.stderr.is_empty());
}

#[test]
fn run_project_child_failure_does_not_stop_peer() {
    let temp = TempDir::new();
    install_npm_alias(&temp.0);
    let root = temp.0.join("workspace");
    let failed = project(&root, "frontend", 7);
    let peer = project(&root, "backend", 0);
    fs::write(peer.join("hold"), b"").expect("hold peer helper");

    let failed_marker = failed.join("exited");
    let peer_marker = peer.join("worker.pid");
    let hold = peer.join("hold");
    let mut child = Command::new(env!("CARGO_BIN_EXE_stackpad-cli"))
        .arg("run-project")
        .arg(&root)
        .current_dir(&temp.0)
        .env("PATH", temp.0.join("bin"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn stackpad-cli run-project");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let status = loop {
        let status = child.try_wait().expect("poll CLI exit");
        if failed_marker.exists() && peer_marker.exists() {
            fs::remove_file(&hold).expect("release peer helper");
            break wait_cli(&mut child);
        }
        if let Some(status) = status {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("run-project did not start both children before deadline");
        }
        std::thread::yield_now();
    };
    let output = child
        .wait_with_output()
        .expect("collect CLI output after exit");
    assert_eq!(output.status, status);

    assert_eq!(output.status.code(), Some(1));
    let stdout = normalized(&output.stdout);
    assert!(stdout.contains("frontend package stdout"), "{stdout}");
    assert!(stdout.contains("backend package stdout"), "{stdout}");
    let stderr = normalized(&output.stderr);
    assert!(stderr.contains("frontend package stderr"), "{stderr}");
    assert!(stderr.contains("backend package stderr"), "{stderr}");
    assert!(failed.join("exited").exists());
    assert_eq!(
        fs::read_to_string(peer.join("exited")).expect("peer exit marker"),
        "0"
    );
}

#[test]
fn run_project_cmd_launcher_keeps_project_working_directory() {
    let temp = TempDir::new();
    install_npm_cmd_shim(&temp.0);
    let root = temp.0.join("workspace");
    let frontend = project(&root, "frontend", 0);
    fs::write(frontend.join("skip-peer-wait"), b"").expect("skip peer wait");

    let output = run_project(&temp.0, &root);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        normalized(&output.stdout),
        normalized(&output.stderr)
    );
    let stdout = normalized(&output.stdout);
    assert!(stdout.contains("frontend package stdout"), "{stdout}");
    let stderr = normalized(&output.stderr);
    assert!(stderr.contains("frontend package stderr"), "{stderr}");
    assert!(
        !stderr.contains("Defaulting to Windows directory"),
        "{stderr}"
    );
}

fn wait_cli(child: &mut std::process::Child) -> std::process::ExitStatus {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        if let Some(status) = child.try_wait().expect("poll CLI exit after peer release") {
            return status;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("run-project did not exit before deadline");
        }
        std::thread::yield_now();
    }
}

#[test]
fn run_project_without_drafts_reports_no_runnable_projects() {
    let temp = TempDir::new();
    let root = temp.0.join("workspace");
    fs::create_dir_all(&root).expect("create workspace");

    let output = run_project(&temp.0, &root);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(normalized(&output.stderr).contains("No runnable project drafts found"));
}
