#![cfg(windows)]

use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    os::windows::io::AsRawHandle,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use stackpad_core::process::ProcessError;
use windows_sys::Win32::{
    Foundation::GetHandleInformation,
    System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
};

#[test]
fn ordinary_arguments_do_not_enter_helper_mode() {
    assert!(matches!(
        stackpad_core::process::run_cargo_terminal_helper(&[]),
        Ok(None)
    ));
    assert!(matches!(
        stackpad_core::process::run_cargo_terminal_helper(&[OsString::from("--ordinary")]),
        Ok(None)
    ));
}

#[test]
fn helper_discriminator_without_protocol_or_handles_is_invalid() {
    assert!(matches!(
        stackpad_core::process::run_cargo_terminal_helper(&[OsString::from(
            "--stackpad-cargo-terminal-helper"
        )]),
        Err(ProcessError::Launch(error)) if error.kind() == ErrorKind::InvalidInput
    ));
}

#[test]
fn helper_rejects_unrelated_file_handle_without_adopting_it() {
    let dir =
        std::env::temp_dir().join(format!("stackpad-cargo-helper-file-{}", std::process::id()));
    fs::create_dir(&dir).expect("create isolated temporary directory");
    let path = dir.join("scratch");
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .expect("create scratch file");
    let args = [
        OsString::from("--stackpad-cargo-terminal-helper"),
        OsString::from("1"),
        OsString::from((file.as_raw_handle() as usize).to_string()),
        OsString::from("1"),
        OsString::from("2"),
        OsString::from("unused.exe"),
        OsString::from("unused.exe"),
    ];
    let result = stackpad_core::process::run_cargo_terminal_helper(&args);
    file.write_all(b"still open").expect("write original file");
    file.seek(SeekFrom::Start(0)).expect("rewind original file");
    let mut contents = String::new();
    file.read_to_string(&mut contents)
        .expect("read original file");
    assert_eq!(contents, "still open");
    drop(file);
    fs::remove_file(path).expect("remove scratch file");
    fs::remove_dir(dir).expect("remove isolated temporary directory");
    assert!(
        matches!(result, Err(ProcessError::Launch(ref error)) if error.kind() == ErrorKind::InvalidInput),
        "expected InvalidInput, got {result:?}"
    );
}

#[test]
fn helper_rejects_legacy_numeric_pipe_handles_without_adopting_them() {
    const CHILD: &str = "STACKPAD_HELPER_LEGACY_PIPE_TEST";
    if std::env::var_os(CHILD).is_some() {
        // SAFETY: GetStdHandle reads this isolated subprocess's startup handles.
        let handles = unsafe {
            [
                GetStdHandle(STD_INPUT_HANDLE),
                GetStdHandle(STD_OUTPUT_HANDLE),
                GetStdHandle(STD_ERROR_HANDLE),
            ]
        };
        let mut args = vec![
            OsString::from("--stackpad-cargo-terminal-helper"),
            OsString::from("1"),
        ];
        args.extend(
            handles
                .iter()
                .map(|handle| OsString::from((*handle as usize).to_string())),
        );
        args.extend([
            OsString::from("missing-stackpad-test.exe"),
            OsString::from("missing-stackpad-test.exe"),
        ]);
        let result = stackpad_core::process::run_cargo_terminal_helper(&args);
        let valid = handles.map(|handle| {
            let mut flags = 0;
            // SAFETY: checks handle validity without taking ownership.
            unsafe { GetHandleInformation(handle, &mut flags) != 0 }
        });
        if valid != [true; 3] {
            std::process::exit(41);
        }
        if !matches!(result, Err(ProcessError::Launch(ref error)) if error.kind() == ErrorKind::InvalidInput)
        {
            std::process::exit(42);
        }
        std::process::exit(0);
    }

    let mut child = Command::new(std::env::current_exe().expect("test executable"))
        .args([
            "--exact",
            "helper_rejects_legacy_numeric_pipe_handles_without_adopting_them",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn isolated helper test");
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().expect("check helper test") {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().expect("stop timed-out helper test");
            child.wait().expect("reap helper test");
            panic!("isolated helper test exceeded deadline");
        }
        thread::sleep(Duration::from_millis(10));
    };
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("stderr pipe")
        .read_to_string(&mut stderr)
        .expect("read stderr");
    assert!(
        status.success(),
        "isolated helper test failed: {status} (41 = handle closed, 42 = wrong error); stderr: {stderr}"
    );
}
