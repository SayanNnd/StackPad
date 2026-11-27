use std::path::{Path, PathBuf};

use stackpad_app::{CommandError, DraftStack, detect_project};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-detection-error-{}-{}",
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

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("tests/fixtures")
        .join(path)
}

#[test]
fn monorepo_draft_contains_ordered_detected_instances_with_defaults() {
    let folder = fixture("monorepo-front-back");

    let draft = detect_project(&folder).unwrap();

    assert_eq!(draft.folder, folder);
    assert_eq!(draft.instances.len(), 2);
    let [backend, frontend] = draft.instances.as_slice() else {
        panic!("expected backend and frontend instances");
    };
    assert_eq!(backend.name, "backend");
    assert_eq!(backend.working_dir, draft.folder.join("backend"));
    assert_eq!(backend.executable, PathBuf::from("npm"));
    assert_eq!(backend.args, ["run", "start"]);
    assert_eq!(backend.stack, DraftStack::Node);
    assert!(backend.selected);
    assert_eq!(frontend.name, "frontend");
    assert_eq!(frontend.working_dir, draft.folder.join("frontend"));
    assert_eq!(frontend.executable, PathBuf::from("npm"));
    assert_eq!(frontend.args, ["run", "dev"]);
    assert_eq!(frontend.stack, DraftStack::Vite);
    assert!(frontend.selected);
}

#[test]
fn unknown_and_empty_folders_return_successful_empty_drafts() {
    let unknown = fixture("unknown");

    let unknown_draft = detect_project(&unknown).unwrap();
    assert_eq!(unknown_draft.folder, unknown);
    assert!(unknown_draft.instances.is_empty());

    let empty =
        std::env::temp_dir().join(format!("stackpad-empty-add-project-{}", std::process::id()));
    std::fs::create_dir(&empty).unwrap();
    let result = detect_project(&empty);
    std::fs::remove_dir(&empty).unwrap();

    let empty_draft = result.unwrap();
    assert_eq!(empty_draft.folder, empty);
    assert!(empty_draft.instances.is_empty());
}

#[test]
fn file_path_is_rejected_as_project_folder() {
    let file = fixture("vite-react/package.json");

    let error = detect_project(&file).unwrap_err();
    let error: &CommandError = &error;
    assert_eq!(error.code, "invalid_request");
}

#[cfg(windows)]
#[test]
fn metadata_read_error_returns_safe_actionable_error() {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

    let temp = TempDir::new();
    let metadata = temp.path().join("package.json");
    std::fs::write(&metadata, r#"{"scripts":{"start":"node server.js"}}"#).unwrap();
    let _denied = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(metadata)
        .unwrap();

    let error = detect_project(temp.path()).unwrap_err();

    assert_eq!(error.code, "detection_failed");
    assert_eq!(
        error.message,
        "Could not read project metadata. Check folder permissions and try again."
    );
    assert!(
        !error
            .message
            .contains(&temp.path().to_string_lossy().to_string())
    );
    assert!(!error.message.to_lowercase().contains("os error"));
}
