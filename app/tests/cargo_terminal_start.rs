#![cfg(windows)]

use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use stackpad_core::{
    model::{Command, DetectedStack, Instance, InstanceId, OutputStream, ProcessExitCause},
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-cargo-terminal-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("create isolated temporary directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct RunGuard {
    backend: Box<dyn ProcessBackend>,
    run: Box<dyn ProcessHandle>,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        let _ = self.backend.stop(self.run.as_ref());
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

#[test]
fn cargo_terminal_factory_rejects_missing_host_as_launch_error() {
    let temp = TempDir::new();
    let result = stackpad_core::process::make_windows_cargo_terminal_backend(
        temp.0.join("missing-host.exe"),
    );
    assert!(matches!(result, Err(ProcessError::Launch(_))));
}

#[test]
fn cargo_terminal_helper_starts_child_with_console_stdin_and_separate_output() {
    let temp = TempDir::new();
    let marker = temp.0.join("release");
    let instance = Instance {
        id: InstanceId::new("cargo-terminal-test".into()).expect("instance id"),
        name: "terminal test".into(),
        working_dir: temp.0.clone(),
        stack: DetectedStack::Cargo,
        command: Command {
            executable: helper(),
            args: vec![
                "console-input-output".into(),
                marker.to_str().expect("marker path").into(),
            ],
        },
        flags: Vec::new(),
        environment: Default::default(),
        manual_url: None,
    };
    let backend = stackpad_core::process::make_windows_cargo_terminal_backend(PathBuf::from(env!(
        "CARGO_BIN_EXE_stackpad-app"
    )))
    .expect("create Cargo terminal backend");
    let (events_tx, events_rx) = mpsc::channel();
    let run = backend
        .start(&instance, events_tx)
        .expect("start Cargo child");
    let _guard = RunGuard { backend, run };
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut stdout = String::new();
    loop {
        let event = events_rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("flushed prompt was not reported before deadline");
        match event {
            ProcessEvent::LogPreview { line, .. } if line.stream == OutputStream::Stdout => {
                if line.text.contains("stdin=terminal prompt>") {
                    break;
                }
            }
            ProcessEvent::Line { line, .. } => panic!("partial line published: {line:?}"),
            ProcessEvent::Exited { exit, .. } => panic!("child exited before prompt: {exit:?}"),
            _ => {}
        }
    }
    fs::write(&marker, "release").expect("release child");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut stderr = String::new();
    loop {
        let event = events_rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("child did not exit before deadline");
        match event {
            ProcessEvent::Line { line, .. } => {
                assert!(!line.text.is_empty(), "empty CRLF line");
                match line.stream {
                    OutputStream::Stdout => stdout.push_str(&line.text),
                    OutputStream::Stderr => stderr.push_str(&line.text),
                }
            }
            ProcessEvent::LogPreview { .. } => {}
            ProcessEvent::Exited { exit, .. } => {
                assert_eq!(exit.code, 0);
                assert_eq!(exit.cause, ProcessExitCause::Unrequested);
                break;
            }
        }
    }
    assert!(
        stdout.contains("child-stdout"),
        "missing stdout: {stdout:?}"
    );
    assert!(stdout.contains("stdin=terminal prompt>child-stdout"));
    assert!(
        stderr.contains("child-stderr"),
        "missing stderr: {stderr:?}"
    );
    assert!(!stdout.contains("child-stderr"), "stderr mixed into stdout");
    assert!(!stderr.contains("child-stdout"), "stdout mixed into stderr");
}

#[test]
fn split_utf8_and_crlf_produce_one_complete_line() {
    let temp = TempDir::new();
    let first = temp.0.join("first");
    let second = temp.0.join("second");
    let instance = Instance {
        id: InstanceId::new("split-test".into()).unwrap(),
        name: "split test".into(),
        working_dir: temp.0.clone(),
        stack: DetectedStack::Cargo,
        command: Command {
            executable: helper(),
            args: vec![
                "split-utf8-crlf".into(),
                first.to_str().unwrap().into(),
                second.to_str().unwrap().into(),
            ],
        },
        flags: Vec::new(),
        environment: Default::default(),
        manual_url: None,
    };
    let backend = stackpad_core::process::make_windows_cargo_terminal_backend(PathBuf::from(env!(
        "CARGO_BIN_EXE_stackpad-app"
    )))
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let run = backend.start(&instance, tx).unwrap();
    let _guard = RunGuard { backend, run };
    let deadline = Instant::now() + Duration::from_secs(10);
    for (expected, marker) in [("prefix ", &first), ("prefix €", &second)] {
        loop {
            match rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("preview deadline")
            {
                ProcessEvent::LogPreview { line, .. } => {
                    assert_eq!(line.stream, OutputStream::Stdout);
                    assert!(!line.text.contains('\u{fffd}'));
                    assert!(!line.text.contains('\r'));
                    if line.text == expected {
                        break;
                    }
                }
                ProcessEvent::Line { line, .. } => panic!("premature line: {line:?}"),
                ProcessEvent::Exited { exit, .. } => panic!("premature exit: {exit:?}"),
            }
        }
        fs::write(marker, "release").unwrap();
    }
    let mut lines = Vec::new();
    loop {
        match rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("exit deadline")
        {
            ProcessEvent::LogPreview { .. } => {}
            ProcessEvent::Line { line, .. } => lines.push(line),
            ProcessEvent::Exited { exit, .. } => {
                assert_eq!(exit.code, 0);
                assert_eq!(exit.cause, ProcessExitCause::Unrequested);
                break;
            }
        }
    }
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].stream, OutputStream::Stdout);
    assert_eq!(lines[0].text, "prefix €");
}

