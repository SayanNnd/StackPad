use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_stackpad-cli"))
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("repository root")
        .join("tests/fixtures")
        .join(name)
}

fn run_detect(path: Option<&Path>) -> Output {
    let mut command = cli();
    command.arg("detect");
    if let Some(path) = path {
        command.arg(path);
    }
    command.output().expect("run stackpad-cli detect")
}

fn normalized(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec())
        .expect("CLI output is UTF-8")
        .replace("\r\n", "\n")
        .replace('\\', "/")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_success(path: &Path, expected: &str) {
    let output = run_detect(Some(path));
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(normalized(&output.stdout), expected);
    assert!(
        output.stderr.is_empty(),
        "stderr: {}",
        normalized(&output.stderr)
    );
}

#[test]
fn vite_detect_output_matches_cli_contract() {
    let path = fixture("vite-react");
    let path_text = path.to_string_lossy().replace('\\', "/");
    assert_success(
        &path,
        &format!(
            "Root stack: Vite\nDraft: vite-react\n  Stack: Vite\n  Path: {path_text}\n  Command: npm run dev"
        ),
    );
}

#[test]
fn monorepo_drafts_are_backend_then_frontend() {
    let root = fixture("monorepo-front-back");
    let root_text = root.to_string_lossy().replace('\\', "/");
    assert_success(
        &root,
        &format!(
            "Root stack: Unknown\nDraft: backend\n  Stack: Node\n  Path: {root_text}/backend\n  Command: npm run start\nDraft: frontend\n  Stack: Vite\n  Path: {root_text}/frontend\n  Command: npm run dev"
        ),
    );
}

#[test]
fn utf8_spaced_path_is_preserved() {
    let path = fixture("café project");
    let path_text = path.to_string_lossy().replace('\\', "/");
    assert_success(
        &path,
        &format!(
            "Root stack: Node\nDraft: café project\n  Stack: Node\n  Path: {path_text}\n  Command: npm run start"
        ),
    );
}

#[test]
fn unknown_valid_directory_succeeds_without_drafts() {
    let path = fixture("unknown");
    assert_success(&path, "Root stack: Unknown");
}

fn assert_invalid_path(path: &Path) {
    let output = run_detect(Some(path));
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(
        normalized(&output.stderr),
        format!(
            "Invalid or missing directory: {}",
            path.to_string_lossy().replace('\\', "/")
        )
    );
}

#[test]
fn invalid_and_missing_directories_report_path_and_exit_two() {
    assert_invalid_path(&fixture("vite-react/package.json"));
    assert_invalid_path(&fixture("missing-cli-detect-directory"));
}

#[test]
fn missing_arguments_print_usage_and_exit_two() {
    let output = cli().output().expect("run stackpad-cli");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(
        normalized(&output.stderr),
        "Usage: stackpad-cli detect <directory>"
    );
}

#[test]
fn missing_detect_path_prints_usage_and_exits_two() {
    let output = cli()
        .arg("detect")
        .output()
        .expect("run stackpad-cli detect");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(
        normalized(&output.stderr),
        "Usage: stackpad-cli detect <directory>"
    );
}
