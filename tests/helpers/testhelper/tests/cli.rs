use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

static TEMP_DIR_ID: AtomicU64 = AtomicU64::new(0);

#[cfg(windows)]
struct ConsoleIfNeeded(bool);

#[cfg(windows)]
impl ConsoleIfNeeded {
    fn new() -> Self {
        let mut process_ids = [0u32; 1];
        // SAFETY: process_ids is writable for the provided one-element capacity.
        if unsafe {
            windows_sys::Win32::System::Console::GetConsoleProcessList(
                process_ids.as_mut_ptr(),
                process_ids.len() as u32,
            )
        } == 0
        {
            // SAFETY: AllocConsole has no pointer arguments or preconditions beyond process state.
            assert_ne!(
                unsafe { windows_sys::Win32::System::Console::AllocConsole() },
                0,
                "allocate test console"
            );
            Self(true)
        } else {
            Self(false)
        }
    }
}

#[cfg(windows)]
impl Drop for ConsoleIfNeeded {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: this guard allocated the console and owns its cleanup.
            unsafe { windows_sys::Win32::System::Console::FreeConsole() };
        }
    }
}

struct ChildGuard(Child);

#[cfg(windows)]
struct ProcessHandleGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for ProcessHandleGuard {
    fn drop(&mut self) {
        // SAFETY: this guard owns a valid process handle opened with PROCESS_TERMINATE.
        unsafe {
            windows_sys::Win32::System::Threading::TerminateProcess(self.0, 1);
        }
        // SAFETY: this guard owns the process handle; the wait is bounded to two seconds.
        unsafe {
            windows_sys::Win32::System::Threading::WaitForSingleObject(self.0, 2_000);
        }
        // SAFETY: this guard closes the valid handle it owns.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
struct EventHandleGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for EventHandleGuard {
    fn drop(&mut self) {
        // SAFETY: this guard owns the valid event handle returned by OpenEventW.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
struct CtrlBreakOnDrop {
    process_group: u32,
    armed: bool,
}

#[cfg(windows)]
impl Drop for CtrlBreakOnDrop {
    fn drop(&mut self) {
        if self.armed {
            // SAFETY: the test console remains alive and this ID is the child's process group.
            unsafe {
                windows_sys::Win32::System::Console::GenerateConsoleCtrlEvent(
                    windows_sys::Win32::System::Console::CTRL_BREAK_EVENT,
                    self.process_group,
                );
            }
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if self.0.try_wait().ok().flatten().is_some() {
                    break;
                }
                thread::yield_now();
            }
        }
    }
}

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(format!(
                "stackpad concurrent lines {} {}",
                std::process::id(),
                TEMP_DIR_ID.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create temp directory: {error}"),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait_bounded(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(status) = child.try_wait().expect("poll helper status") {
            return status;
        }
        assert!(
            Instant::now() < deadline,
            "helper did not exit before deadline"
        );
        thread::yield_now();
    }
}

fn run(args: &[&str]) -> std::process::Output {
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr = child.0.stderr.take().expect("piped stderr");
    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stdout)
            .read_to_end(&mut output)
            .expect("read stdout");
        let _ = stdout_tx.send(output);
    });
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr)
            .read_to_end(&mut output)
            .expect("read stderr");
        let _ = stderr_tx.send(output);
    });
    let status = wait_bounded(&mut child.0);
    let stdout = stdout_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("stdout reader deadline");
    let stderr = stderr_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("stderr reader deadline");

    std::process::Output {
        status,
        stdout,
        stderr,
    }
}

fn spawn_captured(
    args: &[&str],
    cwd: &std::path::Path,
) -> (ChildGuard, mpsc::Receiver<Vec<u8>>, mpsc::Receiver<Vec<u8>>) {
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr = child.0.stderr.take().expect("piped stderr");
    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stdout)
            .read_to_end(&mut output)
            .expect("read stdout");
        let _ = stdout_tx.send(output);
    });
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr)
            .read_to_end(&mut output)
            .expect("read stderr");
        let _ = stderr_tx.send(output);
    });
    (child, stdout_rx, stderr_rx)
}

