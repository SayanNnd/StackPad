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
        Command, DetectedStack, Instance, InstanceId, LogLine, OutputStream, ProcessExit,
        ProcessExitCause, ProcessMetrics, Project, ProjectId,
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
    wait_until_timeout(Duration::from_secs(2), &mut condition);
}

fn wait_until_timeout(timeout: Duration, mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + timeout;
    while !condition() {
        assert!(
            std::time::Instant::now() < deadline,
            "runtime state timed out"
        );
        std::thread::yield_now();
    }
}

fn send_line(backend: &FakeBackend, instance_id: &str, text: impl Into<String>) {
    backend.active.lock().unwrap()[instance_id]
        .send(ProcessEvent::Line {
            instance_id: InstanceId::new(instance_id.into()).unwrap(),
            line: LogLine {
                stream: OutputStream::Stdout,
                text: text.into(),
            },
        })
        .unwrap();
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

#[test]
fn instance_actions_validate_saved_project_and_instance_ids() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project("saved", vec![instance("known", BTreeMap::new())])],
        backend.clone(),
    );

    assert_eq!(
        state.instance_start("missing", "known").unwrap_err().code,
        "project_not_found"
    );
    assert_eq!(
        state.instance_start("saved", "missing").unwrap_err().code,
        "instance_not_found"
    );
    assert_eq!(
        state.instance_stop("missing", "known").unwrap_err().code,
        "project_not_found"
    );
    assert_eq!(
        state.instance_stop("saved", "missing").unwrap_err().code,
        "instance_not_found"
    );
    assert!(backend.starts.lock().unwrap().is_empty());
    assert!(backend.stops.lock().unwrap().is_empty());
}

#[test]
fn starting_and_stopping_one_instance_preserves_peer_and_project_runtime() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "saved",
            vec![
                instance("first", BTreeMap::new()),
                instance("peer", BTreeMap::new()),
            ],
        )],
        backend.clone(),
    );

    state.instance_start("saved", "first").unwrap();
    state.instance_start("saved", "peer").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 2);

    // A project-list query must not own or destroy the app-managed runtime.
    let running = state.projects_list().unwrap();
    assert_eq!(running.running_count, 2);
    assert_eq!(running.projects[0].running_count, 2);
    wait_until(|| {
        let sampled = state.projects_list().unwrap();
        sampled.cpu_percent == 25.0 && sampled.memory_bytes == 84
    });
    let running = state.projects_list().unwrap();
    assert_eq!(running.cpu_percent, 25.0);
    assert_eq!(running.memory_bytes, 84);

    state.instance_stop("saved", "first").unwrap();
    wait_until(|| backend.stops.lock().unwrap().len() == 1);

    let after = state.projects_list().unwrap();
    assert_eq!(after.running_count, 1);
    assert_eq!(after.projects[0].running_count, 1);
    assert_eq!(after.projects[0].status, ProjectStatus::Running);
    assert_eq!(*backend.stops.lock().unwrap(), ["first"]);
    assert_eq!(
        backend
            .active
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>(),
        ["peer"]
    );
}

#[test]
fn project_detail_exposes_saved_instance_metadata_without_secrets_when_idle() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let secret = "detail-secret-value";
    let state = app(
        &temp,
        &[project(
            "saved",
            vec![instance(
                "web",
                BTreeMap::from([("API_TOKEN".into(), secret.into())]),
            )],
        )],
        backend,
    );

    let detail = state.project_detail("saved").unwrap();
    assert_eq!(detail.id, "saved");
    assert_eq!(detail.name, "saved");
    assert_eq!(detail.path, ".");
    assert_eq!(detail.status, ProjectStatus::Stopped);
    let [row] = detail.instances.as_slice() else {
        panic!("expected one instance");
    };
    assert_eq!(row.id, "web");
    assert_eq!(row.name, "web");
    assert_eq!(row.stack, "Node");
    assert_eq!(row.command, "synthetic-test-command");
    assert_eq!(row.state, stackpad_core::model::InstanceState::Idle);
    assert_eq!(row.metrics, None);
    assert_eq!(row.loopback_port, None);
    assert_eq!(row.exit_code, None);
    let serialized = serde_json::to_string(&detail).unwrap();
    assert!(!serialized.contains("API_TOKEN"));
    assert!(!serialized.contains(secret));
    assert!(!serialized.contains("synthetic test passphrase"));
}

