use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use stackpad_app::{AppState, CommandError};
use stackpad_core::{
    model::{Command, DetectedStack, Instance, InstanceId, Project, ProjectId},
    store::ProjectStore,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let base = std::env::temp_dir();
        for _ in 0..100 {
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = base.join(format!("stackpad-app-test-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create test directory: {error}"),
            }
        }
        panic!("could not allocate test directory")
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn instance(id: &str, name: &str, stack: DetectedStack) -> Instance {
    Instance {
        id: InstanceId::new(id.into()).unwrap(),
        name: name.into(),
        working_dir: PathBuf::from("project"),
        stack,
        command: Command {
            executable: PathBuf::from("node"),
            args: vec!["secret-command-argument".into()],
        },
        flags: vec![],
        environment: BTreeMap::new(),
        manual_url: None,
    }
}

fn project(id: &str, name: &str, instances: Vec<Instance>, last_run: Option<i64>) -> Project {
    Project {
        id: ProjectId::new(id.into()).unwrap(),
        name: name.into(),
        root: PathBuf::from("project"),
        instances,
        last_run: last_run.map(|seconds| {
            if seconds >= 0 {
                UNIX_EPOCH + Duration::from_secs(seconds as u64)
            } else {
                UNIX_EPOCH - Duration::from_secs(seconds.unsigned_abs())
            }
        }),
    }
}

fn seed(store_path: &Path, projects: &[Project]) {
    let mut store = ProjectStore::open(store_path.to_path_buf());
    for project in projects {
        store.add_metadata(project).unwrap();
    }
}

#[test]
fn initial_empty_snapshot_has_zero_runtime_totals() {
    let temp = TempDir::new();
    let state = AppState::open(temp.path().join("projects.json"));

    let snapshot = state.projects_list().unwrap();
    assert!(snapshot.projects.is_empty());
    assert_eq!(snapshot.total_count, 0);
    assert_eq!(snapshot.running_count, 0);
    assert_eq!(snapshot.cpu_percent, 0.0);
    assert_eq!(snapshot.memory_bytes, 0);
}

#[test]
fn initial_populated_snapshot_projects_saved_metadata_without_runtime_data() {
    let temp = TempDir::new();
    let store_path = temp.path().join("projects.json");
    seed(
        &store_path,
        &[project(
            "p1",
            "Example",
            vec![
                instance("i1", "Web", DetectedStack::Vite),
                instance("i2", "Mobile", DetectedStack::Vite),
                instance("i3", "Node worker", DetectedStack::Node),
            ],
            Some(-7),
        )],
    );
    let state = AppState::open(store_path);

    let snapshot = state.projects_list().unwrap();
    assert_eq!(snapshot.total_count, 1);
    assert_eq!(snapshot.running_count, 0);
    assert_eq!(snapshot.cpu_percent, 0.0);
    assert_eq!(snapshot.memory_bytes, 0);
    let [row] = snapshot.projects.as_slice() else {
        panic!("expected one project row");
    };
    assert_eq!(row.id, "p1");
    assert_eq!(row.name, "Example");
    assert_eq!(row.path, "project");
    assert_eq!(row.stack_badges, ["Vite", "Node"]);
    assert_eq!(row.instance_names, ["Web", "Mobile", "Node worker"]);
    assert_eq!(row.instance_count, 3);
    assert_eq!(row.running_count, 0);
    assert_eq!(row.last_run_unix_seconds, Some(-7));
    assert_eq!(row.status, stackpad_app::ProjectStatus::Stopped);
}

#[test]
fn missing_project_delete_returns_typed_error_and_preserves_project_files() {
    let temp = TempDir::new();
    let project_dir = temp.path().join("user-project");
    fs::create_dir(&project_dir).unwrap();
    fs::write(project_dir.join("keep.txt"), "user data").unwrap();
    let state = AppState::open(temp.path().join("projects.json"));

    let error = state.project_remove("missing").unwrap_err();
    let error: &CommandError = &error;
    assert_eq!(error.code, "project_not_found");
    assert!(project_dir.join("keep.txt").is_file());
}

#[test]
fn removing_saved_project_preserves_project_files() {
    let temp = TempDir::new();
    let store_path = temp.path().join("projects.json");
    let project_dir = temp.path().join("user-project");
    fs::create_dir(&project_dir).unwrap();
    fs::write(project_dir.join("keep.txt"), "user data").unwrap();
    seed(
        &store_path,
        &[project(
            "p1",
            "StackPad",
            vec![instance("i1", "Web", DetectedStack::Vite)],
            None,
        )],
    );
    let state = AppState::open(store_path);

    state.project_remove("p1").unwrap();

    assert!(state.projects_list().unwrap().projects.is_empty());
    assert_eq!(
        fs::read_to_string(project_dir.join("keep.txt")).unwrap(),
        "user data"
    );
}

#[test]
fn corrupted_store_returns_generic_typed_error_without_store_details() {
    let temp = TempDir::new();
    let store_path = temp.path().join("projects.json");
    fs::write(&store_path, "not valid store data").unwrap();
    let state = AppState::open(store_path);

    let error = state.projects_list().unwrap_err();
    let error: &CommandError = &error;
    assert_eq!(error.code, "store_unavailable");
    assert_eq!(error.message, "Projects are temporarily unavailable.");
    assert!(!error.message.to_lowercase().contains("corrupt"));
}