fn collect_captured(
    stdout: mpsc::Receiver<Vec<u8>>,
    stderr: mpsc::Receiver<Vec<u8>>,
) -> (Vec<u8>, Vec<u8>) {
    (
        stdout
            .recv_timeout(Duration::from_secs(2))
            .expect("stdout reader deadline"),
        stderr
            .recv_timeout(Duration::from_secs(2))
            .expect("stderr reader deadline"),
    )
}

#[test]
fn print_lines_writes_independent_stdout_and_stderr() {
    let output = run(&["print-lines", "2"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"stdout 1\nstdout 2\n");
    assert_eq!(output.stderr, b"stderr 1\nstderr 2\n");
}

#[test]
fn exit_returns_the_requested_code_without_output() {
    let output = run(&["exit", "7"]);

    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.stdout, b"");
    assert_eq!(output.stderr, b"");
}

#[test]
fn invalid_numeric_arguments_report_specific_errors() {
    for args in [
        &["print-lines", "bad"][..],
        &["print-lines", "-1"][..],
        &["exit", "bad"][..],
        &["exit", "-1"][..],
    ] {
        let output = run(args);

        assert_eq!(output.status.code(), Some(2), "args: {args:?}");
        assert_eq!(output.stdout, b"", "args: {args:?}");
        assert_eq!(
            output.stderr, b"testhelper: invalid command or arguments\n",
            "args: {args:?}"
        );
    }
}

#[test]
fn unknown_or_missing_arguments_report_specific_errors() {
    for args in [
        &[][..],
        &["unknown"][..],
        &["print-lines"][..],
        &["exit"][..],
    ] {
        let output = run(args);

        assert_eq!(output.status.code(), Some(2), "args: {args:?}");
        assert_eq!(output.stdout, b"", "args: {args:?}");
        assert_eq!(
            output.stderr, b"testhelper: invalid command or arguments\n",
            "args: {args:?}"
        );
    }
}

