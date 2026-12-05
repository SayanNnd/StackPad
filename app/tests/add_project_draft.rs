use std::path::{Path, PathBuf};

use stackpad_app::{AppState, CommandError, DraftStack, detect_project};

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
fn add_project_example_reads_requested_folder_and_accepts_empty_template_without_writing() {
    let temp = TempDir::new();
    let selected = temp.path().join("selected");
    let sibling = temp.path().join("sibling");
    std::fs::create_dir_all(&selected).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    std::fs::write(selected.join(".env.example"), "TOKEN=placeholder\nEMPTY=\n").unwrap();
    std::fs::write(sibling.join(".env.example"), "SIBLING=not-selected\n").unwrap();
    let state = AppState::open(temp.path().join("projects.json"));
    let original = std::fs::read(selected.join(".env.example")).unwrap();

    let entries = state.draft_environment_example(&selected).unwrap();

    assert_eq!(entries.len(), 2, "wrong number of template entries");
    assert_eq!(entries[0].key, "TOKEN", "requested key missing");
    assert_eq!(entries[0].placeholder, "placeholder", "placeholder missing");
    assert_eq!(entries[1].key, "EMPTY", "empty example key missing");
    assert_eq!(
        entries[1].placeholder, "",
        "empty example was not preserved"
    );
    assert!(
        entries.iter().all(|entry| entry.key != "SIBLING"),
        "sibling folder example leaked"
    );
    assert_eq!(
        std::fs::read(selected.join(".env.example")).unwrap(),
        original,
        "reading draft example modified its source"
    );
    assert!(
        !selected.join(".env").exists(),
        "reading draft example created a real environment file"
    );

    let empty = temp.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    std::fs::write(empty.join(".env.example"), "").unwrap();
    assert!(
        state.draft_environment_example(&empty).unwrap().is_empty(),
        "empty template should return no entries"
    );
}

#[test]
fn draft_environment_example_at_allows_folders_within_root() {
    let temp = TempDir::new();
    let root = temp.path().join("chosen");
    let nested = root.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(root.join(".env.example"), "ROOT_KEY=root-placeholder\n").unwrap();
    std::fs::write(
        nested.join(".env.example"),
        "NESTED_KEY=nested-placeholder\n",
    )
    .unwrap();
    let state = AppState::open(temp.path().join("projects.json"));

    let root_result = state.draft_environment_example_at(&root, Path::new("."));
    let nested_absolute = state.draft_environment_example_at(&root, &nested);
    let nested_relative = state.draft_environment_example_at(&root, Path::new("nested"));

    assert!(
        matches!(root_result, Ok(ref example) if example.entries.iter().any(|entry| entry.key == "ROOT_KEY")),
        "root folder example should be accepted"
    );
    assert!(
        matches!(nested_absolute, Ok(ref example) if example.entries.iter().any(|entry| entry.key == "NESTED_KEY")),
        "absolute nested folder example should be accepted"
    );
    assert!(
        matches!(nested_relative, Ok(ref example) if example.entries.iter().any(|entry| entry.key == "NESTED_KEY")),
        "relative nested folder example should be accepted"
    );
}

#[test]
fn draft_environment_example_at_rejects_sibling_outside_root_without_content() {
    let temp = TempDir::new();
    let root = temp.path().join("chosen");
    let sibling = temp.path().join("sibling");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    std::fs::write(
        sibling.join(".env.example"),
        "PRIVATE_KEY=must-not-return\n",
    )
    .unwrap();
    let state = AppState::open(temp.path().join("projects.json"));

    let absolute = state.draft_environment_example_at(&root, &sibling);
    let relative = state.draft_environment_example_at(&root, Path::new("../sibling"));

    for result in [absolute, relative] {
        match result {
            Err(error) => assert_eq!(
                error.message, "Example variables are unavailable.",
                "outside-folder error must be generic"
            ),
            Ok(_) => panic!("outside folder example unexpectedly returned content"),
        }
    }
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
