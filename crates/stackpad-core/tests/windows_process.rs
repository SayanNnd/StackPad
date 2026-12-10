#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg(windows)]

use std::collections::BTreeMap;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use stackpad_core::{model, process};

static CONSOLE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetConsoleProcessList(process_ids: *mut u32, process_count: u32) -> u32;
    fn GetStdHandle(handle_type: u32) -> *mut std::ffi::c_void;
    fn AllocConsole() -> i32;
    fn FreeConsole() -> i32;
    fn SetStdHandle(handle_type: u32, handle: *mut std::ffi::c_void) -> i32;
}

const STD_HANDLES: [u32; 3] = [(-10_i32) as u32, (-11_i32) as u32, (-12_i32) as u32];

fn standard_handles() -> [*mut std::ffi::c_void; 3] {
    STD_HANDLES.map(|kind| {
        // SAFETY: GetStdHandle accepts one of the documented standard-handle constants.
        unsafe { GetStdHandle(kind) }
    })
}

fn assert_consoleless_host() {
    let mut process_ids = [0];
    // SAFETY: process_ids is writable for the one-element capacity.
    assert_eq!(
        unsafe { GetConsoleProcessList(process_ids.as_mut_ptr(), process_ids.len() as u32) },
        0,
        "Windows GUI test host must not be attached to a console"
    );
}

fn wait_for_file(path: &std::path::Path, message: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() {
        assert!(Instant::now() < deadline, "{message}");
        std::thread::yield_now();
    }
}

fn helper_exe() -> std::path::PathBuf {
    std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe")
}

#[test]
fn crash_closes_job_and_terminates_tree() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::process::{Command, Stdio};

    fn held(path: &std::path::Path) -> bool {
        match std::fs::OpenOptions::new()
            .write(true)
            .share_mode(0)
            .open(path)
        {
            Ok(_) => false,
            Err(error) if error.raw_os_error() == Some(32) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => panic!("open witness {}: {error}", path.display()),
        }
    }

    const MARKER: &str = "STACKPAD_CRASH_TEST_MARKER";
    if let Some(marker) = std::env::var_os(MARKER) {
        let path = std::path::PathBuf::from(marker);
        let dir = path.parent().unwrap();
        let instance = metrics_instance("crash-tree", helper_exe(), "crash-tree", dir);
        let backend = process::make_windows_backend();
        let (events, _received) = mpsc::channel();
        let _run = backend.start(&instance, events).expect("start tree");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !held(&dir.join("root")) || !held(&dir.join("leaf")) {
            assert!(Instant::now() < deadline, "tree readiness timed out");
            std::thread::yield_now();
        }
        std::fs::write(&path, "ready").unwrap();
        std::thread::park_timeout(Duration::from_secs(20));
        panic!("crash host was not terminated");
    }

    struct Cleanup {
        host: std::process::Child,
        dir: std::path::PathBuf,
        complete: bool,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::write(self.dir.join("stop"), "stop");
            let _ = self.host.kill();
            let _ = self.host.wait();
            if !self.complete {
                // Allow any started helper to observe stop or reach its independent deadline.
                let deadline = Instant::now() + Duration::from_secs(65);
                while Instant::now() < deadline {
                    std::thread::park_timeout(deadline.saturating_duration_since(Instant::now()));
                }
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("stackpad-crash-{}-{unique}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let marker = dir.join("ready");
    let host = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "crash_closes_job_and_terminates_tree",
            "--nocapture",
        ])
        .env(MARKER, &marker)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn crash host");
    let mut cleanup = Cleanup {
        host,
        dir,
        complete: false,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(
            cleanup.host.try_wait().unwrap().is_none(),
            "crash host exited before readiness"
        );
        assert!(Instant::now() < deadline, "crash host readiness timed out");
        std::thread::yield_now();
    }
    let witnesses = [cleanup.dir.join("root"), cleanup.dir.join("leaf")];
    for witness in &witnesses {
        assert!(held(witness), "witness not held: {}", witness.display());
    }
    cleanup.host.kill().expect("forcibly terminate crash host");
    cleanup.host.wait().expect("reap crash host");
    let deadline = Instant::now() + Duration::from_secs(5);
    while witnesses.iter().any(|witness| held(witness)) {
        assert!(Instant::now() < deadline, "tree survived host crash");
        std::thread::yield_now();
    }
    cleanup.complete = true;
}

fn receive_exit(
    received: &mpsc::Receiver<process::ProcessEvent>,
    instance_id: &model::InstanceId,
) -> model::ProcessExit {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Exited {
                instance_id: received_id,
                exit,
            }) => {
                assert_eq!(&received_id, instance_id);
                return exit;
            }
            Ok(process::ProcessEvent::Line { .. }) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("process exit event not received before deadline")
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("event channel closed before process exit event")
            }
        }
    }
}

fn metrics_instance(
    id: &str,
    helper: std::path::PathBuf,
    mode: &str,
    cwd: &std::path::Path,
) -> model::Instance {
    model::Instance {
        id: model::InstanceId::new(id.into()).unwrap(),
        name: id.into(),
        working_dir: cwd.to_owned(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper,
            args: vec![mode.into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    }
}

fn receive_child_pid(
    received: &mpsc::Receiver<process::ProcessEvent>,
    instance_id: &model::InstanceId,
) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Line {
                instance_id: received_id,
                line,
            }) => {
                assert_eq!(&received_id, instance_id);
                if let Ok(pid) = line.text.parse::<u32>() {
                    return pid;
                }
            }
            Ok(process::ProcessEvent::Exited { exit, .. }) => {
                panic!("helper exited before reporting child PID: {exit:?}")
            }
            Err(error) => panic!("helper did not report child PID before deadline: {error}"),
        }
    }
}

