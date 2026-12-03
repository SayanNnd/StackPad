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
        .env("APPDATA", root.join("appdata"))
        .output()
        .expect("run stackpad-cli run-project")
}

fn app_data(root: &Path) -> PathBuf {
    root.join("appdata").join("stackpad")
}

fn assert_saved_project(root: &Path, expected_root: &Path, expected_instance_dir: &Path) {
    let store = stackpad_core::store::ProjectStore::open(app_data(root).join("projects.json"));
    let projects = store.list().expect("list saved projects");
    assert_eq!(projects.len(), 1, "expected exactly one saved project");
    let project = &projects[0].project;
    assert_eq!(
        project.root,
        expected_root
            .canonicalize()
            .expect("canonical project root")
    );
    assert_eq!(project.instances.len(), 1);
    assert_eq!(project.instances[0].name, "frontend");
    assert_eq!(project.instances[0].working_dir, expected_instance_dir);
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
fn cargo_draft_reaches_process_backend_with_arguments_and_working_directory() {
    let temp = TempDir::new();
    let bin = temp.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::copy(helper(), bin.join("cargo.exe")).unwrap();
    let root = temp.0.join("cargo project");
    fs::create_dir_all(root.join("src")).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/cargo-single");
    fs::copy(fixture.join("Cargo.toml"), root.join("Cargo.toml")).unwrap();
    fs::copy(fixture.join("src/main.rs"), root.join("src/main.rs")).unwrap();
    fs::write(root.join("cargo-cwd.marker"), b"").unwrap();

    let output = run_project(&temp.0, &root);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        normalized(&output.stdout),
        normalized(&output.stderr)
    );
    assert!(normalized(&output.stdout).contains("cargo arguments and cwd verified"));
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
        .env("APPDATA", temp.0.join("appdata"))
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

#[test]
fn run_project_detects_saves_reuses_and_logs_project() {
    let temp = TempDir::new();
    install_npm_alias(&temp.0);
    let root = temp.0.join("workspace");
    let frontend = project(&root, "frontend", 0);
    fs::write(frontend.join("skip-peer-wait"), b"").expect("skip peer wait");

    let first = run_project(&temp.0, &root);
    assert_eq!(
        first.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        normalized(&first.stdout),
        normalized(&first.stderr)
    );
    assert!(normalized(&first.stdout).contains("[frontend] frontend package stdout"));

    assert_saved_project(&temp.0, &root, &frontend);

    fs::remove_file(frontend.join("package.json")).expect("remove detection marker");
    let second = run_project(&temp.0, &root);
    assert_eq!(
        second.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        normalized(&second.stdout),
        normalized(&second.stderr)
    );
    assert!(normalized(&second.stdout).contains("[frontend] frontend package stdout"));
    assert_saved_project(&temp.0, &root, &frontend);

    fn find_log(directory: &Path) -> Option<PathBuf> {
        for entry in fs::read_dir(directory).ok()?.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                if let Some(log) = find_log(&path) {
                    return Some(log);
                }
            } else if path.extension().is_some_and(|extension| extension == "log") {
                return Some(path);
            }
        }
        None
    }
    let log = find_log(&app_data(&temp.0)).expect("saved instance log");
    let log = fs::read_to_string(log).expect("read saved instance log");
    assert!(log.contains("[stdout] frontend package stdout"), "{log}");
    assert!(log.contains("[stderr] frontend package stderr"), "{log}");
}

#[test]
fn run_project_drains_queued_output_and_reports_launch_failures() {
    use stackpad_core::{
        model::{
            Command as InstanceCommand, DetectedStack, Instance, InstanceId, Project, ProjectId,
        },
        store::ProjectStore,
    };
    use std::{
        io::Read,
        process::Stdio,
        time::{Duration, Instant},
    };

    let temp = TempDir::new();
    let root = temp.0.join("workspace");
    fs::create_dir_all(&root).expect("create workspace");
    let identity = root.canonicalize().expect("canonical workspace");
    let output_id = InstanceId::new("output".into()).expect("output instance id");
    let mut instances = vec![Instance {
        id: output_id,
        name: "output".into(),
        working_dir: root.clone(),
        stack: DetectedStack::Node,
        command: InstanceCommand {
            executable: helper(),
            args: vec!["print-lines".into(), "10000".into()],
        },
        flags: Vec::new(),
        environment: Default::default(),
        manual_url: None,
    }];
    for index in 0..64 {
        instances.push(Instance {
            id: InstanceId::new(format!("missing-{index}")).expect("failure instance id"),
            name: format!("missing-{index}"),
            working_dir: root.clone(),
            stack: DetectedStack::Node,
            command: InstanceCommand {
                executable: root.join(format!("missing-{index}.exe")),
                args: Vec::new(),
            },
            flags: Vec::new(),
            environment: Default::default(),
            manual_url: None,
        });
    }
    let project_id = ProjectId::new("queued-output".into()).expect("project id");
    let mut store = ProjectStore::open(app_data(&temp.0).join("projects.json"));
    store
        .add_metadata(&Project {
            id: project_id.clone(),
            name: "queued-output".into(),
            root: identity,
            instances: Vec::new(),
            last_run: None,
        })
        .expect("save project metadata");
    for instance in &instances {
        store
            .add_instance_metadata(&project_id, instance)
            .expect("save instance metadata");
    }

    let mut child = Command::new(env!("CARGO_BIN_EXE_stackpad-cli"))
        .arg("run-project")
        .arg(&root)
        .current_dir(&temp.0)
        .env("APPDATA", temp.0.join("appdata"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn run-project");
    let stdout = child.stdout.take().expect("CLI stdout");
    let stderr = child.stderr.take().expect("CLI stderr");
    let stdout_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        std::io::BufReader::new(stdout)
            .read_to_end(&mut bytes)
            .expect("read CLI stdout");
        bytes
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        std::io::BufReader::new(stderr)
            .read_to_end(&mut bytes)
            .expect("read CLI stderr");
        bytes
    });

    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::yield_now(),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                panic!("run-project did not finish draining queued output before deadline");
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                panic!("poll run-project: {error}");
            }
        }
    };
    let stdout = normalized(&stdout_reader.join().expect("join stdout reader"));
    let stderr = normalized(&stderr_reader.join().expect("join stderr reader"));

    assert_eq!(
        status.code(),
        Some(1),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let stdout_lines = stdout.matches("[output] stdout ").count();
    let stderr_lines = stderr.matches("[output] stderr ").count();
    assert_eq!(
        stdout_lines, 10_000,
        "CLI forwarded {stdout_lines}/10000 stdout lines"
    );
    assert_eq!(
        stderr_lines, 10_000,
        "CLI forwarded {stderr_lines}/10000 stderr lines"
    );
}