fn start_lifecycle_run(
    temp: &TempDir,
    name: &str,
    mode: &str,
) -> (RunGuard, mpsc::Receiver<ProcessEvent>, PathBuf) {
    let marker = temp.0.join(format!("{name}.pid"));
    let instance = Instance {
        id: InstanceId::new(name.into()).unwrap(),
        name: name.into(),
        working_dir: temp.0.clone(),
        stack: DetectedStack::Cargo,
        command: Command {
            executable: helper(),
            args: vec![mode.into(), marker.to_str().unwrap().into()],
        },
        flags: Vec::new(),
        environment: Default::default(),
        manual_url: None,
    };
    let backend = stackpad_core::process::make_windows_cargo_terminal_backend(PathBuf::from(env!(
        "CARGO_BIN_EXE_stackpad-app"
    )))
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let run = backend.start(&instance, tx).unwrap();
    (RunGuard { backend, run }, rx, marker)
}

fn descendant_pid(marker: &std::path::Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = fs::read_to_string(marker)
            && let Ok(pid) = text.parse()
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "descendant marker deadline");
        std::thread::yield_now();
    }
}

fn wait_exit(rx: &mpsc::Receiver<ProcessEvent>) -> stackpad_core::model::ProcessExit {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let ProcessEvent::Exited { exit, .. } = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("exit event deadline")
        {
            return exit;
        }
    }
}

fn process_handle(pid: u32) -> std::os::windows::io::OwnedHandle {
    use std::os::windows::io::FromRawHandle;
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
    }
    // SAFETY: OpenProcess receives a PID reported by our owned child; no pointers.
    let handle = unsafe { OpenProcess(0x0010_0000, 0, pid) };
    assert!(!handle.is_null(), "open owned descendant");
    // SAFETY: OpenProcess returned a newly owned process handle.
    unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(handle) }
}

fn assert_process_ended(handle: &std::os::windows::io::OwnedHandle) {
    use std::os::windows::io::AsRawHandle;
    unsafe extern "system" {
        fn WaitForSingleObject(handle: *mut std::ffi::c_void, millis: u32) -> u32;
    }
    // SAFETY: the owned process handle remains valid throughout the bounded wait.
    assert_eq!(
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 10_000) },
        0,
        "descendant still alive"
    );
}

fn assert_process_alive(handle: &std::os::windows::io::OwnedHandle) {
    use std::os::windows::io::AsRawHandle;
    unsafe extern "system" {
        fn WaitForSingleObject(handle: *mut std::ffi::c_void, millis: u32) -> u32;
    }
    // SAFETY: the owned process handle remains valid throughout this nonblocking check.
    assert_eq!(
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) },
        258,
        "sibling descendant exited"
    );
}

#[test]
fn natural_root_exit_cleans_descendant_holding_output_pipes() {
    let temp = TempDir::new();
    let (_guard, rx, marker) = start_lifecycle_run(&temp, "natural", "inherited-pipes-root");
    let descendant = process_handle(descendant_pid(&marker));
    let exit = wait_exit(&rx);
    assert_eq!(exit.code, 37);
    assert_eq!(exit.cause, ProcessExitCause::Unrequested);
    assert_process_ended(&descendant);
}

#[test]
fn app_stop_cleans_owned_descendant_without_stopping_sibling() {
    let temp = TempDir::new();
    let (first, rx, marker) = start_lifecycle_run(&temp, "first", "inherited-pipes-hold");
    let (sibling, sibling_rx, sibling_marker) =
        start_lifecycle_run(&temp, "sibling", "inherited-pipes-hold");
    let descendant = process_handle(descendant_pid(&marker));
    let sibling_descendant = process_handle(descendant_pid(&sibling_marker));
    first.backend.stop(first.run.as_ref()).unwrap();
    assert_eq!(wait_exit(&rx).cause, ProcessExitCause::RequestedStop);
    assert_process_ended(&descendant);
    assert_process_alive(&sibling_descendant);
    assert!(
        sibling_rx
            .try_iter()
            .all(|event| !matches!(event, ProcessEvent::Exited { .. })),
        "sibling exited"
    );
    sibling.backend.stop(sibling.run.as_ref()).unwrap();
    assert_eq!(
        wait_exit(&sibling_rx).cause,
        ProcessExitCause::RequestedStop
    );
    assert_process_ended(&sibling_descendant);
}