fn receive_child_pids(
    received: &mpsc::Receiver<process::ProcessEvent>,
    instance_id: &model::InstanceId,
    expected: usize,
) -> Vec<u32> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut pids = Vec::with_capacity(expected);
    loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Line {
                instance_id: received_id,
                line,
            }) => {
                assert_eq!(&received_id, instance_id);
                if let Some(count) = line.text.strip_prefix("ready=") {
                    assert_eq!(count.parse::<usize>().unwrap(), expected);
                    assert_eq!(pids.len(), expected, "helper readiness follows all PIDs");
                    return pids;
                }
                pids.push(
                    line.text
                        .parse()
                        .unwrap_or_else(|_| panic!("expected child PID line, got {:?}", line.text)),
                );
            }
            Ok(process::ProcessEvent::Exited { exit, .. }) => {
                panic!("helper exited before reporting all child PIDs: {exit:?}")
            }
            Err(error) => panic!("helper did not report child PIDs before deadline: {error}"),
        }
    }
}

struct HostConsole([*mut std::ffi::c_void; 3]);

impl HostConsole {
    fn new() -> Self {
        let std_handles = standard_handles();
        // SAFETY: AllocConsole has no pointer arguments or preconditions beyond process state.
        assert_ne!(unsafe { AllocConsole() }, 0, "allocate host console");
        Self(std_handles)
    }
}

impl Drop for HostConsole {
    fn drop(&mut self) {
        // SAFETY: this guard allocated and owns the host's console attachment.
        unsafe { FreeConsole() };
        for (kind, handle) in STD_HANDLES.into_iter().zip(self.0) {
            // SAFETY: restore the exact standard handle previously returned by GetStdHandle.
            unsafe { SetStdHandle(kind, handle) };
        }
    }
}

struct ChildGuard(std::process::Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn windows_backend_factory_returns_public_trait_object() {
    let _: Box<dyn process::ProcessBackend> = process::make_windows_backend();
}

#[test]
fn windows_backend_samples_job_working_set_and_cpu_including_child() {
    let helper = helper_exe();
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let cwd = std::env::temp_dir().join(format!("stackpad-metrics-{}", std::process::id()));
    std::fs::create_dir_all(&cwd).expect("create working directory");
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let memory_run = backend
        .start(
            &metrics_instance(
                "metrics-memory",
                helper.clone(),
                "spawn-memory-grandchild",
                &cwd,
            ),
            events,
        )
        .expect("start memory child");
    let memory_id = model::InstanceId::new("metrics-memory".into()).unwrap();
    let _memory_child_pid = receive_child_pid(&received, &memory_id);
    let first = backend
        .sample_metrics(&*memory_run)
        .expect("first metrics sample");
    assert_eq!(first.cpu_percent, None, "first CPU sample has no interval");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut memory_sample = first;
    while memory_sample.working_set_bytes < 48 * 1024 * 1024 && Instant::now() < deadline {
        memory_sample = backend
            .sample_metrics(&*memory_run)
            .expect("sample live memory child");
        std::thread::yield_now();
    }
    assert!(
        memory_sample.working_set_bytes >= 48 * 1024 * 1024,
        "job working set must include committed child memory, got {} bytes",
        memory_sample.working_set_bytes
    );
    let mut next = None;
    while next.is_none() && Instant::now() < deadline {
        let sample = backend
            .sample_metrics(&*memory_run)
            .expect("sample live job CPU");
        next = sample
            .cpu_percent
            .map(|cpu| (cpu, sample.working_set_bytes));
        std::thread::yield_now();
    }
    let (cpu, working_set) = next.expect("next CPU sample before deadline");
    assert!((0.0..=100.0).contains(&cpu), "CPU percentage {cpu}");
    assert!(working_set >= 48 * 1024 * 1024);
    backend.stop(&*memory_run).expect("stop memory child");
    assert!(matches!(
        backend.sample_metrics(&*memory_run),
        Err(process::ProcessError::RunEnded)
    ));

    let foreign_backend = process::make_windows_backend();
    let (foreign_events, foreign_received) = mpsc::channel();
    let foreign = foreign_backend
        .start(
            &metrics_instance("metrics-foreign", helper, "spawn-memory-grandchild", &cwd),
            foreign_events,
        )
        .expect("start foreign run");
    let foreign_id = model::InstanceId::new("metrics-foreign".into()).unwrap();
    receive_child_pid(&foreign_received, &foreign_id);
    assert!(matches!(
        backend.sample_metrics(&*foreign),
        Err(process::ProcessError::InvalidRunToken)
    ));
    foreign_backend.stop(&*foreign).expect("stop foreign run");
    std::fs::remove_dir_all(cwd).expect("remove working directory");
}

#[test]
fn windows_backend_lists_and_samples_jobs_with_more_than_64_processes() {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ},
        },
    };

    struct ChildHandles(Vec<*mut std::ffi::c_void>);
    impl Drop for ChildHandles {
        fn drop(&mut self) {
            for handle in self.0.drain(..) {
                // SAFETY: each handle was returned by OpenProcess in this test and is closed once.
                unsafe { CloseHandle(handle) };
            }
        }
    }

    let helper = helper_exe();
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let cwd = std::env::temp_dir().join(format!("stackpad-many-metrics-{}", std::process::id()));
    std::fs::create_dir_all(&cwd).expect("create working directory");
    let backend = process::make_windows_backend();
    let id = model::InstanceId::new("metrics-many".into()).unwrap();
    let (events, received) = mpsc::channel();
    let run = backend
        .start(
            &metrics_instance("metrics-many", helper, "spawn-many-memory-children", &cwd),
            events,
        )
        .expect("start helper with more than 64 children");
    let pids = receive_child_pids(&received, &id, 70);
    assert!(pids.len() > 64);

    let handles = ChildHandles(
        pids.iter()
            .map(|&pid| {
                // SAFETY: helper reported a live child PID; request only memory-query access.
                let handle =
                    unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) };
                assert!(!handle.is_null(), "open helper child {pid}");
                handle
            })
            .collect(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut child_working_set = vec![0_u64; handles.0.len()];
    while Instant::now() < deadline && child_working_set.contains(&0) {
        for (working_set, &handle) in child_working_set.iter_mut().zip(&handles.0) {
            let mut counters = PROCESS_MEMORY_COUNTERS {
                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                ..Default::default()
            };
            // SAFETY: handle is live and counters is writable with its size declared.
            if unsafe {
                GetProcessMemoryInfo(
                    handle,
                    &mut counters,
                    std::mem::size_of_val(&counters) as u32,
                )
            } != 0
            {
                *working_set = counters.WorkingSetSize as u64;
            }
        }
        std::thread::yield_now();
    }
    assert!(
        child_working_set.iter().all(|&bytes| bytes > 0),
        "all 70 children must become queryable before deadline"
    );
    let expected_child_bytes: u64 = child_working_set.iter().sum();
    let metrics = backend
        .sample_metrics(&*run)
        .expect("metrics query must handle a job containing more than 64 processes");
    assert!(
        metrics.working_set_bytes >= expected_child_bytes,
        "job working set {} omits child memory; measured child sum is {expected_child_bytes}",
        metrics.working_set_bytes
    );
    backend.stop(&*run).expect("stop job with 70 children");
    std::fs::remove_dir_all(cwd).expect("remove working directory");
}