#[test]
fn project_detail_reports_running_metrics_and_loopback_port() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = one_running_app(&temp, backend.clone());
    state.instance_start("one", "one-instance").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 1);

    let detail = state.project_detail("one").unwrap();
    assert_eq!(detail.status, ProjectStatus::Running);
    let [row] = detail.instances.as_slice() else {
        panic!("expected one instance");
    };
    assert_eq!(row.state, stackpad_core::model::InstanceState::Running);
    assert_eq!(
        row.metrics
            .as_ref()
            .map(|m| (m.cpu_percent, m.working_set_bytes)),
        Some((Some(12.5), 42))
    );
    assert_eq!(row.loopback_port, None);
}

#[test]
fn project_detail_reports_monotonic_uptime_while_any_instance_runs() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "saved",
            vec![
                instance("first", BTreeMap::new()),
                instance("peer", BTreeMap::new()),
            ],
        )],
        backend.clone(),
    );

    assert_eq!(state.project_detail("saved").unwrap().uptime_seconds, None);

    state.instance_start("saved", "first").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 1);
    assert_eq!(
        state.project_detail("saved").unwrap().uptime_seconds,
        Some(0)
    );

    state.instance_start("saved", "peer").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 2);
    let detail = state.project_detail("saved").unwrap();
    assert!(detail.uptime_seconds.is_some());
    let uptime = detail.uptime_seconds.unwrap();

    state.instance_stop("saved", "first").unwrap();
    wait_until(|| backend.stops.lock().unwrap().len() == 1);
    assert_eq!(
        state.project_detail("saved").unwrap().uptime_seconds,
        Some(uptime)
    );

    state.instance_stop("saved", "peer").unwrap();
    wait_until(|| backend.stops.lock().unwrap().len() == 2);
    assert_eq!(state.project_detail("saved").unwrap().uptime_seconds, None);

    state.instance_start("saved", "first").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 3);
    assert_eq!(
        state.project_detail("saved").unwrap().uptime_seconds,
        Some(0)
    );

    drop(state);
    backend.active.lock().unwrap().clear();
}

#[test]
fn project_detail_extracts_loopback_port_from_selected_instance_output() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "saved",
            vec![
                instance("first", BTreeMap::new()),
                instance("peer", BTreeMap::new()),
            ],
        )],
        backend.clone(),
    );
    state.instance_start("saved", "first").unwrap();
    state.instance_start("saved", "peer").unwrap();
    wait_until(|| backend.active.lock().unwrap().len() == 2);

    let first = backend.active.lock().unwrap()["first"].clone();
    first
        .send(ProcessEvent::Line {
            instance_id: InstanceId::new("first".into()).unwrap(),
            line: LogLine {
                stream: OutputStream::Stdout,
                text: "Local: http://localhost:5173/".into(),
            },
        })
        .unwrap();
    drop(first);

    wait_until(|| {
        state
            .project_detail("saved")
            .unwrap()
            .instances
            .iter()
            .any(|row| row.id == "first" && row.loopback_port == Some(5173))
    });
    let detail = state.project_detail("saved").unwrap();
    assert_eq!(
        detail
            .instances
            .iter()
            .find(|row| row.id == "peer")
            .unwrap()
            .loopback_port,
        None
    );

    state.instance_stop("saved", "first").unwrap();
    wait_until(|| {
        state
            .project_detail("saved")
            .unwrap()
            .instances
            .iter()
            .find(|row| row.id == "first")
            .unwrap()
            .loopback_port
            .is_none()
    });
}