#[test]
fn emit_writes_text_to_stdout_only() {
    let output = run(&["emit", "hello from helper"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"hello from helper\n");
    assert_eq!(output.stderr, b"");
}

#[test]
fn argv_check_preserves_arguments_and_reports_missing_cwd_marker() {
    let output = run(&["argv-check", "argument with spaces", "--mode", "fast"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        output.stdout,
        b"argc=4\ncwd-marker=missing\narg=argv-check\narg=argument with spaces\narg=--mode\narg=fast\n"
    );
    assert_eq!(output.stderr, b"");
}

#[test]
fn slow_output_writes_three_lines_to_stdout_only() {
    let output = run(&["slow-output"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"stdout 1\nstdout 2\nstdout 3\n");
    assert_eq!(output.stderr, b"");
}

#[test]
fn slow_output_step_waits_for_stdin_between_lines() {
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .args(["slow-output", "--step"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let mut stdin = child.0.stdin.take().expect("piped stdin");
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr_pipe = child.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();

    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    let stderr_reader = thread::spawn(move || {
        let mut output = Vec::new();
        let mut reader = BufReader::new(stderr_pipe);
        reader.read_to_end(&mut output).expect("read stderr");
        output
    });

    assert_eq!(
        line_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("first line")
            .expect("read first line"),
        "stdout 1"
    );
    for expected in ["stdout 2", "stdout 3"] {
        assert!(
            line_rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "received {expected} before an stdin byte"
        );
        stdin.write_all(b"x").expect("write stdin byte");
        stdin.flush().expect("flush stdin byte");
        assert_eq!(
            line_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("next line")
                .expect("read next line"),
            expected
        );
    }

    drop(stdin);
    assert_eq!(wait_bounded(&mut child.0).code(), Some(0));
    assert_eq!(stderr_reader.join().expect("join stderr reader"), b"");
}

#[test]
fn slow_output_step_exits_with_error_when_stdin_closes() {
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .args(["slow-output", "--step"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdin = child.0.stdin.take().expect("piped stdin");
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr_pipe = child.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();

    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    let stderr_reader = thread::spawn(move || {
        let mut output = Vec::new();
        let mut reader = BufReader::new(stderr_pipe);
        reader.read_to_end(&mut output).expect("read stderr");
        output
    });

    assert_eq!(
        line_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("first line")
            .expect("read first line"),
        "stdout 1"
    );
    drop(stdin);
    assert_eq!(wait_bounded(&mut child.0).code(), Some(1));
    assert!(
        matches!(
            line_rx.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ),
        "expected no further stdout"
    );
    assert_eq!(stderr_reader.join().expect("join stderr reader"), b"");
}

#[test]
fn concurrent_lines_waits_for_release_and_writes_ordered_lines() {
    let temp_dir = TempDir::new();
    let ready = temp_dir.0.join("ready marker");
    let release = temp_dir.0.join("release marker");
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .args([
                "concurrent-lines",
                "alpha",
                ready.to_str().expect("ready path"),
                release.to_str().expect("release path"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr_pipe = child.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    let stderr_reader = thread::spawn(move || {
        let mut output = Vec::new();
        let mut reader = BufReader::new(stderr_pipe);
        reader.read_to_end(&mut output).expect("read stderr");
        output
    });

    let deadline = Instant::now() + Duration::from_secs(2);
    while !ready.exists() {
        assert!(
            Instant::now() < deadline,
            "ready marker was not created before deadline"
        );
        thread::yield_now();
    }
    assert!(
        line_rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "stdout arrived before release marker"
    );
    std::fs::write(&release, b"").expect("create release marker");

    for number in 1..=20 {
        assert_eq!(
            line_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("next stdout line")
                .expect("read stdout line"),
            format!("alpha:{number}")
        );
    }
    assert_eq!(wait_bounded(&mut child.0).code(), Some(0));
    assert!(
        matches!(
            line_rx.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ),
        "unexpected additional stdout"
    );
    assert_eq!(stderr_reader.join().expect("join stderr reader"), b"");
}

#[test]
fn package_command_helpers_wait_for_peer_and_preserve_outputs() {
    let temp_dir = TempDir::new();
    let frontend = temp_dir.0.join("frontend");
    let backend = temp_dir.0.join("backend");
    std::fs::create_dir(&frontend).expect("create frontend directory");
    std::fs::create_dir(&backend).expect("create backend directory");
    std::fs::write(frontend.join("exit-code"), b"7").expect("write frontend exit code");
    std::fs::write(backend.join("exit-code"), b"0").expect("write backend exit code");

    let (mut frontend_child, frontend_stdout, frontend_stderr) =
        spawn_captured(&["package-command", "run", "dev"], &frontend);
    let (mut backend_child, backend_stdout, backend_stderr) =
        spawn_captured(&["package-command", "run", "dev"], &backend);

    let deadline = Instant::now() + Duration::from_secs(10);
    while !frontend.join("ready").exists() || !backend.join("ready").exists() {
        assert!(
            Instant::now() < deadline,
            "package helpers did not both create ready markers"
        );
        thread::yield_now();
    }

    assert_eq!(wait_bounded(&mut frontend_child.0).code(), Some(7));
    assert_eq!(wait_bounded(&mut backend_child.0).code(), Some(0));
    let (frontend_out, frontend_err) = collect_captured(frontend_stdout, frontend_stderr);
    let (backend_out, backend_err) = collect_captured(backend_stdout, backend_stderr);
    assert_eq!(
        frontend_out,
        b"draft=frontend cwd=frontend\nfrontend package stdout\n"
    );
    assert_eq!(frontend_err, b"frontend package stderr\n");
    assert_eq!(
        backend_out,
        b"draft=backend cwd=backend\nbackend package stdout\n"
    );
    assert_eq!(backend_err, b"backend package stderr\n");
}

#[cfg(windows)]
#[test]
fn package_command_runs_when_helper_is_invoked_as_npm_exe() {
    let temp_dir = TempDir::new();
    let frontend = temp_dir.0.join("frontend");
    let backend = temp_dir.0.join("backend");
    let bin = temp_dir.0.join("bin");
    std::fs::create_dir(&frontend).expect("create frontend directory");
    std::fs::create_dir(&backend).expect("create backend directory");
    std::fs::create_dir(&bin).expect("create fake package-manager directory");
    std::fs::write(frontend.join("skip-peer-wait"), b"").expect("skip peer wait");
    std::fs::write(frontend.join("exit-code"), b"0").expect("write exit code");
    std::fs::copy(
        env!("CARGO_BIN_EXE_stackpad-testhelper"),
        bin.join("npm.exe"),
    )
    .expect("copy helper as npm.exe");

    let output = Command::new(bin.join("npm.exe"))
        .args(["run", "dev"])
        .current_dir(&frontend)
        .output()
        .expect("invoke npm.exe alias");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        output.stdout,
        b"draft=frontend cwd=frontend\nfrontend package stdout\n"
    );
    assert_eq!(output.stderr, b"frontend package stderr\n");
    assert_eq!(
        std::fs::read_to_string(frontend.join("exited")).expect("read exit marker"),
        "0"
    );
}

#[cfg(windows)]
#[test]
fn package_command_hold_reports_pid_and_waits_for_marker_removal() {
    let temp_dir = TempDir::new();
    let frontend = temp_dir.0.join("frontend");
    std::fs::create_dir(&frontend).expect("create frontend directory");
    std::fs::write(frontend.join("skip-peer-wait"), b"").expect("skip peer wait");
    std::fs::write(frontend.join("hold"), b"").expect("create hold marker");
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .args(["package-command", "run", "dev"])
            .current_dir(&frontend)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr_pipe = child.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    let stderr_reader = thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr_pipe)
            .read_to_end(&mut output)
            .expect("read stderr");
        output
    });

    let pid_path = frontend.join("worker.pid");
    let deadline = Instant::now() + Duration::from_secs(2);
    while !pid_path.exists() {
        assert!(
            Instant::now() < deadline,
            "worker PID marker was not created"
        );
        thread::yield_now();
    }
    let pid = std::fs::read_to_string(pid_path)
        .expect("read worker PID")
        .parse::<u32>()
        .expect("parse worker PID");
    assert_eq!(pid, child.0.id());
    let stdout_lines: Vec<String> = [
        "draft=frontend cwd=frontend",
        "frontend package stdout",
        "held",
    ]
    .into_iter()
    .map(|expected| {
        assert_eq!(
            line_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("stdout line")
                .expect("read stdout line"),
            expected
        );
        expected.to_owned()
    })
    .collect();
    assert!(
        child.0.try_wait().expect("poll helper status").is_none(),
        "helper exited while hold marker exists"
    );
    std::fs::remove_file(frontend.join("hold")).expect("remove hold marker");
    assert_eq!(wait_bounded(&mut child.0).code(), Some(0));
    assert!(
        matches!(
            line_rx.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ),
        "unexpected additional stdout"
    );
    assert_eq!(
        stdout_lines.join("\n") + "\n",
        "draft=frontend cwd=frontend\nfrontend package stdout\nheld\n"
    );
    assert_eq!(
        stderr_reader.join().expect("join stderr reader"),
        b"frontend package stderr\n"
    );
}

#[test]
fn package_command_rejects_invalid_arguments_and_working_directory() {
    let temp_dir = TempDir::new();
    let frontend = temp_dir.0.join("frontend");
    let other = temp_dir.0.join("other");
    std::fs::create_dir(&frontend).expect("create frontend directory");
    std::fs::create_dir(&other).expect("create other directory");

    for (args, cwd, expected_stderr) in [
        (
            &["package-command", "run", "build"][..],
            frontend.as_path(),
            &b"testhelper: invalid package command arguments\n"[..],
        ),
        (
            &["package-command", "run", "dev"][..],
            other.as_path(),
            &b"testhelper: unexpected package working directory\n"[..],
        ),
    ] {
        let (mut child, stdout, stderr) = spawn_captured(args, cwd);
        assert_eq!(wait_bounded(&mut child.0).code(), Some(2));
        let (stdout, stderr) = collect_captured(stdout, stderr);
        assert!(stdout.is_empty());
        assert_eq!(stderr, expected_stderr);
    }
}

#[test]
fn callback_lines_streams_exact_stdout_and_stderr_bytes() {
    let temp_dir = TempDir::new();
    let marker = temp_dir.0.join("callback marker");
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .args(["callback-lines", marker.to_str().expect("marker path")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let mut stdout = child.0.stdout.take().expect("piped stdout");
    let stderr_pipe = child.0.stderr.take().expect("piped stderr");
    let (stdout_tx, stdout_rx) = mpsc::channel();
    let stdout_reader = thread::spawn(move || {
        let mut live = [0; 5];
        stdout.read_exact(&mut live).expect("read live marker");
        stdout_tx.send(live.to_vec()).expect("send live marker");
        let mut buffer = [0; 4096];
        loop {
            let count = stdout.read(&mut buffer).expect("read stdout remainder");
            if count == 0 {
                break;
            }
            if stdout_tx.send(buffer[..count].to_vec()).is_err() {
                break;
            }
        }
    });
    let stderr_reader = thread::spawn(move || {
        let mut output = Vec::new();
        let mut reader = BufReader::new(stderr_pipe);
        reader.read_to_end(&mut output).expect("read stderr");
        output
    });

    assert_eq!(
        stdout_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("live marker"),
        b"live\n"
    );
    assert!(
        stdout_rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "stdout remainder arrived before marker"
    );
    std::fs::write(&marker, b"").expect("create callback marker");

    let mut remainder = Vec::new();
    loop {
        match stdout_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(bytes) => remainder.extend(bytes),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("stdout did not close before deadline")
            }
        }
    }
    assert_eq!(
        remainder,
        [
            b"stdout-lf\nstdout-crlf\r\n\n".as_slice(),
            &vec![b'L'; 8192],
            b"\nstdout-final",
        ]
        .concat()
    );
    assert_eq!(wait_bounded(&mut child.0).code(), Some(0));
    stdout_reader.join().expect("join stdout reader");
    assert_eq!(
        stderr_reader.join().expect("join stderr reader"),
        b"stderr-lf\nstderr-crlf\r\n\nstderr-final"
    );
}

#[cfg(windows)]
#[test]
fn launch_check_reports_cwd_pipes_and_environment() {
    use std::os::windows::ffi::OsStrExt;

    let temp_dir = TempDir::new();
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .arg("launch-check")
            .current_dir(&temp_dir.0)
            .env("STACKPAD_PROCESS_TEST_VALUE", "override-value")
            .env("STACKPAD_PRESERVE_TEST_VALUE", "preserved-value")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr_pipe = child.0.stderr.take().expect("piped stderr");
    let stdout_reader = thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stdout)
            .read_to_end(&mut output)
            .expect("read stdout");
        output
    });
    let stderr_reader = thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr_pipe)
            .read_to_end(&mut output)
            .expect("read stderr");
        output
    });

    assert_eq!(wait_bounded(&mut child.0).code(), Some(0));
    assert!(stdout_reader.join().expect("join stdout reader").is_empty());
    assert!(stderr_reader.join().expect("join stderr reader").is_empty());

    let marker = std::fs::read(temp_dir.0.join("launch.marker")).expect("read launch marker");
    let mut offset = 0;
    let read_u32 = |bytes: &[u8], offset: &mut usize| {
        let end = *offset + 4;
        let value = u32::from_le_bytes(bytes[*offset..end].try_into().expect("u32 field"));
        *offset = end;
        value
    };
    let path_length = read_u32(&marker, &mut offset) as usize;
    assert!(path_length > 0 && path_length < 32768);
    let path_byte_length = (path_length + 1) * 2;
    let path_end = offset + path_byte_length;
    let path_bytes = &marker[offset..path_end];
    let path_units: Vec<u16> = (0..path_bytes.len())
        .step_by(2)
        .map(|index| u16::from_le_bytes([path_bytes[index], path_bytes[index + 1]]))
        .collect();
    offset = path_end;
    assert_eq!(path_units.last(), Some(&0));
    let expected_path: Vec<u16> = temp_dir
        .0
        .canonicalize()
        .expect("canonicalize temp directory")
        .as_os_str()
        .encode_wide()
        .collect();
    assert_eq!(&path_units[..path_length], expected_path);

    assert_ne!(read_u32(&marker, &mut offset), 0, "process ID");
    assert_eq!(
        (0..4)
            .map(|_| read_u32(&marker, &mut offset))
            .collect::<Vec<_>>(),
        [1, 1, 1, 1]
    );
    assert_eq!(offset, marker.len(), "unexpected trailing marker bytes");
}