#[test]
fn windows_backend_gracefully_stops_from_consoleless_host_and_restores_standard_handles() {
    let _console_lock = CONSOLE_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_consoleless_host();
    let helper = helper_exe();
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let cwd =
        std::env::temp_dir().join(format!("stackpad-gui-stop-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&cwd).expect("create working directory");
    let ready = cwd.join("ready");
    let ack = cwd.join("ack");
    let instance_id = model::InstanceId::new("gui-graceful-stop".into()).unwrap();
    let instance = model::Instance {
        id: instance_id.clone(),
        name: "GUI graceful stop".into(),
        working_dir: cwd.clone(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper,
            args: vec![
                "console-cooperative-stop".into(),
                ready.to_string_lossy().into_owned(),
                ack.to_string_lossy().into_owned(),
            ],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let run = backend
        .start(&instance, events)
        .expect("start console-cooperative helper");
    wait_for_file(&ready, "helper did not attach to a console before deadline");
    let process_id = std::fs::read_to_string(&ready)
        .expect("read helper PID")
        .parse::<u32>()
        .expect("helper PID");
    assert_ne!(process_id, 0, "target process ID must be nonzero");
    let handles_before_stop = standard_handles();

    backend
        .stop(&*run)
        .expect("stop console-cooperative helper");

    assert_eq!(
        standard_handles(),
        handles_before_stop,
        "standard handles must be restored after console attach/detach"
    );
    assert!(
        ack.is_file(),
        "console-less GUI host Ctrl+Break was not acknowledged"
    );
    let exit = receive_exit(&received, &instance_id);
    assert_eq!(exit.code, 37);
    assert!(
        !exit.forced,
        "cooperative target must not need job termination"
    );
    assert_eq!(exit.cause, model::ProcessExitCause::RequestedStop);
    std::fs::remove_dir_all(cwd).expect("remove working directory");
}

#[cfg(windows)]
fn open_process_for_test(pid: u32) -> *mut std::ffi::c_void {
    use windows_sys::Win32::{
        Storage::FileSystem::SYNCHRONIZE,
        System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    // SAFETY: called with a PID reported by a live test-owned helper; access is query/wait only.
    unsafe { OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }
}

#[test]
fn windows_backend_force_stops_ctrl_break_resistant_process_after_grace_without_stopping_sibling() {
    use std::sync::Arc;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_TIMEOUT},
        System::Threading::{GetExitCodeProcess, TerminateProcess, WaitForSingleObject},
    };

    struct OwnedProcess(*mut std::ffi::c_void);
    impl Drop for OwnedProcess {
        fn drop(&mut self) {
            if self.0.is_null() {
                return;
            }
            // SAFETY: this is a retained handle to a test-owned helper process, never a PID lookup.
            unsafe {
                if WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT {
                    TerminateProcess(self.0, 1);
                    WaitForSingleObject(self.0, 5_000);
                }
                CloseHandle(self.0);
            }
        }
    }

    let _console_lock = CONSOLE_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_consoleless_host();
    let helper = helper_exe();
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let cwd =
        std::env::temp_dir().join(format!("stackpad-stubborn-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&cwd).expect("create working directory");
    let make_instance = |id: &str| model::Instance {
        id: model::InstanceId::new(id.into()).unwrap(),
        name: id.into(),
        working_dir: cwd.clone(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper.clone(),
            args: vec!["ignore-term-private".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let backend: Arc<dyn process::ProcessBackend> = Arc::from(process::make_windows_backend());
    let (events, received) = mpsc::channel();
    let target_id = model::InstanceId::new("stubborn-target".into()).unwrap();
    let target = backend
        .start(&make_instance("stubborn-target"), events)
        .expect("start stubborn target");
    let (sibling_events, sibling_received) = mpsc::channel();
    let sibling_id = model::InstanceId::new("stubborn-sibling".into()).unwrap();
    let sibling = backend
        .start(&make_instance("stubborn-sibling"), sibling_events)
        .expect("start stubborn sibling");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut processes = Vec::new();
    for (id, events) in [(&target_id, &received), (&sibling_id, &sibling_received)] {
        let mut pid = None;
        let mut ready = false;
        let mut lines = Vec::new();
        while pid.is_none() {
            match events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                    panic!("unexpected preview: {line:?}")
                }
                Ok(process::ProcessEvent::Line { instance_id, line }) if &instance_id == id => {
                    lines.push(line.text.clone());
                    if line.text == "ready" {
                        ready = true;
                    } else if let Some(value) = line.text.strip_prefix("pid=") {
                        pid = Some(value.parse::<u32>().expect("helper PID"));
                    }
                }
                Ok(process::ProcessEvent::Line { instance_id, line }) => {
                    panic!(
                        "helper {instance_id:?} emitted unexpected line {:?}",
                        line.text
                    )
                }
                Ok(process::ProcessEvent::Exited { instance_id, exit }) => {
                    panic!(
                        "helper {instance_id:?} exited before ready: {exit:?}; output: {lines:?}"
                    )
                }
                Err(error) => panic!("helper {id:?} did not become ready with a PID: {error}"),
            }
        }
        assert!(ready, "helper {id:?} must report ready before its PID");
        let process = OwnedProcess(open_process_for_test(pid.unwrap()));
        assert!(!process.0.is_null(), "open test-owned helper handle");
        // SAFETY: retained handle remains valid; zero timeout checks actual process liveness.
        assert_eq!(unsafe { WaitForSingleObject(process.0, 0) }, WAIT_TIMEOUT);
        processes.push(process);
    }

    let started = Instant::now();
    let (stop_tx, stop_rx) = mpsc::channel();
    let target_backend = Arc::clone(&backend);
    std::thread::spawn(move || {
        let _ = stop_tx.send(target_backend.stop(&*target));
    });
    let elapsed = match stop_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(result) => {
            result.expect("stop stubborn target");
            started.elapsed()
        }
        Err(error) => panic!("target stop did not complete before deadline: {error}"),
    };
    assert!(
        elapsed >= Duration::from_millis(400),
        "stop returned before grace: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "stop exceeded bounded grace: {elapsed:?}"
    );

    let mut saw_ack = false;
    let mut exit = None;
    while exit.is_none() {
        match received.recv_timeout(Duration::from_secs(5)) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Line { instance_id, line }) => {
                assert_eq!(instance_id, target_id);
                saw_ack |= line.text == "ack";
            }
            Ok(process::ProcessEvent::Exited {
                instance_id,
                exit: result,
            }) => {
                assert_eq!(instance_id, target_id);
                exit = Some(result);
            }
            Err(error) => panic!("target output did not drain: {error}"),
        }
    }
    assert!(saw_ack, "target did not acknowledge Ctrl+Break");
    let exit = exit.unwrap();
    assert!(exit.forced, "stubborn target must be force-terminated");
    assert_eq!(exit.cause, model::ProcessExitCause::RequestedStop);
    assert_eq!(
        exit.code, 1,
        "target exit code must come from Job termination"
    );
    let mut actual_code = 0;
    // SAFETY: retained target handle is signaled and has query access.
    assert_ne!(
        unsafe { GetExitCodeProcess(processes[0].0, &mut actual_code) },
        0
    );
    assert_eq!(
        actual_code, exit.code,
        "report actual root process exit code"
    );
    assert!(
        unsafe { WaitForSingleObject(processes[1].0, 0) } == WAIT_TIMEOUT,
        "stopping target must leave sibling alive"
    );
    let (sibling_tx, sibling_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sibling_tx.send(backend.stop(&*sibling));
    });
    sibling_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("sibling stop deadline")
        .expect("stop sibling");
    std::fs::remove_dir_all(cwd).expect("remove working directory");
}

#[test]
fn windows_backend_skips_ctrl_break_when_host_is_already_attached_and_falls_back_to_own_job() {
    use std::{os::windows::process::CommandExt, process::Stdio};

    let _console_lock = CONSOLE_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_consoleless_host();
    let _host_console = HostConsole::new();
    let handles_before_stop = standard_handles();
    let helper = helper_exe();
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let cwd = std::env::temp_dir().join(format!(
        "stackpad-attached-host-stop-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&cwd).expect("create working directory");

    let sentinel_ready = cwd.join("sentinel-ready");
    let sentinel_ack = cwd.join("sentinel-ack");
    let mut sentinel = ChildGuard(
        std::process::Command::new(&helper)
            .args([
                "console-cooperative-stop",
                sentinel_ready.to_str().expect("sentinel ready path"),
                sentinel_ack.to_str().expect("sentinel ack path"),
            ])
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start unrelated console process"),
    );
    wait_for_file(
        &sentinel_ready,
        "unrelated console process did not become ready",
    );

    let target_ready = cwd.join("target-ready");
    let target_ack = cwd.join("target-ack");
    let instance_id = model::InstanceId::new("attached-host-stop".into()).unwrap();
    let instance = model::Instance {
        id: instance_id.clone(),
        name: "attached host stop".into(),
        working_dir: cwd.clone(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper,
            args: vec![
                "console-cooperative-stop".into(),
                target_ready.to_string_lossy().into_owned(),
                target_ack.to_string_lossy().into_owned(),
            ],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let run = backend
        .start(&instance, events)
        .expect("start target helper in attached host console");
    wait_for_file(&target_ready, "target helper did not become ready");

    backend.stop(&*run).expect("fall back to target Job Object");

    assert_eq!(
        standard_handles(),
        handles_before_stop,
        "unsafe console path must not change host standard handles"
    );
    assert!(
        !target_ack.exists(),
        "attached host must skip Ctrl+Break and terminate only the target job"
    );
    assert!(
        !sentinel_ack.exists(),
        "unrelated process in the shared console must not receive Ctrl+Break"
    );
    assert!(
        sentinel
            .0
            .try_wait()
            .expect("poll unrelated process")
            .is_none(),
        "fallback must leave unrelated process running"
    );
    let exit = receive_exit(&received, &instance_id);
    assert!(
        exit.forced,
        "unsafe console must use the owned-job fallback"
    );
    assert_eq!(exit.cause, model::ProcessExitCause::RequestedStop);
    drop(sentinel);
    std::fs::remove_dir_all(cwd).expect("remove working directory");
}

#[test]
fn windows_backend_launches_with_cwd_environment_redirected_pipes_and_job_assignment() {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::WAIT_TIMEOUT,
        Storage::FileSystem::SYNCHRONIZE,
        System::{
            JobObjects::IsProcessInJob,
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, WaitForSingleObject},
        },
    };

    let helper = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let cwd =
        std::env::temp_dir().join(format!("stackpad-process-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&cwd).expect("create working directory");

    struct RestoreEnv(Option<std::ffi::OsString>, Option<std::ffi::OsString>);
    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => unsafe { std::env::set_var("STACKPAD_PROCESS_TEST_VALUE", value) },
                None => unsafe { std::env::remove_var("STACKPAD_PROCESS_TEST_VALUE") },
            }
            match self.1.take() {
                Some(value) => unsafe { std::env::set_var("STACKPAD_PRESERVE_TEST_VALUE", value) },
                None => unsafe { std::env::remove_var("STACKPAD_PRESERVE_TEST_VALUE") },
            }
        }
    }
    let _restore_env = RestoreEnv(
        std::env::var_os("STACKPAD_PROCESS_TEST_VALUE"),
        std::env::var_os("STACKPAD_PRESERVE_TEST_VALUE"),
    );
    unsafe {
        std::env::set_var("STACKPAD_PROCESS_TEST_VALUE", "parent-value");
        std::env::set_var("STACKPAD_PRESERVE_TEST_VALUE", "preserved-value");
    }

    let instance_id = model::InstanceId::new("windows-launch".into()).unwrap();
    let instance = model::Instance {
        id: instance_id.clone(),
        name: "windows launch".into(),
        working_dir: cwd.clone(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper.clone(),
            args: vec!["launch-check-unicode".into(), "hold".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::from([("STACKPAD_PROCESS_TEST_VALUE".into(), "override-π".into())]),
        manual_url: None,
    };

    let backend = process::make_windows_backend();
    let (events, _received) = mpsc::channel();
    let run = backend.start(&instance, events).expect("start held helper");
    let marker_path = cwd.join("launch.marker");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker_path.exists() {
        assert!(
            Instant::now() < deadline,
            "launch marker not written before deadline"
        );
        std::thread::yield_now();
    }
    let marker = std::fs::read(&marker_path).expect("read launch marker");
    let path_length = u32::from_le_bytes(marker[..4].try_into().unwrap()) as usize;
    let path_bytes = &marker[4..4 + (path_length + 1) * 2];
    let actual_path: Vec<u16> = path_bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|unit| u16::from_le_bytes(*unit))
        .collect();
    let mut expected_path: Vec<u16> = cwd
        .canonicalize()
        .unwrap()
        .as_os_str()
        .encode_wide()
        .collect();
    if expected_path.get(1) == Some(&(b':' as u16)) {
        expected_path.splice(
            0..0,
            [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16],
        );
    }
    expected_path.push(0);
    assert_eq!(actual_path, expected_path, "helper working directory");
    let facts_start = marker.len() - 16;
    let facts = marker[facts_start..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect::<Vec<_>>();
    let pid_offset = 4 + (path_length + 1) * 2;
    let pid = u32::from_le_bytes(marker[pid_offset..pid_offset + 4].try_into().unwrap());
    // SAFETY: OpenProcess receives a valid PID and requests query-only access.
    let process_handle =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid) };
    assert!(!process_handle.is_null(), "open held helper process");
    let foreign_backend = process::make_windows_backend();
    assert!(matches!(
        foreign_backend.stop(&*run),
        Err(process::ProcessError::InvalidRunToken)
    ));
    // SAFETY: process_handle remains open; zero timeout performs a bounded state check.
    assert_eq!(
        unsafe { WaitForSingleObject(process_handle, 0) },
        WAIT_TIMEOUT,
        "foreign backend must not terminate the owned process"
    );
    let mut in_job = 0;
    // SAFETY: process_handle is live; null job handle asks whether it belongs to any job.
    assert_ne!(
        unsafe { IsProcessInJob(process_handle, std::ptr::null_mut(), &mut in_job) },
        0
    );
    assert_ne!(
        in_job, 0,
        "helper must be assigned to its Job Object while running"
    );
    assert_eq!(
        facts,
        [1, 1, 1, 1],
        "separate redirected pipes and env override/inheritance"
    );
    // SAFETY: process_handle was returned by OpenProcess and is closed exactly once.
    unsafe { windows_sys::Win32::Foundation::CloseHandle(process_handle) };

    backend.stop(&*run).expect("stop held helper");
}

#[test]
fn windows_backend_streams_crlf_lf_and_final_partial_lines_per_stream() {
    use std::time::Duration;

    let helper = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let instance_id = model::InstanceId::new("stream-lines".into()).unwrap();
    let instance = model::Instance {
        id: instance_id.clone(),
        name: "stream lines".into(),
        working_dir: std::env::temp_dir(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper,
            args: vec!["stream-lines".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let _run = backend
        .start(&instance, events)
        .expect("start stream helper");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut observed = Vec::new();
    while observed.len() < 6 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "did not receive all six lines before deadline"
        );
        match received.recv_timeout(remaining) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Line {
                instance_id: received_id,
                line,
            }) => {
                assert_eq!(received_id, instance_id);
                observed.push((line.stream, line.text));
            }
            Ok(process::ProcessEvent::Exited { .. }) => {
                panic!("helper exited before all six output lines were delivered")
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("did not receive all six lines before deadline")
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("event channel closed before all six lines were delivered")
            }
        }
    }
    assert_eq!(observed.len(), 6);
    let stdout = observed
        .iter()
        .filter(|(stream, _)| *stream == model::OutputStream::Stdout)
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>();
    let stderr = observed
        .iter()
        .filter(|(stream, _)| *stream == model::OutputStream::Stderr)
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>();
    assert_eq!(stdout, ["out-crlf", "out-lf", "out-final"]);
    assert_eq!(stderr, ["err-crlf", "err-lf", "err-final"]);
}

#[test]
fn dropping_active_run_token_stops_process_and_drains_events() {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        Storage::FileSystem::SYNCHRONIZE,
        System::Threading::{OpenProcess, WaitForSingleObject},
    };

    struct ProcessHandleGuard(*mut std::ffi::c_void);
    impl Drop for ProcessHandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: this guard owns the OpenProcess handle and closes it once.
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    let helper = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let cwd = std::env::temp_dir().join(format!(
        "stackpad-token-drop-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&cwd).expect("create working directory");
    let instance = model::Instance {
        id: model::InstanceId::new("token-drop".into()).unwrap(),
        name: "token drop".into(),
        working_dir: cwd.clone(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper,
            args: vec!["launch-check".into(), "hold".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let run = backend.start(&instance, events).expect("start held helper");
    let marker_path = cwd.join("launch.marker");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker_path.exists() {
        assert!(
            Instant::now() < deadline,
            "launch marker not written before deadline"
        );
        std::thread::yield_now();
    }
    let marker = std::fs::read(marker_path).expect("read launch marker");
    let path_length = u32::from_le_bytes(marker[..4].try_into().unwrap()) as usize;
    let pid_offset = 4 + (path_length + 1) * 2;
    let pid = u32::from_le_bytes(marker[pid_offset..pid_offset + 4].try_into().unwrap());
    // SAFETY: OpenProcess requests synchronize access for the captured live child PID.
    let process = ProcessHandleGuard(unsafe { OpenProcess(SYNCHRONIZE, 0, pid) });
    assert!(!process.0.is_null(), "open held helper process");

    drop(run);
    // SAFETY: retained process handle remains valid; this wait is bounded.
    assert_eq!(
        unsafe { WaitForSingleObject(process.0, 5_000) },
        WAIT_OBJECT_0,
        "dropping run token must stop its process tree"
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    let remaining = deadline.saturating_duration_since(Instant::now());
    match received.recv_timeout(remaining) {
        Err(mpsc::RecvTimeoutError::Disconnected) => {}
        Err(mpsc::RecvTimeoutError::Timeout) => {
            panic!("run event readers did not drain before deadline")
        }
        Ok(_) => panic!("unexpected event from silent helper"),
    }
}

#[test]
fn natural_exit_reports_exit_code_and_cause() {
    let helper = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let cwd = std::env::temp_dir().join(format!(
        "stackpad-natural-exit-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&cwd).expect("create working directory");
    let instance_id = model::InstanceId::new("natural-exit".into()).unwrap();
    let instance = model::Instance {
        id: instance_id.clone(),
        name: "natural exit".into(),
        working_dir: cwd,
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper,
            args: vec!["exit".into(), "23".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let _run = backend.start(&instance, events).expect("start exit helper");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Exited {
                instance_id: received_id,
                exit,
            }) => {
                assert_eq!(received_id, instance_id);
                assert_eq!(exit.code, 23);
                assert!(!exit.forced);
                assert_eq!(exit.cause, model::ProcessExitCause::Unrequested);
                break;
            }
            Ok(process::ProcessEvent::Line { .. }) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("natural exit event not received before deadline")
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("event channel closed before natural exit event")
            }
        }
    }
}

#[test]
fn force_stop_terminates_grandchild_and_reports_requested_exit() {
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::SYNCHRONIZE,
        System::Threading::{OpenProcess, WaitForSingleObject},
    };

    struct ProcessHandleGuard(*mut std::ffi::c_void);
    impl Drop for ProcessHandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: this guard owns the OpenProcess handle and closes it once.
                unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
            }
        }
    }

    let helper = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let cwd = std::env::temp_dir().join(format!(
        "stackpad-force-stop-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&cwd).expect("create working directory");
    let instance_id = model::InstanceId::new("force-stop".into()).unwrap();
    let instance = model::Instance {
        id: instance_id.clone(),
        name: "force stop".into(),
        working_dir: cwd,
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper,
            args: vec!["spawn-grandchild".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let run = backend
        .start(&instance, events)
        .expect("start grandchild helper");
    let deadline = Instant::now() + Duration::from_secs(5);
    let child_pid = match received.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        Ok(process::ProcessEvent::LogPreview { line, .. }) => {
            panic!("unexpected preview: {line:?}")
        }
        Ok(process::ProcessEvent::Line {
            instance_id: received_id,
            line,
        }) if received_id == instance_id => line.text.parse::<u32>().expect("child PID"),
        Ok(process::ProcessEvent::Exited { .. }) => {
            panic!("parent exited before reporting child PID")
        }
        Ok(process::ProcessEvent::Line { .. }) => panic!("line has wrong instance ID"),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            panic!("child PID line not received before deadline")
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            panic!("event channel closed before child PID line")
        }
    };
    // SAFETY: OpenProcess requests synchronize access to the reported live child PID.
    let child = ProcessHandleGuard(unsafe { OpenProcess(SYNCHRONIZE, 0, child_pid) });
    assert!(!child.0.is_null(), "open grandchild process");
    // SAFETY: zero timeout checks liveness without blocking.
    assert_eq!(
        unsafe { WaitForSingleObject(child.0, 0) },
        WAIT_TIMEOUT,
        "grandchild must still be live before stop"
    );

    backend.stop(&*run).expect("force-stop owned tree");
    // SAFETY: retained child handle remains valid; finite timeout bounds tree-stop verification.
    assert_eq!(
        unsafe { WaitForSingleObject(child.0, 5_000) },
        WAIT_OBJECT_0,
        "force-stop must terminate grandchild"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Exited {
                instance_id: received_id,
                exit,
            }) => {
                assert_eq!(received_id, instance_id);
                assert!(exit.forced);
                assert_eq!(exit.cause, model::ProcessExitCause::RequestedStop);
                break;
            }
            Ok(process::ProcessEvent::Line { .. }) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("requested-stop exit event not received before deadline")
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("event channel closed before requested-stop exit event")
            }
        }
    }
}

#[test]
fn successful_stop_is_idempotent_even_after_stop_all() {
    let helper = helper_exe();
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let instance = model::Instance {
        id: model::InstanceId::new("repeat-stop".into()).unwrap(),
        name: "repeat stop".into(),
        working_dir: std::env::temp_dir(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper,
            args: vec!["ignore-term-private".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let run = backend.start(&instance, events).expect("start held helper");

    backend.stop(&*run).expect("first stop");
    backend.stop(&*run).expect("repeat successful stop");
    backend.stop_all().expect("stop_all after successful stop");
    backend.stop(&*run).expect("repeat stop after stop_all");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut exits = 0;
    loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Exited { .. }) => exits += 1,
            Ok(process::ProcessEvent::Line { .. }) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => break,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    assert_eq!(exits, 1, "one process exit event expected");
}

#[test]
fn windows_backend_waits_for_graceful_descendant_after_root_exits() {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::SYNCHRONIZE,
        System::Threading::{
            EVENT_MODIFY_STATE, GetExitCodeProcess, OpenEventW, OpenProcess,
            PROCESS_QUERY_LIMITED_INFORMATION, SetEvent, WaitForSingleObject,
        },
    };

    struct HandleGuard(*mut std::ffi::c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: this guard owns the handle and closes it exactly once.
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    let _console_lock = CONSOLE_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let helper = helper_exe();
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let instance_id = model::InstanceId::new("root-first-stop".into()).unwrap();
    let instance = model::Instance {
        id: instance_id.clone(),
        name: "root first stop".into(),
        working_dir: std::env::temp_dir(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: helper,
            args: vec!["root-first-stop-grandchild".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let run = backend
        .start(&instance, events)
        .expect("start root-first helper");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut pids = Vec::new();
    while pids.len() < 2 {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Line {
                instance_id: received_id,
                line,
            }) => {
                assert_eq!(received_id, instance_id);
                pids.push(line.text.parse::<u32>().expect("root/descendant PID"));
            }
            Ok(process::ProcessEvent::Exited { .. }) => {
                panic!("root-first helper exited before reporting both PIDs")
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("root-first helper did not report both PIDs before deadline")
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("event channel closed before root-first helper reported both PIDs")
            }
        }
    }
    let root_pid = pids[0];
    let descendant_pid = pids[1];
    let root = HandleGuard(unsafe {
        OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, root_pid)
    });
    let descendant = HandleGuard(unsafe {
        OpenProcess(
            SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            descendant_pid,
        )
    });
    assert!(!root.0.is_null(), "open root process");
    assert!(!descendant.0.is_null(), "open descendant process");

    let release_name = format!("Local\\StackPad-6-3-release-{root_pid}\0")
        .encode_utf16()
        .collect::<Vec<_>>();
    let release = HandleGuard(unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, release_name.as_ptr()) });
    assert!(!release.0.is_null(), "open descendant release event");

    let (stop_tx, stop_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = stop_tx.send(backend.stop(&*run));
    });
    // SAFETY: root remains open; bounded wait verifies it exits before its descendant.
    assert_eq!(
        unsafe { WaitForSingleObject(root.0, 5_000) },
        WAIT_OBJECT_0,
        "root must exit after the descendant acknowledges Ctrl+Break"
    );
    // SAFETY: zero timeout checks descendant liveness without blocking.
    assert_eq!(
        unsafe { WaitForSingleObject(descendant.0, 0) },
        WAIT_TIMEOUT,
        "descendant must remain live after root exit until the test releases it"
    );
    // Observe terminal delivery independently of stop completion while the descendant is gated.
    let terminal = received.recv_timeout(Duration::from_millis(150));
    // SAFETY: release is the named manual-reset event owned by this test.
    assert_ne!(
        unsafe { SetEvent(release.0) },
        0,
        "release descendant even if terminal arrived prematurely"
    );
    match terminal {
        Ok(process::ProcessEvent::LogPreview { line, .. }) => {
            panic!("unexpected preview: {line:?}")
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {}
        Ok(process::ProcessEvent::Exited { .. }) => {
            panic!("terminal event must wait for the entire job")
        }
        Ok(process::ProcessEvent::Line { .. }) => {
            panic!("unexpected output after root and descendant PIDs")
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            panic!("event channel closed before descendant release")
        }
    }
    // SAFETY: release is the named manual-reset event owned by this test.
    match stop_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(result) => result.expect("stop waits for graceful job completion"),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            // SAFETY: repeat the manual-reset signal before reporting a stop timeout.
            unsafe { SetEvent(release.0) };
            panic!("stop worker did not return within 5s after descendant release")
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            // SAFETY: release is the named manual-reset event owned by this test.
            unsafe { SetEvent(release.0) };
            panic!("stop worker disconnected before returning")
        }
    }

    // SAFETY: both process handles remain open; bounded waits verify full job completion.
    assert_eq!(
        unsafe { WaitForSingleObject(descendant.0, 5_000) },
        WAIT_OBJECT_0,
        "stop must leave no descendant alive"
    );
    let mut root_exit_code = 0;
    // SAFETY: root is signaled and the handle has query access.
    assert_ne!(
        unsafe { GetExitCodeProcess(root.0, &mut root_exit_code) },
        0,
        "read root exit code"
    );
    assert_eq!(root_exit_code, 37);
    let exit = receive_exit(&received, &instance_id);
    assert_eq!(exit.code, root_exit_code);
    assert!(
        !exit.forced,
        "cooperative root and descendant must not need job termination"
    );
    assert_eq!(exit.cause, model::ProcessExitCause::RequestedStop);
    let mut descendant_exit_code = 0;
    // SAFETY: descendant is signaled and its process handle remains open.
    assert_ne!(
        unsafe { GetExitCodeProcess(descendant.0, &mut descendant_exit_code) },
        0,
        "read descendant exit code"
    );
    assert_eq!(
        descendant_exit_code, 49,
        "descendant must finish gracefully"
    );
}

