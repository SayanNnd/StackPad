#![cfg(windows)]

use std::process::{Command, Output};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_stackpad-cli"))
}

fn helper() -> std::path::PathBuf {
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

fn run(args: &[&str]) -> Output {
    cli()
        .arg("run")
        .args(args)
        .output()
        .expect("run stackpad-cli run")
}

#[test]
fn run_labels_stdout_and_stderr_separately() {
    let helper = helper();
    let output = run(&[helper.to_str().unwrap(), "print-lines", "2"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        output.stdout,
        b"[stackpad-testhelper] stdout 1\r\n[stackpad-testhelper] stdout 2\r\n"
    );
    assert_eq!(
        output.stderr,
        b"[stackpad-testhelper] stderr 1\r\n[stackpad-testhelper] stderr 2\r\n"
    );
}

#[test]
fn run_preserves_argument_boundaries() {
    let helper = helper();
    let output = run(&[
        helper.to_str().unwrap(),
        "argv-check",
        "argument with spaces",
    ]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout).expect("stdout UTF-8");
    assert!(stdout.contains("[stackpad-testhelper] arg=argument with spaces\r\n"));
    assert!(output.stderr.is_empty());
}

#[test]
fn run_returns_child_exit_code_without_output() {
    let helper = helper();
    let output = run(&[helper.to_str().unwrap(), "exit", "3"]);
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[test]
fn run_preserves_child_exit_codes_above_u8() {
    let helper = helper();
    let output = run(&[helper.to_str().unwrap(), "exit", "257"]);
    assert_eq!(output.status.code(), Some(257));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[test]
fn run_missing_executable_reports_launch_error() {
    let output = run(&["stackpad-missing-run-command"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
}

#[test]
fn run_without_command_prints_usage_and_exits_two() {
    let output = cli().arg("run").output().expect("run stackpad-cli run");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .expect("stderr UTF-8")
            .contains("Usage: stackpad-cli run <command> [args...]")
    );
}
