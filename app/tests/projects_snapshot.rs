use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use stackpad_app::{AppState, CommandError};
use stackpad_core::{
    model::{Command, DetectedStack, Instance, InstanceId, Project, ProjectId},
    store::{EnvironmentChange, ProjectStore},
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
fn project_detail_environment_availability_is_per_instance_working_directory_and_marker_file() {
    let temp = TempDir::new();
    let store_path = temp.path().join("projects.json");
    let root = temp.path().join("project");
    let peer = root.join("peer");
    let missing = root.join("missing");
    fs::create_dir_all(&peer).unwrap();
    fs::create_dir_all(&missing).unwrap();
    // Synthetic marker bytes verify presence only; these must never be imported or exposed.
    fs::write(root.join(".env"), b"SYNTHETIC=do-not-read").unwrap();
    fs::write(peer.join(".env.example"), b"SYNTHETIC=example-only").unwrap();
    fs::create_dir(missing.join(".env")).unwrap();
    let mut root_instance = instance("root", "Root", DetectedStack::Vite);
    root_instance.working_dir = PathBuf::from(".");
    let mut peer_instance = instance("peer", "Peer", DetectedStack::Vite);
    peer_instance.working_dir = PathBuf::from("peer");
    let mut missing_instance = instance("missing", "Missing", DetectedStack::Vite);
    missing_instance.working_dir = PathBuf::from("missing");
    let mut no_marker_instance = instance("no-marker", "No marker", DetectedStack::Vite);
    no_marker_instance.working_dir = PathBuf::from("empty");
    fs::create_dir(root.join("empty")).unwrap();
    let mut synthetic_project = project(
        "p1",
        "StackPad",
        vec![
            root_instance,
            peer_instance,
            missing_instance,
            no_marker_instance,
        ],
        None,
    );
    synthetic_project.root = root;
    seed(&store_path, &[synthetic_project]);
    let state = AppState::open(store_path);

    let detail = state.project_detail("p1").unwrap();

    assert_eq!(
        detail
            .instances
            .iter()
            .map(|instance| instance.environment_available)
            .collect::<Vec<_>>(),
        [true, true, false, false],
    );
}

#[test]
fn encrypted_environment_migration_keeps_environment_available_without_markers_while_locked() {
    let temp = TempDir::new();
    let store_path = temp.path().join("projects.json");
    let root = temp.path().join("project");
    let empty = root.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let mut saved = project(
        "migration-project",
        "Migration",
        vec![instance("server", "Server", DetectedStack::Node)],
        None,
    );
    saved.root = root;
    seed(&store_path, &[saved]);

    let state = AppState::open(store_path);
    state
        .vault_unlock("synthetic migration passphrase".into())
        .unwrap();
    state
        .environment_profile_save(
            "migration-project",
            "server",
            "Default",
            &[EnvironmentChange::Set {
                key: "SYNTHETIC_KEY".into(),
                value: "synthetic-value".into(),
            }],
        )
        .unwrap();
    state
        .instance_environment_save(
            "migration-project",
            "server",
            &[EnvironmentChange::Set {
                key: "LEGACY_KEY".into(),
                value: "synthetic-legacy-value".into(),
            }],
        )
        .unwrap();
    state.vault_lock().unwrap();

    let detail = state.project_detail("migration-project").unwrap();
    assert!(
        detail.instances[0].environment_available,
        "encrypted values must keep Environment reachable for migration without marker files, including while vault is locked"
    );
}

#[test]
fn environment_example_reads_only_the_requested_instance_folder_without_writing_files() {
    let temp = TempDir::new();
    let store_path = temp.path().join("projects.json");
    let root = temp.path().join("project");
    let selected = root.join("selected");
    let other = root.join("other");
    fs::create_dir_all(&selected).unwrap();
    fs::create_dir_all(&other).unwrap();
    fs::write(
        selected.join(".env.example"),
        "API_URL=https://example.invalid\nEMPTY_KEY=\nINLINE=value # comment\nQUOTED=\"literal # value\"\n",
    )
    .unwrap();
    fs::write(other.join(".env.example"), "OTHER_KEY=other-example\n").unwrap();
    let mut first = instance("selected", "Selected", DetectedStack::Vite);
    first.working_dir = PathBuf::from("selected");
    let mut second = instance("other", "Other", DetectedStack::Vite);
    second.working_dir = PathBuf::from("other");
    let mut seeded = project("p1", "Project", vec![first, second], None);
    seeded.root = root;
    seed(&store_path, &[seeded]);

    let state = AppState::open(store_path);
    let before = fs::read(selected.join(".env.example")).unwrap();
    let entries = state.environment_example("p1", "selected").unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.key.as_str())
            .collect::<Vec<_>>(),
        ["API_URL", "EMPTY_KEY", "INLINE", "QUOTED"],
        "requested example keys were not parsed"
    );
    assert_eq!(entries[0].placeholder, "https://example.invalid");
    assert_eq!(entries[1].placeholder, "");
    assert_eq!(entries[2].placeholder, "value # comment");
    assert_eq!(entries[3].placeholder, "literal # value");
    assert!(
        entries.iter().all(|entry| entry.key != "OTHER_KEY"),
        "example from sibling instance folder leaked"
    );
    assert_eq!(
        fs::read(selected.join(".env.example")).unwrap(),
        before,
        "reading example modified its source file"
    );
    assert!(
        !selected.join(".env").exists(),
        "reading example created a real environment file"
    );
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