#[cfg(windows)]
#[test]
fn launch_check_hold_keeps_child_running_after_marker() {
    let temp_dir = TempDir::new();
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .args(["launch-check", "hold"])
            .current_dir(&temp_dir.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr = child.0.stderr.take().expect("piped stderr");
    thread::spawn(move || {
        std::io::copy(&mut BufReader::new(stdout), &mut std::io::sink()).expect("drain stdout");
    });
    thread::spawn(move || {
        std::io::copy(&mut BufReader::new(stderr), &mut std::io::sink()).expect("drain stderr");
    });

    let marker = temp_dir.0.join("launch.marker");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "launch marker was not created before deadline"
        );
        thread::yield_now();
    }
    assert!(
        child.0.try_wait().expect("poll helper status").is_none(),
        "helper exited before the hold period completed"
    );
}

#[cfg(windows)]
#[test]
fn ignore_term_survives_targeted_ctrl_break_until_killed() {
    use std::os::windows::process::CommandExt;

    let _console = ConsoleIfNeeded::new();
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .arg("ignore-term")
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr_pipe = child.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr_pipe)
            .read_to_end(&mut output)
            .expect("drain stderr");
    });

    assert_eq!(
        line_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("ready line")
            .expect("read ready line"),
        "ready"
    );
    assert_ne!(child.0.id(), 0);
    // SAFETY: the test console is available and the child was started in its own process group.
    assert!(
        unsafe {
            windows_sys::Win32::System::Console::GenerateConsoleCtrlEvent(
                windows_sys::Win32::System::Console::CTRL_BREAK_EVENT,
                child.0.id(),
            )
        } != 0,
        "send Ctrl+Break to helper process group"
    );
    assert_eq!(
        line_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("ack line")
            .expect("read ack line"),
        "ack"
    );
    let deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < deadline {
        assert!(
            child.0.try_wait().expect("poll helper status").is_none(),
            "helper exited after Ctrl+Break"
        );
        thread::yield_now();
    }
}

