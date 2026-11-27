use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use stackpad_app::{AppState, ProjectStatus};
use stackpad_core::{
    model::{
        Command, DetectedStack, Instance, InstanceId, ProcessExit, ProcessExitCause,
        ProcessMetrics, Project, ProjectId,
    },
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
    store::ProjectStore,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        for _ in 0..100 {
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("stackpad-runtime-test-{}-{id}", std::process::id()));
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

struct Handle(String);

impl ProcessHandle for Handle {}

#[derive(Default)]
struct FakeBackend {
    active: Mutex<BTreeMap<String, mpsc::Sender<ProcessEvent>>>,
    starts: Mutex<Vec<String>>,
    stops: Mutex<Vec<String>>,
    stop_gate: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    fail_stops: Mutex<BTreeSet<String>>,
}

impl ProcessBackend for FakeBackend {
    fn start(
        &self,
        instance: &Instance,
        events: mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        let id = instance.id.as_str().to_owned();
        self.starts.lock().unwrap().push(id.clone());
        self.active.lock().unwrap().insert(id.clone(), events);
        Ok(Box::new(Handle(id)))
    }

    fn stop(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError> {
        let run = run as *const dyn ProcessHandle as *const Handle;
        // The backend receives only handles it created.
        let id = unsafe { &*run }.0.clone();
        self.stops.lock().unwrap().push(id.clone());
        let gate = self.stop_gate.lock().unwrap().take();
        if let Some((entered, release)) = gate {
            let _ = entered.send(());
            release
                .recv_timeout(Duration::from_secs(2))
                .map_err(|_| ProcessError::Stop(std::io::Error::other("test barrier timeout")))?;
        }
        if self.fail_stops.lock().unwrap().contains(&id) {
            return Err(ProcessError::Stop(std::io::Error::other(
                "injected stop failure",
            )));
        }
        if let Some(events) = self.active.lock().unwrap().remove(&id) {
            events
                .send(ProcessEvent::Exited {
                    instance_id: InstanceId::new(id).unwrap(),
                    exit: ProcessExit {
                        code: 0,
                        forced: false,
                        cause: ProcessExitCause::RequestedStop,
                    },
                })
                .map_err(|_| ProcessError::RunEnded)?;
        }
        Ok(())
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        let active = std::mem::take(&mut *self.active.lock().unwrap());
        for (id, events) in active {
            events
                .send(ProcessEvent::Exited {
                    instance_id: InstanceId::new(id).unwrap(),
                    exit: ProcessExit {
                        code: 0,
                        forced: false,
                        cause: ProcessExitCause::RequestedStop,
                    },
                })
                .map_err(|_| ProcessError::RunEnded)?;
        }
        Ok(())
    }

    fn sample_metrics(&self, _: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        Ok(ProcessMetrics {
            cpu_percent: Some(12.5),
            working_set_bytes: 42,
        })
    }
}

fn instance(id: &str, environment: BTreeMap<String, String>) -> Instance {
    Instance {
        id: InstanceId::new(id.into()).unwrap(),
        name: id.into(),
        working_dir: PathBuf::from("."),
        stack: DetectedStack::Node,
        command: Command {
            executable: PathBuf::from("synthetic-test-command"),
            args: Vec::new(),
        },
        flags: Vec::new(),
        environment,
        manual_url: None,
    }
}

fn project(id: &str, instances: Vec<Instance>) -> Project {
    Project {
        id: ProjectId::new(id.into()).unwrap(),
        name: id.into(),
        root: PathBuf::from("."),
        instances,
        last_run: None,
    }
}

fn seed(path: &Path, projects: &[Project]) {
    let mut store = ProjectStore::open(path.to_path_buf());
    for project in projects {
        if project.instances.iter().any(|i| !i.environment.is_empty()) {
            store.unlock("synthetic test passphrase").unwrap();
            store.add(project).unwrap();
            store.lock();
        } else {
            store.add_metadata(project).unwrap();
        }
    }
}

fn app(temp: &TempDir, projects: &[Project], backend: Arc<FakeBackend>) -> AppState {
    let store = temp.path().join("projects.json");
    seed(&store, projects);
    AppState::with_backend(store, temp.path().join("logs"), backend)
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !condition() {
        assert!(
            std::time::Instant::now() < deadline,
            "runtime state timed out"
        );
        std::thread::yield_now();
    }
}

fn one_running_app(temp: &TempDir, backend: Arc<FakeBackend>) -> AppState {
    app(
        temp,
        &[project(
            "one",
            vec![instance("one-instance", BTreeMap::new())],
        )],
        backend,
    )
}

#[test]
fn stopping_one_active_project_leaves_other_project_running() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[
            project("one", vec![instance("one-instance", BTreeMap::new())]),
            project("two", vec![instance("two-instance", BTreeMap::new())]),
        ],
        backend.clone(),
    );

    state.project_run("one").unwrap();
    state.project_run("two").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 2);
    state.project_stop("one").unwrap();

    wait_until(|| backend.stops.lock().unwrap().len() == 1);
    let snapshot = state.projects_list().unwrap();
    assert_eq!(snapshot.running_count, 1);
    assert_eq!(snapshot.projects[0].status, ProjectStatus::Stopped);
    assert_eq!(snapshot.projects[1].status, ProjectStatus::Running);
    assert_eq!(*backend.stops.lock().unwrap(), ["one-instance"]);
}

