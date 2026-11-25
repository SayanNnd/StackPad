#![cfg(windows)]

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use stackpad_core::{model, process};

#[test]
fn windows_backend_factory_returns_public_trait_object() {
    let _: Box<dyn process::ProcessBackend> = process::make_windows_backend();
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