#[cfg(windows)]
#[test]
fn cooperative_stop_exits_after_targeted_ctrl_break() {
    use std::os::windows::process::CommandExt;

    let _console = ConsoleIfNeeded::new();
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .arg("cooperative-stop")
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = child.0.stdout.take().expect("piped stdout");
    let stderr_pipe = child.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr_pipe)
            .read_to_end(&mut output)
            .expect("drain stderr");
    });

    assert_eq!(
        line_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("ready line")
            .expect("read ready line"),
        "ready"
    );
    // SAFETY: the test console is available and child runs in its own process group.
    assert_ne!(
        unsafe {
            windows_sys::Win32::System::Console::GenerateConsoleCtrlEvent(
                windows_sys::Win32::System::Console::CTRL_BREAK_EVENT,
                child.0.id(),
            )
        },
        0,
        "send Ctrl+Break to helper process group"
    );
    assert_eq!(
        line_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("ack line")
            .expect("read ack line"),
        "ack"
    );
    assert_eq!(wait_bounded(&mut child.0).code(), Some(37));
}

#[cfg(windows)]
#[test]
fn quick_stop_grandchild_acknowledges_and_exits_gracefully() {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, os::windows::process::CommandExt};
    use windows_sys::Win32::{
        Foundation::WAIT_OBJECT_0,
        System::Threading::{
            GetExitCodeProcess, OpenEventW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, SYNCHRONIZATION_SYNCHRONIZE,
            WaitForSingleObject,
        },
    };

    let _console = ConsoleIfNeeded::new();
    let mut launcher = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .arg("quick-stop-grandchild")
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let mut ctrl_break = CtrlBreakOnDrop {
        process_group: launcher.0.id(),
        armed: true,
    };
    let stdout = launcher.0.stdout.take().expect("piped stdout");
    let stderr_pipe = launcher.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr_pipe)
            .read_to_end(&mut output)
            .expect("drain stderr");
    });

    let descendant_pid: u32 = line_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("descendant PID line")
        .expect("read descendant PID line")
        .parse()
        .expect("parse descendant PID");
    assert_ne!(descendant_pid, 0, "descendant PID");
    // SAFETY: PID came from the helper; request only terminate, query, and synchronize rights.
    let descendant_handle = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            descendant_pid,
        )
    };
    assert!(!descendant_handle.is_null(), "open descendant process");
    let _descendant = ProcessHandleGuard(descendant_handle);
    assert!(
        launcher
            .0
            .try_wait()
            .expect("poll launcher status")
            .is_none(),
        "launcher exited before Ctrl+Break"
    );
    // SAFETY: descendant_handle is valid and owned by _descendant.
    assert_eq!(
        unsafe { WaitForSingleObject(descendant_handle, 0) },
        windows_sys::Win32::Foundation::WAIT_TIMEOUT,
        "descendant should be alive before Ctrl+Break"
    );

    let ack_name: Vec<u16> = OsStr::new(&format!("Local\\StackPad-6-3-ack-{}", launcher.0.id()))
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: ack_name is a valid NUL-terminated UTF-16 event name.
    let ack_handle = unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, ack_name.as_ptr()) };
    assert!(!ack_handle.is_null(), "open descendant ack event");
    let _ack = EventHandleGuard(ack_handle);

    // SAFETY: the test console is available and launcher runs in its own process group.
    assert_ne!(
        unsafe {
            windows_sys::Win32::System::Console::GenerateConsoleCtrlEvent(
                windows_sys::Win32::System::Console::CTRL_BREAK_EVENT,
                launcher.0.id(),
            )
        },
        0,
        "send Ctrl+Break to launcher process group"
    );
    // SAFETY: ack_handle is valid and owned by _ack; wait is bounded to five seconds.
    assert_eq!(
        unsafe { WaitForSingleObject(ack_handle, 5_000) },
        WAIT_OBJECT_0,
        "descendant did not acknowledge Ctrl+Break before deadline"
    );
    assert_eq!(wait_bounded(&mut launcher.0).code(), Some(37));
    // SAFETY: descendant_handle is valid and owned by descendant; wait is bounded to five seconds.
    assert_eq!(
        unsafe { WaitForSingleObject(descendant_handle, 5_000) },
        WAIT_OBJECT_0,
        "descendant did not exit before deadline"
    );
    let mut exit_code = 0;
    // SAFETY: descendant_handle is valid and exit_code is writable.
    assert_ne!(
        unsafe { GetExitCodeProcess(descendant_handle, &mut exit_code) },
        0,
        "read descendant exit code"
    );
    assert_eq!(exit_code, 49);
    ctrl_break.armed = false;
}

