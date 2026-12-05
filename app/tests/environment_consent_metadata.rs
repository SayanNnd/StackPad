use std::{fs, path::PathBuf, process::Command};

use stackpad_app::{AppState, EnvironmentExample};
use stackpad_core::{
    model::{Command as StartCommand, DetectedStack, Instance, InstanceId, Project, ProjectId},
    store::ProjectStore,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-environment-consent-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn state_for(root: &std::path::Path) -> AppState {
    let store_path = root.join("projects.json");
    let project = Project {
        id: ProjectId::new("consent-project".into()).unwrap(),
        name: "Consent".into(),
        root: root.to_path_buf(),
        instances: vec![Instance {
            id: InstanceId::new("server".into()).unwrap(),
            name: "Server".into(),
            working_dir: PathBuf::from("."),
            stack: DetectedStack::Node,
            command: StartCommand {
                executable: PathBuf::from("node"),
                args: Vec::new(),
            },
            flags: Vec::new(),
            environment: Default::default(),
            manual_url: None,
        }],
        last_run: None,
    };
    ProjectStore::open(store_path.clone())
        .add_metadata(&project)
        .unwrap();
    AppState::open(store_path)
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn git(root: &std::path::Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "local Git setup command failed");
}

fn metadata(state: &AppState) -> serde_json::Value {
    let metadata: EnvironmentExample = state
        .environment_example_info("consent-project", "server")
        .unwrap();
    let serialized = serde_json::to_value(metadata).unwrap();
    assert!(
        !serialized.to_string().contains("synthetic-git-secret"),
        "consent metadata must not expose .env values"
    );
    serialized
}

fn tracking(state: &AppState) -> String {
    metadata(state)["gitTracking"]
        .as_str()
        .unwrap_or("missing")
        .to_owned()
}

#[test]
fn environment_consent_reports_unknown_outside_git_without_values() {
    let temp = TempDir::new();
    fs::write(temp.0.join(".env"), "TOKEN=synthetic-git-secret\n").unwrap();
    let state = state_for(&temp.0);

    assert!(
        tracking(&state) == "unknown",
        "Git tracking status must be unknown when no repository can be verified"
    );
}

#[test]
fn environment_consent_reports_exact_tracked_file_in_local_git_repo() {
    if !git_available() {
        return;
    }
    let temp = TempDir::new();
    git(&temp.0, &["init", "--quiet"]);
    let state = state_for(&temp.0);
    let missing_untracked = metadata(&state);
    assert!(
        missing_untracked["hasEnv"].as_bool() == Some(false)
            && missing_untracked["gitTracking"].as_str() == Some("untracked"),
        "missing path absent from index must be reported as untracked"
    );
    fs::write(temp.0.join(".env"), "TOKEN=synthetic-git-secret\n").unwrap();
    let initial = metadata(&state);
    assert!(
        initial["hasEnv"].as_bool() == Some(true)
            && initial["gitTracking"].as_str() == Some("untracked"),
        "consent metadata must report an existing, untracked .env distinctly"
    );
    git(&temp.0, &["add", "--", ".env"]);

    assert!(
        tracking(&state) == "tracked",
        "consent metadata must report the exact .env as Git tracked"
    );
    fs::remove_file(temp.0.join(".env")).unwrap();
    let missing_tracked = metadata(&state);
    assert!(
        missing_tracked["hasEnv"].as_bool() == Some(false)
            && missing_tracked["gitTracking"].as_str() == Some("tracked"),
        "missing working file must remain reported as tracked when present in index"
    );
}