#[test]
fn run_project_ctrl_c_stops_every_owned_instance() {
    use std::{os::windows::process::CommandExt, process::Stdio};

    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CTRL_C_EVENT: u32 = 0;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowThreadProcessId(window: *mut std::ffi::c_void, process_id: *mut u32) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleWindow() -> *mut std::ffi::c_void;
        fn FreeConsole() -> i32;
        fn AttachConsole(process_id: u32) -> i32;
        fn GenerateConsoleCtrlEvent(event: u32, process_group_id: u32) -> i32;
        fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> *mut std::ffi::c_void;
        fn WaitForSingleObject(handle: *mut std::ffi::c_void, milliseconds: u32) -> u32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }

    fn wait_for_workers(root: &Path, child: &mut std::process::Child) -> [u32; 2] {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            let pids = ["frontend", "backend"].map(|name| {
                fs::read_to_string(root.join(name).join("worker.pid"))
                    .ok()
                    .and_then(|pid| pid.parse().ok())
            });
            if let [Some(frontend), Some(backend)] = pids {
                return [frontend, backend];
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("run-project did not start both held helpers");
            }
            std::thread::yield_now();
        }
    }

    fn process_exited(pid: u32) -> bool {
        // SAFETY: PID comes from a test-owned helper; the returned handle is closed below.
        let handle =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            return true;
        }
        // SAFETY: handle is a valid process handle returned by OpenProcess.
        let exited = unsafe { WaitForSingleObject(handle, 0) == WAIT_OBJECT_0 };
        // SAFETY: handle is owned by this function.
        unsafe { CloseHandle(handle) };
        exited
    }

    let temp = TempDir::new();
    install_npm_alias(&temp.0);
    let root = temp.0.join("workspace");
    for name in ["frontend", "backend"] {
        let instance = project(&root, name, 0);
        fs::write(instance.join("hold"), b"").expect("hold helper");
    }

    let mut child = Command::new(env!("CARGO_BIN_EXE_stackpad-cli"))
        .arg("run-project")
        .arg(&root)
        .current_dir(&temp.0)
        .env("PATH", temp.0.join("bin"))
        .env("APPDATA", temp.0.join("appdata"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NEW_CONSOLE | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .expect("spawn private-console run-project");
    let pids = wait_for_workers(&root, &mut child);

    let mut original_console_pid = 0;
    // SAFETY: obtains the PID owning this test process's current console window.
    let original_window = unsafe { GetConsoleWindow() };
    if !original_window.is_null() {
        // SAFETY: output pointer is valid for the call.
        unsafe { GetWindowThreadProcessId(original_window, &mut original_console_pid) };
    }
    // SAFETY: detach only this test process, then attach to the test-owned CLI console.
    let detached = unsafe { FreeConsole() } != 0;
    // SAFETY: CLI owns a private console created for this test.
    let attached = unsafe { AttachConsole(child.id()) } != 0;
    if !attached {
        let _ = child.kill();
        let _ = child.wait();
        panic!("attach to private run-project console");
    }
    // SAFETY: CTRL_C_EVENT is broadcast only on this private console.
    let signaled = unsafe { GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) } != 0;
    // SAFETY: detach from the private console after dispatching the event.
    unsafe { FreeConsole() };
    if detached && original_console_pid != 0 {
        // SAFETY: restore this test process's original console.
        unsafe { AttachConsole(original_console_pid) };
    }
    if !signaled {
        let _ = child.kill();
        let _ = child.wait();
        panic!("send Ctrl+C to private run-project console");
    }

    let status = wait_cli(&mut child);
    assert_eq!(status.code(), Some(130), "run-project should report Ctrl+C");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while pids.iter().any(|pid| !process_exited(*pid)) {
        assert!(
            std::time::Instant::now() < deadline,
            "Ctrl+C left an owned helper process running: {pids:?}"
        );
        std::thread::yield_now();
    }
}