#[cfg(windows)]
#[test]
fn spawn_grandchild_reports_live_child_process() {
    use windows_sys::Win32::{
        Foundation::{WAIT_EVENT, WAIT_TIMEOUT},
        System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, WaitForSingleObject,
        },
    };

    let mut launcher = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .arg("spawn-grandchild")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = launcher.0.stdout.take().expect("piped stdout");
    let stderr_pipe = launcher.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr_pipe)
            .read_to_end(&mut output)
            .expect("drain stderr");
    });

    let child_pid: u32 = line_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("grandchild PID line")
        .expect("read grandchild PID line")
        .parse()
        .expect("parse grandchild PID");
    assert_ne!(child_pid, 0, "grandchild PID");
    // SAFETY: child_pid came from the helper; request only termination and synchronization rights.
    let process_handle =
        unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, child_pid) };
    assert!(!process_handle.is_null(), "open grandchild process");
    let _grandchild = ProcessHandleGuard(process_handle);

    // SAFETY: process_handle is valid and owned by _grandchild.
    assert_eq!(
        unsafe { WaitForSingleObject(process_handle, 0) },
        WAIT_TIMEOUT as WAIT_EVENT,
        "grandchild should still be running"
    );
    assert!(
        launcher
            .0
            .try_wait()
            .expect("poll launcher status")
            .is_none(),
        "launcher exited before its grandchild"
    );
}