#[test]
fn bare_cmd_name_resolves_and_preserves_arguments_with_spaces() {
    assert_cmd_launcher("npm");
}

#[test]
fn explicit_cmd_name_resolves_and_preserves_arguments_with_spaces() {
    assert_cmd_launcher("npm.cmd");
}

#[test]
fn empty_path_entry_searches_working_directory() {
    let helper = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let cwd = std::env::temp_dir().join(format!(
        "stackpad empty path {}-{unique}",
        std::process::id()
    ));
    struct TempTree(std::path::PathBuf);
    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _tree = TempTree(cwd.clone());
    std::fs::create_dir_all(&cwd).expect("create working directory");
    std::fs::copy(&helper, cwd.join("test helper.exe")).expect("copy helper into cwd");
    std::fs::write(cwd.join("cwd.marker"), b"").expect("create cwd marker");
    let instance_id = model::InstanceId::new("empty-path".into()).unwrap();
    let instance = model::Instance {
        id: instance_id.clone(),
        name: "empty PATH entry".into(),
        working_dir: cwd,
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: "test helper".into(),
            args: vec!["argv-check".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::from([("PATH".into(), String::new())]),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let _run = backend
        .start(&instance, events)
        .expect("start cwd-resolved helper");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut lines = Vec::new();
    let exit = loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Line {
                instance_id: received_id,
                line,
            }) => {
                assert_eq!(received_id, instance_id);
                lines.push(line.text);
            }
            Ok(process::ProcessEvent::Exited {
                instance_id: received_id,
                exit,
            }) => {
                assert_eq!(received_id, instance_id);
                break exit;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("cwd-resolved helper did not exit before deadline")
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("event channel closed before cwd-resolved helper exit")
            }
        }
    };
    assert_eq!(lines, ["argc=1", "cwd-marker=present", "arg=argv-check"]);
    assert_eq!(exit.code, 0);
    assert!(!exit.forced);
    assert_eq!(exit.cause, model::ProcessExitCause::Unrequested);
}

