use std::path::{Path, PathBuf};

use stackpad_app::{CloneCommitGate, CommandError, GitHubClonePlan, detect_project};
use stackpad_core::{
    model::{Instance, ProcessMetrics},
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
};

struct NoopBackend;

impl ProcessBackend for NoopBackend {
    fn start(
        &self,
        _: &Instance,
        _: std::sync::mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        unreachable!("Git must not be launched")
    }

    fn stop(&self, _: &dyn ProcessHandle) -> Result<(), ProcessError> {
        unreachable!("Git must not be launched")
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        unreachable!("Git must not be launched")
    }

    fn sample_metrics(&self, _: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        unreachable!("Git must not be launched")
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-clone-controller-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// Expected additive controller API: cancellation is represented as no draft;
// clone errors remain typed, and a successful clone enters normal detection.
#[test]
fn add_project_clone_controller_preserves_cancel_and_detects_successful_checkout() {
    let parent = TempDir::new();
    let plan = GitHubClonePlan {
        repository: "https://github.com/acme/widget.git".into(),
        branch: Some("feature/fast".into()),
        destination_name: "widget".into(),
    };

    let cancelled = add_project_clone(&plan, parent.path(), true, |_| unreachable!());
    assert!(matches!(cancelled, Ok(None)));
    assert!(!parent.path().join("widget").exists());

    let result = add_project_clone(&plan, parent.path(), false, |destination| {
        std::fs::create_dir(destination).unwrap();
        std::fs::write(
            destination.join("package.json"),
            r#"{"scripts":{"dev":"vite"}}"#,
        )
        .unwrap();
        Ok(())
    })
    .unwrap()
    .expect("successful clone should return an editable draft");

    let draft = detect_project(&result.folder).unwrap();
    assert_eq!(result, draft);
    assert_eq!(draft.folder, parent.path().join("widget"));
    assert_eq!(draft.instances.len(), 1);
    assert_eq!(draft.instances[0].name, "widget");
    assert_eq!(draft.instances[0].executable, PathBuf::from("npm"));
    assert_eq!(draft.instances[0].args, ["run", "dev"]);
}

#[test]
fn add_project_clone_controller_cleans_published_checkout_when_detection_fails() {
    let parent = TempDir::new();
    let unrelated = parent.path().join("keep.txt");
    std::fs::write(&unrelated, b"unrelated").unwrap();
    let destination = parent.path().join("widget");
    let plan = GitHubClonePlan {
        repository: "https://github.com/acme/widget.git".into(),
        branch: None,
        destination_name: "widget".into(),
    };

    let error = add_project_clone_with_detector(
        &plan,
        parent.path(),
        |staging| {
            std::fs::create_dir(staging).unwrap();
            std::fs::write(staging.join("package.json"), b"synthetic checkout").unwrap();
            Ok(())
        },
        |_| {
            Err(CommandError {
                code: "synthetic_detection_failure".into(),
                message: "synthetic detection failure".into(),
            })
        },
    )
    .unwrap_err();

    assert_eq!(error.code, "clone_failed");
    assert!(!destination.exists());
    assert_eq!(std::fs::read(&unrelated).unwrap(), b"unrelated");
    let entries = std::fs::read_dir(parent.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(entries, [unrelated.file_name().unwrap()]);
}

#[test]
fn add_project_clone_controller_cleans_published_checkout_after_typed_detection_error() {
    let parent = TempDir::new();
    let unrelated = parent.path().join("keep.txt");
    std::fs::write(&unrelated, b"unrelated").unwrap();
    let destination = parent.path().join("widget");
    let plan = GitHubClonePlan {
        repository: "https://github.com/acme/widget.git".into(),
        branch: None,
        destination_name: "widget".into(),
    };
    let error = add_project_clone_with_detector(
        &plan,
        parent.path(),
        |staging| {
            std::fs::create_dir(staging).unwrap();
            std::fs::write(staging.join("package.json"), b"synthetic checkout").unwrap();
            Ok(())
        },
        |_| {
            Err(CommandError {
                code: "synthetic_detection_failure".into(),
                message: "synthetic detection failure".into(),
            })
        },
    )
    .unwrap_err();

    assert_eq!(error.code, "clone_failed");
    assert!(!destination.exists());
    assert_eq!(std::fs::read(&unrelated).unwrap(), b"unrelated");
    let entries = std::fs::read_dir(parent.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(entries, [unrelated.file_name().unwrap()]);
}

#[test]
fn add_project_clone_controller_propagates_missing_git_without_global_path() {
    let parent = TempDir::new();
    let plan = GitHubClonePlan {
        repository: "https://github.com/acme/widget.git".into(),
        branch: None,
        destination_name: "widget".into(),
    };

    let error = add_project_clone_with_gate(
        &plan,
        parent.path(),
        &CloneCommitGate::default(),
        &NoopBackend,
        Some(parent.path().as_os_str()),
    )
    .unwrap_err();

    assert_eq!(error.code, "git_missing");
    assert!(!parent.path().join("widget").exists());
}

// A stale completion must not replace a newer Add Project attempt's draft.
#[test]
fn add_project_clone_controller_discards_stale_completion() {
    let _parent = TempDir::new();
    let old_attempt = AddProjectAttempt::new(4);
    let current_attempt = AddProjectAttempt::new(5);
    let completion = old_attempt.complete(
        &current_attempt,
        Ok(Some(
            stackpad_app::detect_project(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .unwrap()
                    .join("tests/fixtures/vite-react"),
            )
            .unwrap(),
        )),
    );

    assert!(completion.is_none());
}

// Intentionally unresolved until the controller seam is introduced in Green.
use stackpad_app::{
    AddProjectAttempt, add_project_clone, add_project_clone_with_detector,
    add_project_clone_with_gate,
};