#[cfg(windows)]
#[test]
fn spawn_cpu_child_accumulates_cpu_time_and_stays_running() {
    use windows_sys::Win32::{
        Foundation::{FILETIME, WAIT_EVENT, WAIT_TIMEOUT},
        System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE, WaitForSingleObject,
        },
    };

    let mut launcher = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .arg("spawn-cpu-child")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = launcher.0.stdout.take().expect("piped stdout");
    let stderr_pipe = launcher.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr_pipe)
            .read_to_end(&mut output)
            .expect("drain stderr");
    });

    let child_pid: u32 = line_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("CPU child PID line")
        .expect("read CPU child PID line")
        .parse()
        .expect("parse CPU child PID");
    assert_ne!(child_pid, 0, "CPU child PID");
    // SAFETY: child_pid came from the helper; request only terminate, query, and synchronize rights.
    let process_handle = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            child_pid,
        )
    };
    assert!(!process_handle.is_null(), "open CPU child process");
    let _cpu_child = ProcessHandleGuard(process_handle);

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: process_handle is valid and all four FILETIME outputs are writable.
        assert_ne!(
            unsafe {
                GetProcessTimes(
                    process_handle,
                    &mut creation,
                    &mut exit,
                    &mut kernel,
                    &mut user,
                )
            },
            0,
            "read CPU child process times"
        );
        let ticks =
            |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        if ticks(kernel) + ticks(user) >= 2_000_000 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "CPU child did not accumulate 200 ms CPU time before deadline"
        );
        thread::yield_now();
    }

    // SAFETY: process_handle is valid and owned by _cpu_child.
    assert_eq!(
        unsafe { WaitForSingleObject(process_handle, 0) },
        WAIT_TIMEOUT as WAIT_EVENT,
        "CPU child should still be running"
    );
    assert!(
        launcher
            .0
            .try_wait()
            .expect("poll launcher status")
            .is_none(),
        "launcher exited before its CPU child"
    );
}