#[test]
fn cmd_argument_with_parentheses_is_rejected_before_launch() {
    let helper = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "stackpad cmd parens {}-{unique}",
        std::process::id()
    ));
    struct TempTree(std::path::PathBuf);
    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _tree = TempTree(root.clone());
    let synthetic_path = root.join("synthetic PATH");
    let working_dir = root.join("working dir");
    std::fs::create_dir_all(&synthetic_path).expect("create synthetic PATH");
    std::fs::create_dir_all(&working_dir).expect("create working directory");
    std::fs::copy(&helper, synthetic_path.join("test helper.exe")).expect("copy test helper");
    std::fs::write(
        synthetic_path.join("npm.cmd"),
        b"@echo off\r\n\"%~dp0test helper.exe\" argv-check %*\r\n",
    )
    .expect("write temporary npm shim");
    let instance = model::Instance {
        id: model::InstanceId::new("cmd-parentheses".into()).unwrap(),
        name: "cmd parentheses".into(),
        working_dir,
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: "npm.cmd".into(),
            args: vec!["arg(with-parens)".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::from([(
            "PATH".into(),
            synthetic_path.to_string_lossy().into_owned(),
        )]),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, _received) = mpsc::channel();
    match backend.start(&instance, events) {
        Err(process::ProcessError::Launch(error)) => {
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput)
        }
        Err(error) => panic!("expected InvalidInput launch error, got {error:?}"),
        Ok(_) => panic!("parenthesized .cmd argument must be rejected before launch"),
    }
}