#[test]
fn unexpected_exit_preserves_failed_instance_logs_and_running_peer() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "saved",
            vec![
                instance("first", BTreeMap::new()),
                instance("peer", BTreeMap::new()),
            ],
        )],
        backend.clone(),
    );
    state.instance_start("saved", "first").unwrap();
    state.instance_start("saved", "peer").unwrap();
    wait_until(|| backend.active.lock().unwrap().len() == 2);

    let first = backend.active.lock().unwrap()["first"].clone();
    first
        .send(ProcessEvent::Line {
            instance_id: InstanceId::new("first".into()).unwrap(),
            line: LogLine {
                stream: OutputStream::Stderr,
                text: "Error: distinctive failure".into(),
            },
        })
        .unwrap();
    first
        .send(ProcessEvent::Exited {
            instance_id: InstanceId::new("first".into()).unwrap(),
            exit: ProcessExit {
                code: 3,
                forced: false,
                cause: ProcessExitCause::Unrequested,
            },
        })
        .unwrap();
    drop(first);

    wait_until(|| {
        state.project_detail("saved").unwrap().instances[0].state
            == stackpad_core::model::InstanceState::Failed
    });
    let detail = state.project_detail("saved").unwrap();
    assert_eq!(detail.instances[0].exit_code, Some(3));
    assert_eq!(
        detail.instances[1].state,
        stackpad_core::model::InstanceState::Running
    );
    let logs = state
        .instance_logs("saved", "first", "distinctive", true)
        .unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].text, "Error: distinctive failure");
    assert!(logs[0].error_looking);
    assert!(
        state
            .instance_logs("saved", "peer", "", false)
            .unwrap()
            .is_empty()
    );
    assert!(
        state
            .instance_logs("saved", "peer", "distinctive", true)
            .unwrap()
            .is_empty()
    );

    drop(state);
    backend.active.lock().unwrap().clear();
}

#[test]
fn project_detail_instance_stop_keeps_peer_running() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "saved",
            vec![
                instance("first", BTreeMap::new()),
                instance("peer", BTreeMap::new()),
            ],
        )],
        backend.clone(),
    );
    state.instance_start("saved", "first").unwrap();
    state.instance_start("saved", "peer").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 2);

    state.instance_stop("saved", "first").unwrap();
    wait_until(|| backend.stops.lock().unwrap().len() == 1);

    let detail = state.project_detail("saved").unwrap();
    assert_eq!(detail.status, ProjectStatus::Running);
    assert_eq!(
        detail
            .instances
            .iter()
            .map(|row| (row.id.as_str(), row.state))
            .collect::<Vec<_>>(),
        [
            ("first", stackpad_core::model::InstanceState::Idle),
            ("peer", stackpad_core::model::InstanceState::Running),
        ]
    );
    assert_eq!(*backend.stops.lock().unwrap(), ["first"]);
}

#[test]
fn unknown_instance_start_does_not_start_any_backend_process() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project("saved", vec![instance("known", BTreeMap::new())])],
        backend.clone(),
    );

    assert_eq!(
        state.instance_start("saved", "unknown").unwrap_err().code,
        "instance_not_found"
    );
    assert!(backend.starts.lock().unwrap().is_empty());
    assert!(backend.active.lock().unwrap().is_empty());
}

#[test]
fn instance_logs_retain_latest_2000_lines_in_order() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project("saved", vec![instance("first", BTreeMap::new())])],
        backend.clone(),
    );
    state.instance_start("saved", "first").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("first"));

    for index in 0..2_100 {
        send_line(&backend, "first", format!("line-{index}"));
    }
    wait_until(|| {
        state
            .instance_logs("saved", "first", "", false)
            .unwrap()
            .last()
            .is_some_and(|line| line.text == "line-2099")
    });

    let lines = state.instance_logs("saved", "first", "", false).unwrap();
    assert_eq!(lines.first().unwrap().text, "line-100");
    assert_eq!(lines.last().unwrap().text, "line-2099");
    drop(state);
    backend.active.lock().unwrap().clear();
}

#[test]
fn instance_logs_are_byte_bounded_and_searchable_per_selected_instance() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "saved",
            vec![
                instance("first", BTreeMap::new()),
                instance("peer", BTreeMap::new()),
            ],
        )],
        backend.clone(),
    );
    state.instance_start("saved", "first").unwrap();
    state.instance_start("saved", "peer").unwrap();
    wait_until(|| backend.active.lock().unwrap().len() == 2);

    for index in 0..400 {
        send_line(
            &backend,
            "first",
            format!("{index:03} {}", "界".repeat(2_000)),
        );
    }
    send_line(&backend, "first", "MiXeD Error: boom");
    send_line(&backend, "first", "ordinary output");
    send_line(&backend, "peer", "peer-only error");

    wait_until_timeout(Duration::from_secs(10), || {
        state
            .instance_logs("saved", "first", "ordinary output", false)
            .unwrap()
            .last()
            .is_some_and(|line| line.text == "ordinary output")
            && state
                .instance_logs("saved", "peer", "peer-only error", false)
                .unwrap()
                .last()
                .is_some_and(|line| line.text == "peer-only error")
    });
    let all = state.instance_logs("saved", "first", "", false).unwrap();
    assert!(all.iter().map(|line| line.text.len()).sum::<usize>() <= 2 * 1024 * 1024);
    assert!(all.last().unwrap().text == "ordinary output");
    let searched = state
        .instance_logs("saved", "first", "mIxEd", false)
        .unwrap();
    assert_eq!(
        searched
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["MiXeD Error: boom"]
    );
    let errors = state.instance_logs("saved", "first", "", true).unwrap();
    assert!(all.iter().any(|line| line.text.starts_with("399 ")));
    assert!(errors.iter().any(|line| line.text == "MiXeD Error: boom"));
    assert!(!errors.iter().any(|line| line.text == "ordinary output"));
    let peer = state.instance_logs("saved", "peer", "", false).unwrap();
    assert_eq!(
        peer.iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["peer-only error"]
    );

    drop(state);
    backend.active.lock().unwrap().clear();
}