#[cfg(windows)]
#[test]
fn spawn_memory_grandchild_reaches_expected_working_set() {
    use windows_sys::Win32::{
        Foundation::{WAIT_EVENT, WAIT_TIMEOUT},
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                PROCESS_TERMINATE, WaitForSingleObject,
            },
        },
    };

    let mut launcher = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_stackpad-testhelper"))
            .arg("spawn-memory-grandchild")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stackpad-testhelper"),
    );
    let stdout = launcher.0.stdout.take().expect("piped stdout");
    let stderr_pipe = launcher.0.stderr.take().expect("piped stderr");
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stderr_pipe)
            .read_to_end(&mut output)
            .expect("drain stderr");
    });

    let child_pid: u32 = line_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("memory child PID line")
        .expect("read memory child PID line")
        .parse()
        .expect("parse memory child PID");
    assert_ne!(child_pid, 0, "memory child PID");
    // SAFETY: child_pid came from the helper; request only terminate, query, and synchronize rights.
    let process_handle = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            child_pid,
        )
    };
    assert!(!process_handle.is_null(), "open memory child process");
    let _memory_child = ProcessHandleGuard(process_handle);

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut counters = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        // SAFETY: process_handle is valid and counters is writable with cb set to its size.
        assert_ne!(
            unsafe { GetProcessMemoryInfo(process_handle, &mut counters, counters.cb,) },
            0,
            "read memory child working set"
        );
        if counters.WorkingSetSize >= 48 * 1024 * 1024 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "memory child did not reach 48 MiB working set before deadline"
        );
        thread::yield_now();
    }

    // SAFETY: process_handle is valid and owned by _memory_child.
    assert_eq!(
        unsafe { WaitForSingleObject(process_handle, 0) },
        WAIT_TIMEOUT as WAIT_EVENT,
        "memory child should still be running"
    );
    assert!(
        launcher
            .0
            .try_wait()
            .expect("poll launcher status")
            .is_none(),
        "launcher exited before its memory child"
    );
}