#[test]
fn active_project_cannot_be_removed_and_saved_entry_remains() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "active",
            vec![instance("active-instance", BTreeMap::new())],
        )],
        backend.clone(),
    );
    state.project_run("active").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 1);

    let error = state.project_remove("active").unwrap_err();

    assert_eq!(error.code, "project_active");
    assert_eq!(state.projects_list().unwrap().total_count, 1);
}

#[test]
fn locked_override_rejects_affected_instance_but_starts_unencrypted_peer() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "mixed",
            vec![
                instance(
                    "locked",
                    BTreeMap::from([("SYNTHETIC".into(), "not-a-real-secret".into())]),
                ),
                instance("plain", BTreeMap::new()),
            ],
        )],
        backend.clone(),
    );

    let error = state.project_run("mixed").unwrap_err();

    assert_eq!(error.code, "vault_locked");
    wait_until(|| !backend.starts.lock().unwrap().is_empty());
    assert_eq!(*backend.starts.lock().unwrap(), ["plain"]);
    assert_eq!(state.projects_list().unwrap().running_count, 1);
}

#[test]
fn stop_exposes_stopping_until_fake_backend_barrier_releases() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    *backend.stop_gate.lock().unwrap() = Some((entered_tx, release_rx));
    let state = Arc::new(one_running_app(&temp, backend.clone()));
    state.project_run("one").unwrap();

    let stopping_state = state.clone();
    let stop_thread = std::thread::spawn(move || stopping_state.project_stop("one"));
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("stop reached controlled backend barrier");
    assert_eq!(
        state.projects_list().unwrap().projects[0].status,
        ProjectStatus::Stopping
    );
    release_tx.send(()).unwrap();
    stop_thread.join().unwrap().unwrap();
    assert_eq!(
        state.projects_list().unwrap().projects[0].status,
        ProjectStatus::Stopped
    );
}

#[test]
fn sampled_metrics_appear_while_running_and_clear_after_stop() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = one_running_app(&temp, backend);
    state.project_run("one").unwrap();

    let running = state.projects_list().unwrap();
    assert_eq!(running.running_count, 1);
    assert_eq!(running.cpu_percent, 12.5);
    assert_eq!(running.memory_bytes, 42);

    state.project_stop("one").unwrap();
    let stopped = state.projects_list().unwrap();
    assert_eq!(stopped.running_count, 0);
    assert_eq!(stopped.cpu_percent, 0.0);
    assert_eq!(stopped.memory_bytes, 0);
}

#[test]
fn shutdown_stops_owned_runs_and_rejects_later_actions() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[
            project("one", vec![instance("one-instance", BTreeMap::new())]),
            project("two", vec![instance("two-instance", BTreeMap::new())]),
        ],
        backend.clone(),
    );
    state.project_run("one").unwrap();
    state.project_run("two").unwrap();

    state.shutdown().unwrap();

    let mut stopped = backend.stops.lock().unwrap().clone();
    stopped.sort();
    assert_eq!(stopped, ["one-instance", "two-instance"]);
    assert_eq!(
        state.project_run("one").unwrap_err().code,
        "shutdown_failed"
    );
    assert_eq!(
        state.project_stop("two").unwrap_err().code,
        "shutdown_failed"
    );
}

#[test]
fn shutdown_attempts_all_projects_reports_failure_and_can_be_retried() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[
            project("one", vec![instance("one-instance", BTreeMap::new())]),
            project("two", vec![instance("two-instance", BTreeMap::new())]),
        ],
        backend.clone(),
    );
    state.project_run("one").unwrap();
    state.project_run("two").unwrap();
    backend
        .fail_stops
        .lock()
        .unwrap()
        .insert("one-instance".into());

    assert_eq!(state.shutdown().unwrap_err().code, "shutdown_failed");
    let stopped = backend.stops.lock().unwrap().clone();
    assert!(stopped.contains(&"one-instance".to_owned()));
    assert!(stopped.contains(&"two-instance".to_owned()));

    backend.fail_stops.lock().unwrap().clear();
    assert!(state.shutdown().is_ok());
}