#[cfg(windows)]
fn assert_cmd_launcher(executable: &str) {
    let helper = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("stackpad cmd test {}-{unique}", std::process::id()));
    struct TempTree(std::path::PathBuf);
    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _tree = TempTree(root.clone());
    let synthetic_path = root.join("synthetic PATH");
    let working_dir = root.join("working dir");
    std::fs::create_dir_all(&synthetic_path).expect("create synthetic PATH");
    std::fs::create_dir_all(&working_dir).expect("create working directory");
    std::fs::copy(&helper, synthetic_path.join("test helper.exe")).expect("copy test helper");
    std::fs::write(
        synthetic_path.join("npm.cmd"),
        b"@echo off\r\n\"%~dp0test helper.exe\" argv-check %*\r\n",
    )
    .expect("write temporary npm shim");
    std::fs::write(working_dir.join("cwd.marker"), b"").expect("create cwd marker");

    let instance_id = model::InstanceId::new(format!("cmd-{executable}")).unwrap();
    let instance = model::Instance {
        id: instance_id.clone(),
        name: format!("cmd launcher {executable}"),
        working_dir,
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: executable.into(),
            args: vec!["argument with spaces".into()],
        },
        flags: vec!["flag with spaces".into()],
        environment: BTreeMap::from([(
            "PATH".into(),
            synthetic_path.to_string_lossy().into_owned(),
        )]),
        manual_url: None,
    };
    let backend = process::make_windows_backend();
    let (events, received) = mpsc::channel();
    let _run = backend
        .start(&instance, events)
        .expect("start .cmd launcher");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut lines = Vec::new();
    let exit = loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(process::ProcessEvent::LogPreview { line, .. }) => {
                panic!("unexpected preview: {line:?}")
            }
            Ok(process::ProcessEvent::Line {
                instance_id: received_id,
                line,
            }) => {
                assert_eq!(received_id, instance_id);
                assert_eq!(line.stream, model::OutputStream::Stdout);
                lines.push(line.text);
            }
            Ok(process::ProcessEvent::Exited {
                instance_id: received_id,
                exit: result,
            }) => {
                assert_eq!(received_id, instance_id);
                break result;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!(".cmd launcher did not exit before deadline")
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("event channel closed before .cmd exit")
            }
        }
    };
    assert_eq!(
        lines,
        [
            "argc=3",
            "cwd-marker=present",
            "arg=argv-check",
            "arg=argument with spaces",
            "arg=flag with spaces",
        ]
    );
    assert_eq!(exit.code, 0);
    assert!(!exit.forced);
    assert_eq!(exit.cause, model::ProcessExitCause::Unrequested);
}