#[test]
fn clearing_instance_logs_preserves_disk_log_and_runtime_buffer() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project("saved", vec![instance("first", BTreeMap::new())])],
        backend.clone(),
    );
    state.instance_start("saved", "first").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("first"));
    send_line(&backend, "first", "persisted before clear");
    wait_until(|| {
        state
            .instance_logs("saved", "first", "", false)
            .unwrap()
            .last()
            .is_some_and(|line| line.text == "persisted before clear")
    });
    let log_root = temp.path().join("logs");
    let mut log_files = Vec::new();
    let mut pending = vec![log_root.clone()];
    while let Some(path) = pending.pop() {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                log_files.push(path);
            }
        }
    }
    assert!(!log_files.is_empty());
    let disk_content = log_files
        .iter()
        .map(|path| fs::read(path).unwrap())
        .collect::<Vec<_>>();
    assert!(
        disk_content
            .iter()
            .any(|bytes| { String::from_utf8_lossy(bytes).contains("persisted before clear") })
    );

    state.clear_instance_logs("saved", "first").unwrap();
    assert!(
        state
            .instance_logs("saved", "first", "", false)
            .unwrap()
            .is_empty()
    );
    assert!(
        state
            .instance_logs("saved", "first", "persisted", false)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        log_files
            .iter()
            .map(|path| fs::read(path).unwrap())
            .collect::<Vec<_>>(),
        disk_content
    );
    send_line(&backend, "first", "arrives after clear");
    wait_until(|| {
        state
            .instance_logs("saved", "first", "", false)
            .unwrap()
            .last()
            .is_some_and(|line| line.text == "arrives after clear")
    });

    drop(state);
    backend.active.lock().unwrap().clear();
}

#[test]
fn instance_log_path_tracks_selected_instance_after_stop_and_clear() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "saved",
            vec![
                instance("first", BTreeMap::new()),
                instance("peer", BTreeMap::new()),
                instance("never-run", BTreeMap::new()),
            ],
        )],
        backend.clone(),
    );

    assert_eq!(state.instance_log_path("saved", "never-run").unwrap(), None);
    assert_eq!(
        state
            .instance_log_path("missing", "first")
            .unwrap_err()
            .code,
        "project_not_found"
    );
    assert_eq!(
        state
            .instance_log_path("saved", "missing")
            .unwrap_err()
            .code,
        "instance_not_found"
    );

    state.instance_start("saved", "first").unwrap();
    state.instance_start("saved", "peer").unwrap();
    wait_until(|| backend.active.lock().unwrap().len() == 2);
    send_line(&backend, "first", "selected-instance output");
    send_line(&backend, "peer", "distinctive peer output");

    let mut path = None;
    wait_until(|| {
        path = state.instance_log_path("saved", "first").unwrap();
        path.is_some()
    });
    let path = path.expect("selected instance log path did not appear");
    wait_until(|| {
        fs::read_to_string(&path).is_ok_and(|text| text.contains("selected-instance output"))
    });
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("selected-instance output"));
    assert!(!content.contains("distinctive peer output"));

    state.instance_stop("saved", "first").unwrap();
    assert_eq!(
        state.instance_log_path("saved", "first").unwrap(),
        Some(path.clone())
    );
    state.clear_instance_logs("saved", "first").unwrap();
    assert_eq!(
        state.instance_log_path("saved", "first").unwrap(),
        Some(path.clone())
    );
    assert!(
        fs::read_to_string(path)
            .unwrap()
            .contains("selected-instance output")
    );

    drop(state);
    backend.active.lock().unwrap().clear();
}
