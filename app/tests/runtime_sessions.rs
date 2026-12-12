use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use stackpad_app::{
    AppState, DraftStack, InstanceDraft, InstanceSettings, InstanceSettingsSaveResult,
    ProjectStatus, SettingsCommand,
};
use stackpad_core::{
    model::{
        Command, DetectedStack, Instance, InstanceId, LogLine, OutputStream, ProcessExit,
        ProcessExitCause, ProcessMetrics, Project, ProjectId,
    },
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
    store::{EnvironmentChange, ProjectStore},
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
    started_environments: Mutex<Vec<(String, BTreeMap<String, String>)>>,
    started_with_expected_environment: Mutex<Vec<bool>>,
    stops: Mutex<Vec<String>>,
    stop_gate: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    fail_starts: Mutex<BTreeSet<String>>,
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
        if self.fail_starts.lock().unwrap().contains(&id) {
            return Err(ProcessError::Launch(std::io::Error::other(
                "injected launch failure",
            )));
        }
        self.started_environments
            .lock()
            .unwrap()
            .push((id.clone(), instance.environment.clone()));
        self.started_with_expected_environment.lock().unwrap().push(
            instance
                .environment
                .get("SYNTHETIC")
                .is_some_and(|value| value == "old-marker" || value == "next-marker"),
        );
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

fn corrupt_environment_ciphertext(path: &Path, project_id: &str, instance_id: &str) {
    let mut document: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let ciphertext = document["projects"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|project| project["metadata"]["id"] == project_id)
        .unwrap()["environments"][instance_id]["ciphertext"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut changed = ciphertext.into_bytes();
    changed[0] = if changed[0] == b'0' { b'1' } else { b'0' };
    document["projects"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|project| project["metadata"]["id"] == project_id)
        .unwrap()["environments"][instance_id]["ciphertext"] =
        String::from_utf8(changed).unwrap().into();
    fs::write(path, serde_json::to_vec(&document).unwrap()).unwrap();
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
fn successful_launch_persists_project_last_run() {
    let unix_now = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    };
    let mut missing_launches = Vec::new();
    for (label, launch) in [
        ("Run", AppState::project_run as fn(&AppState, &str) -> _),
        ("Start", |state: &AppState, project| {
            state.instance_start(project, "one-instance")
        }),
        ("Restart", |state: &AppState, project| {
            state.instance_restart(project, "one-instance")
        }),
    ] {
        let temp = TempDir::new();
        let state = one_running_app(&temp, Arc::default());
        assert_eq!(
            state.projects_list().unwrap().projects[0].last_run_unix_seconds,
            None
        );

        let before = unix_now();
        launch(&state, "one").unwrap();
        let after = unix_now();
        let last_run = state.projects_list().unwrap().projects[0].last_run_unix_seconds;
        let reopened = AppState::with_backend(
            temp.path().join("projects.json"),
            temp.path().join("logs"),
            Arc::new(FakeBackend::default()),
        );
        assert_eq!(
            reopened.projects_list().unwrap().projects[0].last_run_unix_seconds,
            last_run,
            "{label}: Last run should already be persisted when launch returns"
        );
        state.shutdown().unwrap();
        assert_eq!(
            state.projects_list().unwrap().projects[0].last_run_unix_seconds,
            last_run
        );
        if !last_run.is_some_and(|seconds| (before..=after).contains(&seconds)) {
            missing_launches.push((label, last_run, before..=after));
        }
    }
    assert!(
        missing_launches.is_empty(),
        "launches without a Last run in their wall-time interval: {missing_launches:?}"
    );
}

#[test]
fn failed_launch_and_stop_without_a_run_preserve_project_last_run() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    backend
        .fail_starts
        .lock()
        .unwrap()
        .insert("one-instance".into());
    let mut saved = project("one", vec![instance("one-instance", BTreeMap::new())]);
    saved.last_run = Some(UNIX_EPOCH + Duration::from_secs(1));
    let state = app(&temp, &[saved], backend.clone());

    state.instance_stop("one", "one-instance").unwrap();
    assert_eq!(
        state.projects_list().unwrap().projects[0].last_run_unix_seconds,
        Some(1)
    );
    assert_eq!(state.project_run("one").unwrap_err().code, "run_failed");
    assert_eq!(
        state.projects_list().unwrap().projects[0].last_run_unix_seconds,
        Some(1)
    );
    assert_eq!(*backend.starts.lock().unwrap(), ["one-instance"]);
    assert!(backend.stops.lock().unwrap().is_empty());

    let reopened = AppState::with_backend(
        temp.path().join("projects.json"),
        temp.path().join("logs"),
        Arc::new(FakeBackend::default()),
    );
    assert_eq!(
        reopened.projects_list().unwrap().projects[0].last_run_unix_seconds,
        Some(1)
    );
}

#[test]
fn browser_open_prefers_manual_url_while_stopped() {
    let temp = TempDir::new();
    let mut configured = instance("one-instance", BTreeMap::new());
    configured.manual_url = Some("http://192.168.1.20:4173/path".into());
    let state = app(&temp, &[project("one", vec![configured])], Arc::default());
    let mut opened = None;

    state
        .instance_open_browser("one", "one-instance", |url| {
            opened = Some(url.to_owned());
            Ok(())
        })
        .unwrap();

    assert_eq!(opened.as_deref(), Some("http://192.168.1.20:4173/path"));
}

#[test]
fn project_browser_opens_each_running_web_address_and_continues_after_failure() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "one",
            vec![
                instance("first", BTreeMap::new()),
                instance("second", BTreeMap::new()),
            ],
        )],
        backend.clone(),
    );
    state.project_run("one").unwrap();
    wait_until(|| backend.active.lock().unwrap().len() == 2);
    send_line(&backend, "first", "Local: http://localhost:4173/");
    send_line(&backend, "second", "Local: http://localhost:5173/");
    wait_until(|| {
        state
            .project_detail("one")
            .unwrap()
            .instances
            .iter()
            .all(|i| i.can_open_browser)
    });

    let mut attempted = Vec::new();
    assert_eq!(
        state
            .project_open_browser("one", |url| {
                attempted.push(url.to_owned());
                if url.contains("4173") {
                    Err(())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code,
        "browser_open_failed"
    );
    assert_eq!(attempted.len(), 2);
    assert!(attempted.iter().any(|url| url == "http://localhost:4173/"));
    assert!(attempted.iter().any(|url| url == "http://localhost:5173/"));
}

#[test]
fn instance_logs_strip_ansi_csi_and_osc_hyperlink_controls() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project("saved", vec![instance("first", BTreeMap::new())])],
        backend.clone(),
    );
    state.project_run("saved").unwrap();
    send_line(
        &backend,
        "first",
        "\u{1b}[32m  VITE\u{1b}[0m \u{1b}]8;;http://localhost:5173/\u{1b}\\Local: http://localhost:5173/\u{1b}]8;;\u{1b}\\",
    );
    wait_until(|| {
        state
            .instance_logs("saved", "first", "", false)
            .is_ok_and(|lines| !lines.is_empty())
    });

    let text = state.instance_logs("saved", "first", "", false).unwrap()[0]
        .text
        .clone();
    assert_eq!(text, "  VITE Local: http://localhost:5173/");
    assert!(!text.contains('\u{1b}'));
}

#[test]
fn browser_open_uses_current_line_url_and_clears_it_on_exit_and_restart() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = one_running_app(&temp, backend.clone());
    state.project_run("one").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("one-instance"));
    send_line(&backend, "one-instance", "Local: http://localhost:4173/");
    wait_until(|| {
        state
            .project_detail("one")
            .unwrap()
            .instances
            .iter()
            .any(|instance| instance.id == "one-instance" && instance.can_open_browser)
    });
    let mut opened = None;
    state
        .instance_open_browser("one", "one-instance", |url| {
            opened = Some(url.to_owned());
            Ok(())
        })
        .unwrap();
    assert_eq!(opened.as_deref(), Some("http://localhost:4173/"));

    let old_run = backend
        .active
        .lock()
        .unwrap()
        .remove("one-instance")
        .unwrap();
    old_run
        .send(ProcessEvent::Exited {
            instance_id: InstanceId::new("one-instance".into()).unwrap(),
            exit: ProcessExit {
                code: 0,
                forced: false,
                cause: ProcessExitCause::Unrequested,
            },
        })
        .unwrap();
    wait_until(|| {
        state
            .instance_open_browser("one", "one-instance", |_| Ok(()))
            .is_err()
    });

    old_run
        .send(ProcessEvent::Line {
            instance_id: InstanceId::new("one-instance".into()).unwrap(),
            line: LogLine {
                stream: OutputStream::Stdout,
                text: "Local: http://localhost:4174/".into(),
            },
        })
        .unwrap();
    drop(old_run);
    wait_until(|| {
        state
            .instance_logs("one", "one-instance", "localhost:4174", false)
            .unwrap()
            .iter()
            .any(|line| line.text.contains("localhost:4174"))
    });

    state.project_run("one").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("one-instance"));
    let mut called = false;
    assert!(
        state
            .instance_open_browser("one", "one-instance", |_| {
                called = true;
                Ok(())
            })
            .is_err()
    );
    assert!(!called);
    // A late line from the previous sender cannot restore the prior run's URL.
    wait_until(|| {
        state
            .instance_logs("one", "one-instance", "localhost:4174", false)
            .unwrap()
            .iter()
            .any(|line| line.text.contains("localhost:4174"))
    });
    let mut called = false;
    assert!(
        state
            .instance_open_browser("one", "one-instance", |_| {
                called = true;
                Ok(())
            })
            .is_err()
    );
    assert!(!called);
}

#[test]
fn browser_open_rejects_unsafe_manual_urls_without_calling_opener() {
    for url in [
        "javascript:alert(1)",
        "file:///tmp/page",
        "http://",
        "https://user:pass@example.com/",
        "http://example.com:bad/",
    ] {
        let temp = TempDir::new();
        let mut configured = instance("one-instance", BTreeMap::new());
        configured.manual_url = Some(url.into());
        let state = app(&temp, &[project("one", vec![configured])], Arc::default());
        let mut called = false;
        assert!(
            state
                .instance_open_browser("one", "one-instance", |_| {
                    called = true;
                    Ok(())
                })
                .is_err(),
            "accepted unsafe URL {url}"
        );
        assert!(!called, "opener called for {url}");
    }
}

#[test]
fn expo_http_fallback_yields_to_real_expo_url_and_clears_on_restart() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let mut expo = instance("one-instance", BTreeMap::new());
    expo.stack = DetectedStack::Expo;
    let state = app(&temp, &[project("one", vec![expo])], backend.clone());
    state.project_run("one").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("one-instance"));

    send_line(&backend, "one-instance", "Waiting on http://localhost:8081");
    wait_until(|| state.project_detail("one").unwrap().instances[0].can_open_browser);
    let detail = state.project_detail("one").unwrap();
    assert!(detail.instances[0].expo_url.is_none());
    assert!(detail.instances[0].expo_qr.is_none());

    send_line(
        &backend,
        "one-instance",
        "Metro waiting on exp://192.168.1.25:8081",
    );
    wait_until(|| {
        state.project_detail("one").unwrap().instances[0]
            .expo_url
            .is_some()
    });
    let detail = state.project_detail("one").unwrap();
    assert_eq!(
        detail.instances[0].expo_url.as_deref(),
        Some("exp://192.168.1.25:8081")
    );
    assert!(detail.instances[0].expo_qr.is_some());
    assert!(!detail.instances[0].can_open_browser);

    let old_run = backend
        .active
        .lock()
        .unwrap()
        .remove("one-instance")
        .unwrap();
    old_run
        .send(ProcessEvent::Exited {
            instance_id: InstanceId::new("one-instance".into()).unwrap(),
            exit: ProcessExit {
                code: 0,
                forced: false,
                cause: ProcessExitCause::Unrequested,
            },
        })
        .unwrap();
    drop(old_run);
    wait_until(|| {
        state.project_detail("one").unwrap().instances[0]
            .expo_url
            .is_none()
    });
    state.project_run("one").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("one-instance"));
    let detail = state.project_detail("one").unwrap();
    assert!(detail.instances[0].expo_url.is_none());
    assert!(detail.instances[0].expo_qr.is_none());
    assert!(!detail.instances[0].can_open_browser);
    send_line(&backend, "one-instance", "Waiting on http://localhost:8081");
    wait_until(|| state.project_detail("one").unwrap().instances[0].can_open_browser);
    let detail = state.project_detail("one").unwrap();
    assert!(detail.instances[0].expo_url.is_none());
    assert!(detail.instances[0].expo_qr.is_none());
    assert!(detail.instances[0].can_open_browser);
}

#[test]
fn expo_readiness_discovers_loopback_address_and_qr() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let (ports_tx, ports_rx) = mpsc::channel();
    let state = app(
        &temp,
        &[project("one", vec![expo_instance("one-instance", None)])],
        backend.clone(),
    )
    .with_expo_discovery(move |port| {
        ports_tx.send(port).unwrap();
        Some("exp://192.168.1.24:8081".into())
    });
    state.project_run("one").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("one-instance"));
    send_line(&backend, "one-instance", "Waiting on http://localhost:8081");
    assert_eq!(ports_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 8081);
    wait_until(|| {
        state.project_detail("one").unwrap().instances[0]
            .expo_qr
            .is_some()
    });
    let row = &state.project_detail("one").unwrap().instances[0];
    assert_eq!(row.expo_url.as_deref(), Some("exp://192.168.1.24:8081"));
    assert!(row.expo_qr.is_some());
    assert!(!row.can_open_browser);
}

#[test]
fn expo_discovery_only_runs_for_expo_readiness_without_manual_or_logged_url() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let (calls_tx, calls_rx) = mpsc::channel();
    let state = app(
        &temp,
        &[project(
            "one",
            vec![
                instance("node", BTreeMap::new()),
                expo_instance("manual", Some("exp://192.168.1.20:8081")),
                expo_instance("logged", None),
                expo_instance("lookup", None),
            ],
        )],
        backend.clone(),
    )
    .with_expo_discovery(move |port| {
        calls_tx.send(port).unwrap();
        Some("exp://192.168.1.24:8081".into())
    });
    state.project_run("one").unwrap();
    wait_until(|| backend.active.lock().unwrap().len() == 4);
    send_line(
        &backend,
        "logged",
        "Metro waiting on exp://192.168.1.22:8081",
    );
    wait_until(|| {
        state.project_detail("one").unwrap().instances[2]
            .expo_url
            .as_deref()
            == Some("exp://192.168.1.22:8081")
    });
    send_line(&backend, "node", "Waiting on http://localhost:8081");
    wait_until(|| state.project_detail("one").unwrap().instances[0].can_open_browser);
    send_line(&backend, "manual", "Waiting on http://localhost:8081");
    send_line(&backend, "lookup", "Waiting on http://localhost:8081");
    assert_eq!(calls_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 8081);
    assert!(calls_rx.try_recv().is_err());
    wait_until(|| {
        state.project_detail("one").unwrap().instances[3]
            .expo_url
            .as_deref()
            == Some("exp://192.168.1.24:8081")
    });
    let rows = state.project_detail("one").unwrap().instances;
    assert_eq!(rows[1].expo_url.as_deref(), Some("exp://192.168.1.20:8081"));
    assert_eq!(rows[2].expo_url.as_deref(), Some("exp://192.168.1.22:8081"));
    assert_eq!(rows[3].expo_url.as_deref(), Some("exp://192.168.1.24:8081"));
}

#[test]
fn expo_discovery_ignores_invalid_result_and_keeps_http_fallback() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let (lookup_tx, lookup_rx) = mpsc::channel();
    let state = app(
        &temp,
        &[project("one", vec![expo_instance("one-instance", None)])],
        backend.clone(),
    )
    .with_expo_discovery(move |port| {
        lookup_tx.send(port).unwrap();
        Some("http://example.com/not-expo".into())
    });
    state.project_run("one").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("one-instance"));
    send_line(&backend, "one-instance", "Waiting on http://localhost:8081");
    assert_eq!(
        lookup_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        8081
    );
    wait_until(|| state.project_detail("one").unwrap().instances[0].can_open_browser);
    let row = &state.project_detail("one").unwrap().instances[0];
    assert!(row.expo_url.is_none());
    assert!(row.expo_qr.is_none());
    assert!(row.can_open_browser);
}

#[test]
fn stale_expo_discovery_result_is_discarded_after_stop_and_restart() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let discoveries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let discovery_count = discoveries.clone();
    let state = app(
        &temp,
        &[project("one", vec![expo_instance("one-instance", None)])],
        backend.clone(),
    )
    .with_expo_discovery(move |_| {
        if discovery_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            entered_tx.send(()).unwrap();
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(2));
            Some("exp://192.168.1.24:8081".into())
        } else {
            Some("exp://192.168.1.25:8081".into())
        }
    });
    state.project_run("one").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("one-instance"));
    send_line(&backend, "one-instance", "Waiting on http://localhost:8081");
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    state.instance_stop("one", "one-instance").unwrap();
    state.instance_start("one", "one-instance").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("one-instance"));
    release_tx.send(()).unwrap();
    send_line(&backend, "one-instance", "Waiting on http://localhost:8081");
    wait_until(|| {
        state.project_detail("one").unwrap().instances[0]
            .expo_url
            .as_deref()
            == Some("exp://192.168.1.25:8081")
    });
    let row = &state.project_detail("one").unwrap().instances[0];
    assert_eq!(row.expo_url.as_deref(), Some("exp://192.168.1.25:8081"));
}

#[test]
fn browser_open_does_not_open_expo_instances_or_invalid_instance_ids() {
    let temp = TempDir::new();
    let mut expo = instance("one-instance", BTreeMap::new());
    expo.stack = DetectedStack::Expo;
    expo.manual_url = Some("exp://192.168.1.25:8081".into());
    let state = app(&temp, &[project("one", vec![expo])], Arc::default());
    let detail = state.project_detail("one").unwrap();
    assert!(detail.instances[0].expo_url.is_some());
    assert!(detail.instances[0].expo_qr.is_some());
    let mut called = false;
    assert!(
        state
            .instance_open_browser("one", "one-instance", |_| {
                called = true;
                Ok(())
            })
            .is_err()
    );
    assert!(!called);
    assert!(
        state
            .instance_open_browser("missing", "missing", |_| {
                called = true;
                Ok(())
            })
            .is_err()
    );
    assert!(!called);
}

#[test]
fn stopped_expo_manual_http_url_can_open_browser() {
    let temp = TempDir::new();
    let mut expo = instance("one-instance", BTreeMap::new());
    expo.stack = DetectedStack::Expo;
    expo.manual_url = Some("http://localhost:8081".into());
    let state = app(&temp, &[project("one", vec![expo])], Arc::default());
    let mut opened = None;

    state
        .instance_open_browser("one", "one-instance", |url| {
            opened = Some(url.to_owned());
            Ok(())
        })
        .unwrap();

    assert_eq!(opened.as_deref(), Some("http://localhost:8081"));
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
fn locked_override_preflights_entire_project_without_partial_start() {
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
    assert!(backend.starts.lock().unwrap().is_empty());
    let snapshot = state.projects_list().unwrap();
    assert_eq!(snapshot.running_count, 0);
    assert!(
        snapshot
            .projects
            .iter()
            .all(|project| project.status == ProjectStatus::Stopped)
    );
}

#[test]
fn vault_environment_controls_apply_only_to_next_launch_and_lock_preserves_running_worker() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "environment",
            vec![instance(
                "server",
                BTreeMap::from([("SYNTHETIC".into(), "old-marker".into())]),
            )],
        )],
        backend.clone(),
    );

    let project_id = "environment";
    let instance_id = "server";
    let secret_marker = "next-marker";
    assert!(state.vault_get_state().unwrap().configured);
    assert!(!state.vault_get_state().unwrap().unlocked);
    assert!(
        state
            .instance_environment_list(project_id, instance_id)
            .is_err()
    );
    assert_eq!(
        state
            .vault_unlock("wrong synthetic passphrase".into())
            .unwrap_err()
            .code,
        "vault_authentication_failed"
    );
    assert!(!state.vault_get_state().unwrap().unlocked);

    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    assert!(state.vault_get_state().unwrap().unlocked);
    let names = state
        .instance_environment_list(project_id, instance_id)
        .unwrap();
    assert!(names.contains(&"SYNTHETIC".to_owned()));
    let revealed = state
        .instance_environment_reveal(project_id, instance_id, "SYNTHETIC")
        .unwrap();
    assert!(revealed == "old-marker");

    state.project_run(project_id).unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 1);
    state
        .instance_environment_save(
            project_id,
            instance_id,
            &[EnvironmentChange::Set {
                key: "SYNTHETIC".into(),
                value: secret_marker.into(),
            }],
        )
        .unwrap();
    assert_eq!(backend.starts.lock().unwrap().len(), 1);
    assert!(backend.stops.lock().unwrap().is_empty());
    state.vault_lock().unwrap();
    assert!(!state.vault_get_state().unwrap().unlocked);
    assert_eq!(state.projects_list().unwrap().running_count, 1);

    state.project_stop(project_id).unwrap();
    assert_eq!(
        state.project_run(project_id).unwrap_err().code,
        "vault_locked"
    );
    assert_eq!(backend.starts.lock().unwrap().len(), 1);
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    state.project_run(project_id).unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 2);
    assert_eq!(
        *backend.started_with_expected_environment.lock().unwrap(),
        [true, true]
    );
    state.vault_lock().unwrap();
    state.project_stop(project_id).unwrap();
}

#[test]
fn default_launch_uses_existing_env_file_without_vault_and_leaves_file_unchanged() {
    let temp = TempDir::new();
    let working = temp.path().join("working");
    fs::create_dir(&working).unwrap();
    let env_file = working.join(".env");
    let contents = "FILE_ONLY=synthetic-file-value\n";
    fs::write(&env_file, contents).unwrap();

    let mut configured = instance("server", BTreeMap::new());
    configured.working_dir = PathBuf::from("working");
    let mut configured_project = project("file-env", vec![configured]);
    configured_project.root = temp.path().to_path_buf();
    let backend = Arc::new(FakeBackend::default());
    let store_path = temp.path().join("projects.json");
    seed(&store_path, &[configured_project]);
    let state = AppState::with_backend(store_path, temp.path().join("logs"), backend.clone());

    assert!(!state.vault_get_state().unwrap().unlocked);
    state.instance_start("file-env", "server").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 1);
    assert!(
        backend.started_environments.lock().unwrap()[0]
            .1
            .get("FILE_ONLY")
            .is_some_and(|value| value == "synthetic-file-value"),
        "Default launch must include values from the existing .env while vault is locked"
    );
    assert!(
        fs::read_to_string(env_file).unwrap() == contents,
        "launch must leave the existing .env unchanged"
    );
    state.project_stop("file-env").unwrap();
}

#[test]
fn alternate_profile_overrides_env_case_insensitively_and_keeps_file_only_keys() {
    let temp = TempDir::new();
    let working = temp.path().join("working");
    fs::create_dir(&working).unwrap();
    let env_file = working.join(".env");
    let contents = "MATCHING_KEY=file-value\nFILE_ONLY=synthetic-file-value\n";
    fs::write(&env_file, contents).unwrap();

    let mut configured = instance("server", BTreeMap::new());
    configured.working_dir = PathBuf::from("working");
    let mut configured_project = project("profile-env", vec![configured]);
    configured_project.root = temp.path().to_path_buf();
    let store_path = temp.path().join("projects.json");
    seed(&store_path, &[configured_project]);
    let backend = Arc::new(FakeBackend::default());
    let state = AppState::with_backend(store_path, temp.path().join("logs"), backend.clone());
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    state
        .environment_profile_create("profile-env", "server", "Staging")
        .unwrap();
    state
        .environment_profile_save(
            "profile-env",
            "server",
            "Staging",
            &[EnvironmentChange::Set {
                key: "matching_key".into(),
                value: "synthetic-profile-value".into(),
            }],
        )
        .unwrap();
    state
        .instance_environment_profile_select("profile-env", "server", Some("Staging"))
        .unwrap();
    state.instance_start("profile-env", "server").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 1);

    let started = backend.started_environments.lock().unwrap();
    let environment = &started[0].1;
    assert!(
        environment
            .get("MATCHING_KEY")
            .is_some_and(|value| value == "synthetic-profile-value")
            || environment
                .get("matching_key")
                .is_some_and(|value| value == "synthetic-profile-value"),
        "selected profile value must override a matching file key"
    );
    assert!(
        environment
            .get("FILE_ONLY")
            .is_some_and(|value| value == "synthetic-file-value"),
        "selected profile launch must retain keys present only in .env"
    );
    drop(started);
    assert!(
        fs::read_to_string(env_file).unwrap() == contents,
        "selected profile launch must leave the existing .env unchanged"
    );
    state.vault_lock().unwrap();
    state.project_stop("profile-env").unwrap();
}

#[test]
fn legacy_default_override_wins_over_matching_env_key_and_file_fills_missing_key() {
    let temp = TempDir::new();
    let working = temp.path().join("working");
    fs::create_dir(&working).unwrap();
    let env_file = working.join(".env");
    let contents = "MATCHING_KEY=file-value\nFILE_ONLY=synthetic-file-value\n";
    fs::write(&env_file, contents).unwrap();

    let mut configured = instance(
        "server",
        BTreeMap::from([("matching_key".into(), "synthetic-legacy-value".into())]),
    );
    configured.working_dir = PathBuf::from("working");
    let mut configured_project = project("legacy-env", vec![configured]);
    configured_project.root = temp.path().to_path_buf();
    let store_path = temp.path().join("projects.json");
    seed(&store_path, &[configured_project]);
    let backend = Arc::new(FakeBackend::default());
    let state = AppState::with_backend(store_path, temp.path().join("logs"), backend.clone());
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    state.instance_start("legacy-env", "server").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 1);

    let started = backend.started_environments.lock().unwrap();
    let environment = &started[0].1;
    assert!(
        environment
            .get("MATCHING_KEY")
            .is_some_and(|value| value == "synthetic-legacy-value")
            || environment
                .get("matching_key")
                .is_some_and(|value| value == "synthetic-legacy-value"),
        "legacy default override must remain effective over a matching file key"
    );
    assert!(
        environment
            .get("FILE_ONLY")
            .is_some_and(|value| value == "synthetic-file-value"),
        "legacy default launch must retain keys present only in .env"
    );
    drop(started);
    assert!(
        fs::read_to_string(env_file).unwrap() == contents,
        "legacy default launch must leave the existing .env unchanged"
    );
    state.vault_lock().unwrap();
    state.project_stop("legacy-env").unwrap();
}

#[test]
fn profile_selection_is_per_instance_persistent_and_applies_on_next_launch() {
    let temp = TempDir::new();
    let shared = temp.path().join("shared");
    let other = temp.path().join("other");
    fs::create_dir(&shared).unwrap();
    fs::create_dir(&other).unwrap();
    let env_file = shared.join(".env");
    let example_file = other.join(".env.example");
    fs::write(&env_file, "FILE_VALUE=keep\n").unwrap();
    fs::write(&example_file, "EXAMPLE_VALUE=keep\n").unwrap();

    let mut first = instance(
        "first",
        BTreeMap::from([("LEGACY".into(), "legacy-first".into())]),
    );
    first.working_dir = PathBuf::from("shared");
    let mut second = instance(
        "second",
        BTreeMap::from([("LEGACY".into(), "legacy-second".into())]),
    );
    second.working_dir = PathBuf::from("shared");
    let mut unchanged = instance(
        "unchanged",
        BTreeMap::from([("LEGACY".into(), "legacy-unchanged".into())]),
    );
    unchanged.working_dir = PathBuf::from("shared");
    let mut elsewhere = instance("elsewhere", BTreeMap::new());
    elsewhere.working_dir = PathBuf::from("other");
    let mut project = project("profiles", vec![first, second, unchanged, elsewhere]);
    project.root = temp.path().to_path_buf();
    let backend = Arc::new(FakeBackend::default());
    let store_path = temp.path().join("projects.json");
    seed(&store_path, &[project]);
    let state = AppState::with_backend(
        store_path.clone(),
        temp.path().join("logs"),
        backend.clone(),
    );
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    state
        .environment_profile_create("profiles", "first", "Alpha")
        .unwrap();
    state
        .environment_profile_create("profiles", "first", "Beta")
        .unwrap();
    state
        .environment_profile_save(
            "profiles",
            "first",
            "Alpha",
            &[EnvironmentChange::Set {
                key: "PROFILE_VALUE".into(),
                value: "alpha-initial".into(),
            }],
        )
        .unwrap();
    state
        .environment_profile_save(
            "profiles",
            "first",
            "Beta",
            &[EnvironmentChange::Set {
                key: "PROFILE_VALUE".into(),
                value: "beta-value".into(),
            }],
        )
        .unwrap();
    assert!(
        state
            .instance_environment_profile_select("profiles", "first", Some("Alpha"))
            .is_ok(),
        "valid same-folder profile selection must succeed"
    );
    state
        .instance_environment_profile_select("profiles", "second", Some("Beta"))
        .unwrap();
    state
        .instance_environment_profile_select("profiles", "unchanged", None)
        .unwrap();
    assert!(
        state
            .instance_environment_profile_select("profiles", "elsewhere", Some("Alpha"))
            .is_err(),
        "profile from another working folder must be rejected"
    );
    assert!(
        state
            .instance_environment_profile_select("profiles", "first", Some("Ghost"))
            .is_err(),
        "unknown profile must be rejected"
    );
    assert!(
        state
            .instance_environment_profile("profiles", "first")
            .unwrap()
            .as_deref()
            == Some("Alpha"),
        "selection must be readable"
    );

    state.instance_start("profiles", "first").unwrap();
    state.instance_start("profiles", "second").unwrap();
    state.instance_start("profiles", "unchanged").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 3);
    let started = backend.started_environments.lock().unwrap();
    let has_env = |id: &str, key: &str, value: &str| {
        started
            .iter()
            .find(|(started_id, _)| started_id == id)
            .is_some_and(|(_, env)| env.get(key).is_some_and(|actual| actual == value))
    };
    let lacks_env = |id: &str, key: &str| {
        started
            .iter()
            .find(|(started_id, _)| started_id == id)
            .is_some_and(|(_, env)| !env.contains_key(key))
    };
    assert!(
        has_env("first", "PROFILE_VALUE", "alpha-initial") && lacks_env("first", "LEGACY"),
        "selected profile replaces legacy overrides"
    );
    assert!(
        has_env("second", "PROFILE_VALUE", "beta-value") && lacks_env("second", "LEGACY"),
        "same-folder instances can launch concurrently with different profiles"
    );
    assert!(
        has_env("unchanged", "LEGACY", "legacy-unchanged")
            && lacks_env("unchanged", "PROFILE_VALUE"),
        "None selection preserves legacy overrides"
    );
    drop(started);

    state
        .environment_profile_save(
            "profiles",
            "first",
            "Alpha",
            &[EnvironmentChange::Set {
                key: "PROFILE_VALUE".into(),
                value: "alpha-next-launch".into(),
            }],
        )
        .unwrap();
    assert!(
        backend.started_environments.lock().unwrap()[0]
            .1
            .get("PROFILE_VALUE")
            .is_some_and(|value| value == "alpha-initial"),
        "running process retains its launch environment"
    );
    state.instance_restart("profiles", "first").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 4);
    wait_until(|| backend.stops.lock().unwrap().len() == 1);
    assert!(
        backend.active.lock().unwrap().contains_key("first")
            && backend.active.lock().unwrap().contains_key("second")
            && backend.active.lock().unwrap().contains_key("unchanged"),
        "explicit restart replaces only the selected instance and keeps peers running"
    );
    assert_eq!(
        backend.starts.lock().unwrap().len(),
        4,
        "explicit restart starts exactly one replacement"
    );
    assert!(
        backend
            .started_environments
            .lock()
            .unwrap()
            .iter()
            .any(|(id, env)| {
                id == "first"
                    && env
                        .get("PROFILE_VALUE")
                        .is_some_and(|value| value == "alpha-next-launch")
            }),
        "edited profile applies on next launch"
    );
    backend.fail_stops.lock().unwrap().insert("first".into());
    assert!(
        state.instance_restart("profiles", "first").is_err(),
        "failed stop must fail explicit restart"
    );
    assert_eq!(
        backend.starts.lock().unwrap().len(),
        4,
        "failed stop must not start a replacement"
    );
    assert!(
        backend.active.lock().unwrap().contains_key("first"),
        "failed stop must leave the current process active"
    );
    backend.fail_stops.lock().unwrap().remove("first");
    state.project_stop("profiles").unwrap();

    drop(state);
    let reopened = AppState::with_backend(
        store_path.clone(),
        temp.path().join("logs-reopened"),
        backend.clone(),
    );
    assert!(
        reopened
            .instance_environment_profile("profiles", "first")
            .unwrap()
            .as_deref()
            == Some("Default"),
        "reopening the controller resets the selected profile to Default"
    );
    assert_eq!(
        reopened
            .instance_environment_profile("profiles", "second")
            .unwrap()
            .as_deref(),
        Some("Default"),
        "profile selection resets independently for every instance"
    );
    let stored = fs::read_to_string(&store_path).unwrap();
    assert!(
        !stored.contains("alpha-next-launch") && !stored.contains("beta-value"),
        "named profile values remain encrypted in persisted storage"
    );
    reopened
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    assert_eq!(
        reopened
            .environment_profile_names("profiles", "first")
            .unwrap(),
        vec!["Default".to_owned(), "Alpha".to_owned(), "Beta".to_owned()],
        "named profiles remain available after reopening"
    );
    reopened.instance_start("profiles", "first").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 5);
    {
        let started = backend.started_environments.lock().unwrap();
        let default = &started[4].1;
        assert!(
            default
                .get("FILE_VALUE")
                .is_some_and(|value| value == "keep")
                && !default.contains_key("PROFILE_VALUE"),
            "reopened Default launch uses the actual .env and not the previous alternate profile"
        );
    }
    reopened
        .instance_environment_profile_select("profiles", "second", Some("Beta"))
        .unwrap();
    reopened.instance_start("profiles", "second").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 6);
    assert!(
        backend.started_environments.lock().unwrap()[5]
            .1
            .get("PROFILE_VALUE")
            .is_some_and(|value| value == "beta-value"),
        "a named profile remains selectable for one instance without changing another"
    );
    reopened.project_stop("profiles").unwrap();
    assert_eq!(
        fs::read_to_string(env_file).unwrap(),
        "FILE_VALUE=keep\n",
        "selection must not rewrite .env"
    );
    assert_eq!(
        fs::read_to_string(example_file).unwrap(),
        "EXAMPLE_VALUE=keep\n",
        "selection must not rewrite .env.example"
    );
}

#[test]
fn restart_preflights_locked_profile_before_stopping_but_empty_selection_runs_locked() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "restart-profile",
            vec![
                instance("selected", BTreeMap::new()),
                instance(
                    "empty",
                    BTreeMap::from([("LEGACY".into(), "synthetic-legacy-value".into())]),
                ),
            ],
        )],
        backend.clone(),
    );
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    state
        .environment_profile_create("restart-profile", "selected", "Protected")
        .unwrap();
    state
        .environment_profile_save(
            "restart-profile",
            "selected",
            "Protected",
            &[EnvironmentChange::Set {
                key: "PROFILE_VALUE".into(),
                value: "synthetic-protected-value".into(),
            }],
        )
        .unwrap();
    state
        .instance_environment_profile_select("restart-profile", "selected", Some("Protected"))
        .unwrap();
    state
        .environment_profile_create("restart-profile", "empty", "Empty")
        .unwrap();
    state
        .instance_environment_profile_select("restart-profile", "empty", Some("Empty"))
        .unwrap();
    state.instance_start("restart-profile", "selected").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 1);
    state.vault_lock().unwrap();

    assert_eq!(
        state
            .instance_restart("restart-profile", "selected")
            .unwrap_err()
            .code,
        "vault_locked"
    );
    assert!(
        backend.stops.lock().unwrap().is_empty(),
        "failed restart preflight must not stop the active process"
    );
    assert!(
        backend.active.lock().unwrap().contains_key("selected"),
        "failed restart preflight must preserve the active process"
    );
    assert!(
        state
            .instance_environment_profile("restart-profile", "empty")
            .unwrap()
            .as_deref()
            == Some("Empty"),
        "empty instance must explicitly select its empty profile"
    );
    state.instance_start("restart-profile", "empty").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 2);
    assert!(
        backend.active.lock().unwrap().contains_key("empty"),
        "instance with no saved values can launch while vault is locked"
    );
    assert!(
        backend
            .started_environments
            .lock()
            .unwrap()
            .iter()
            .find(|(id, _)| id == "empty")
            .is_some_and(|(_, environment)| !environment.contains_key("LEGACY")),
        "selected empty profile must replace legacy overrides while locked"
    );
    state.project_stop("restart-profile").unwrap();
}

#[test]
fn locked_vault_instance_append_preserves_existing_encrypted_record() {
    let temp = TempDir::new();
    let path = temp.path().join("projects.json");
    seed(
        &path,
        &[project(
            "locked-append",
            vec![instance(
                "saved",
                BTreeMap::from([("SYNTHETIC".into(), "old-marker".into())]),
            )],
        )],
    );
    let before: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let ciphertext = before["projects"][0]["environments"]["saved"]["ciphertext"].clone();
    let state = AppState::with_backend(
        path.clone(),
        temp.path().join("logs"),
        Arc::new(FakeBackend::default()),
    );
    assert!(!state.vault_get_state().unwrap().unlocked);
    let draft = InstanceDraft {
        name: "added".into(),
        working_dir: PathBuf::from("."),
        executable: "node".into(),
        args: vec!["server.js".into()],
        stack: DraftStack::Node,
        selected: true,
        edited_command: None,
    };
    state.project_instance_add("locked-append", &draft).unwrap();

    let after: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        after["projects"][0]["environments"]["saved"]["ciphertext"],
        ciphertext
    );
    assert!(
        state
            .vault_unlock("synthetic test passphrase".into())
            .is_ok()
    );
    assert_eq!(
        state
            .instance_environment_reveal("locked-append", "saved", "SYNTHETIC")
            .unwrap(),
        "old-marker"
    );
}

#[test]
fn live_worker_addition_starts_and_stops_child_without_touching_running_sibling() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "live-add",
            vec![instance("sibling", BTreeMap::new())],
        )],
        backend.clone(),
    );
    state.project_run("live-add").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("sibling"));
    let added = state
        .project_instance_add(
            "live-add",
            &InstanceDraft {
                name: "child".into(),
                working_dir: PathBuf::from("."),
                executable: "synthetic-test-command".into(),
                args: Vec::new(),
                stack: DraftStack::Node,
                selected: true,
                edited_command: None,
            },
        )
        .unwrap();
    assert_eq!(
        format!(
            "{:?}",
            state
                .project_detail("live-add")
                .unwrap()
                .instances
                .iter()
                .find(|row| row.id == added.as_str())
                .unwrap()
                .state
        ),
        "Idle"
    );
    state.instance_start("live-add", added.as_str()).unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key(added.as_str()));
    state.instance_stop("live-add", added.as_str()).unwrap();
    wait_until(|| !backend.active.lock().unwrap().contains_key(added.as_str()));
    assert!(backend.active.lock().unwrap().contains_key("sibling"));
    assert_eq!(*backend.stops.lock().unwrap(), [added.as_str().to_owned()]);
    state.project_stop("live-add").unwrap();
}

#[test]
fn project_run_preflights_later_corrupt_override_before_starting_plain_peer() {
    let temp = TempDir::new();
    let path = temp.path().join("projects.json");
    let project = project(
        "corrupt",
        vec![
            instance("plain", BTreeMap::new()),
            instance(
                "encrypted",
                BTreeMap::from([("SYNTHETIC".into(), "not-a-real-secret".into())]),
            ),
        ],
    );
    seed(&path, &[project]);
    corrupt_environment_ciphertext(&path, "corrupt", "encrypted");
    let backend = Arc::new(FakeBackend::default());
    let state = AppState::with_backend(path, temp.path().join("logs"), backend.clone());
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();

    let error = state.project_run("corrupt").unwrap_err();

    assert_ne!(error.code, "vault_locked");
    assert!(backend.starts.lock().unwrap().is_empty());
    assert_eq!(state.projects_list().unwrap().running_count, 0);
}

#[test]
fn corrupted_saved_override_settings_update_reports_preflight_failure_without_stopping_run() {
    let temp = TempDir::new();
    let path = temp.path().join("projects.json");
    let original = instance(
        "target",
        BTreeMap::from([("SYNTHETIC".into(), "not-a-real-secret".into())]),
    );
    seed(&path, &[project("corrupt-running", vec![original.clone()])]);
    let backend = Arc::new(FakeBackend::default());
    let state = AppState::with_backend(path.clone(), temp.path().join("logs"), backend.clone());
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    state.project_run("corrupt-running").unwrap();
    wait_until(|| backend.starts.lock().unwrap().len() == 1);
    state.vault_lock().unwrap();
    corrupt_environment_ciphertext(&path, "corrupt-running", "target");

    let result = state
        .instance_settings_save(
            "corrupt-running",
            "target",
            InstanceSettings {
                command: SettingsCommand {
                    executable: PathBuf::from("changed-synthetic-command"),
                    args: Vec::new(),
                },
                working_directory: PathBuf::from("."),
                flags: Vec::new(),
                manual_url: None,
            },
        )
        .unwrap();

    assert!(matches!(
        result,
        InstanceSettingsSaveResult::SavedButRuntimeError { ref stage, .. }
            if stage == "preflight"
    ));
    assert_eq!(backend.starts.lock().unwrap().len(), 1);
    assert!(backend.stops.lock().unwrap().is_empty());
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
fn shutdown_if_idle_closes_when_workers_exist_but_no_runs_are_active() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project(
            "one",
            vec![instance("one-instance", BTreeMap::new())],
        )],
        backend.clone(),
    );

    assert!(state.shutdown_if_idle().unwrap());
    assert!(backend.stops.lock().unwrap().is_empty());
    assert_eq!(
        state.project_run("one").unwrap_err().code,
        "shutdown_failed"
    );
}

#[test]
fn shutdown_if_idle_refuses_running_jobs_without_changing_state_then_confirmed_shutdown_stops_all()
{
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

    assert!(!state.shutdown_if_idle().unwrap());
    assert!(backend.stops.lock().unwrap().is_empty());
    assert_eq!(state.projects_list().unwrap().running_count, 2);
    state.project_stop("one").unwrap();
    state.project_run("one").unwrap();
    assert_eq!(state.projects_list().unwrap().running_count, 2);

    state.shutdown().unwrap();

    let mut stopped = backend.stops.lock().unwrap().clone();
    stopped.sort();
    assert_eq!(stopped, ["one-instance", "one-instance", "two-instance"]);
    assert_eq!(state.projects_list().unwrap().running_count, 0);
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
fn desktop_log_basename_uses_safe_display_names_and_a_utc_timestamp() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let mut api = instance("first", BTreeMap::new());
    api.name = "Preview API".into();
    let mut saved = project("saved", vec![api]);
    saved.name = r#"../München \ Orbit:<>|?*""#.into();
    let state = app(&temp, &[saved], backend.clone());

    state.instance_start("saved", "first").unwrap();
    send_line(&backend, "first", "synthetic preview output");
    state.instance_stop("saved", "first").unwrap();
    let path = state.instance_log_path("saved", "first").unwrap().unwrap();
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains("synthetic preview output")
    );
    assert!(
        path.canonicalize()
            .unwrap()
            .starts_with(temp.path().join("logs").canonicalize().unwrap()),
        "the generated path must stay under the log directory"
    );

    let basename = path.file_stem().unwrap().to_str().unwrap();
    assert_eq!(path.extension().unwrap(), "log");
    assert!(!basename.contains(['/', '\\', ':', '<', '>', '|', '?', '*', '"']));
    assert!(
        basename.contains("München") && basename.contains("Orbit"),
        "{basename:?} should preserve readable project display words, including Unicode"
    );
    assert!(
        basename.contains("Preview") && basename.contains("API"),
        "{basename:?} should identify the instance by display name"
    );
    assert!(
        basename.as_bytes().windows(19).any(|part| {
            part[..8].iter().all(u8::is_ascii_digit)
                && part[8] == b'T'
                && part[9..18].iter().all(u8::is_ascii_digit)
                && part[18] == b'Z'
        }),
        "{basename:?} should include a filesystem-safe UTC timestamp"
    );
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

fn expo_instance(id: &str, manual_url: Option<&str>) -> Instance {
    let mut instance = instance(id, BTreeMap::new());
    instance.stack = DetectedStack::Expo;
    instance.manual_url = manual_url.map(str::to_owned);
    instance
}

#[test]
fn expo_snapshot_prefers_valid_manual_url_and_includes_compact_qr() {
    let temp = TempDir::new();
    let state = app(
        &temp,
        &[project(
            "expo",
            vec![expo_instance("app", Some("exp://192.168.1.20:8081"))],
        )],
        Arc::default(),
    );

    let detail = state.project_detail("expo").unwrap();
    let row = &detail.instances[0];

    assert_eq!(row.expo_url.as_deref(), Some("exp://192.168.1.20:8081"));
    let qr = row.expo_qr.as_ref().expect("valid Expo URL has QR");
    assert!(qr.size > 0);
    assert_eq!(qr.modules.len(), qr.size * qr.size);
    assert!(!row.can_open_browser);
}

#[test]
fn expo_snapshot_rejects_malformed_manual_and_non_expo_urls() {
    for url in [
        "http://localhost:8081",
        "exp://",
        "exp://user:pass@host",
        "exp://host:bad",
        "exp://host/path with-space",
    ] {
        let temp = TempDir::new();
        let state = app(
            &temp,
            &[project("expo", vec![expo_instance("app", Some(url))])],
            Arc::default(),
        );
        let row = &state.project_detail("expo").unwrap().instances[0];
        assert_eq!(row.expo_url, None, "accepted invalid URL {url}");
        assert_eq!(row.expo_qr, None, "generated QR for invalid URL {url}");
    }

    let temp = TempDir::new();
    let mut ordinary = instance("app", BTreeMap::new());
    ordinary.manual_url = Some("exp://192.168.1.20:8081".into());
    let state = app(&temp, &[project("node", vec![ordinary])], Arc::default());
    let row = &state.project_detail("node").unwrap().instances[0];
    assert_eq!(row.expo_url, None);
    assert_eq!(row.expo_qr, None);
}

#[test]
fn expo_detected_url_and_qr_are_run_scoped_and_change_with_address() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project("expo", vec![expo_instance("app", None)])],
        backend.clone(),
    );
    state.instance_start("expo", "app").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("app"));
    send_line(&backend, "app", "Metro waiting on exp://192.168.1.20:8081");
    wait_until(|| {
        state.project_detail("expo").unwrap().instances[0]
            .expo_url
            .as_deref()
            == Some("exp://192.168.1.20:8081")
    });
    let first = state.project_detail("expo").unwrap().instances[0]
        .expo_qr
        .clone()
        .expect("detected Expo URL has QR");
    assert_eq!(first.size, first.modules.len().isqrt());

    state.instance_stop("expo", "app").unwrap();
    wait_until(|| backend.active.lock().unwrap().is_empty());
    assert_eq!(
        state.project_detail("expo").unwrap().instances[0].expo_url,
        None
    );

    state.instance_start("expo", "app").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("app"));
    send_line(&backend, "app", "Metro waiting on exp://192.168.1.21:8081");
    wait_until(|| {
        state.project_detail("expo").unwrap().instances[0]
            .expo_url
            .as_deref()
            == Some("exp://192.168.1.21:8081")
    });
    let detail = state.project_detail("expo").unwrap();
    let second = detail.instances[0]
        .expo_qr
        .as_ref()
        .expect("new detected Expo URL has QR");
    assert_ne!(first.modules, second.modules);
}

#[test]
fn expo_detected_url_and_qr_clear_after_natural_exit() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project("expo", vec![expo_instance("app", None)])],
        backend.clone(),
    );
    state.instance_start("expo", "app").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("app"));
    send_line(&backend, "app", "Metro waiting on exp://192.168.1.20:8081");
    wait_until(|| {
        state.project_detail("expo").unwrap().instances[0]
            .expo_url
            .as_deref()
            == Some("exp://192.168.1.20:8081")
    });
    assert!(
        state.project_detail("expo").unwrap().instances[0]
            .expo_qr
            .is_some()
    );

    let sender = backend.active.lock().unwrap().remove("app").unwrap();
    sender
        .send(ProcessEvent::Exited {
            instance_id: InstanceId::new("app".into()).unwrap(),
            exit: ProcessExit {
                code: 1,
                forced: false,
                cause: ProcessExitCause::Unrequested,
            },
        })
        .unwrap();
    drop(sender);
    wait_until(|| {
        let detail = state.project_detail("expo").unwrap();
        detail.instances[0].expo_url.is_none() && detail.instances[0].expo_qr.is_none()
    });
}

#[test]
fn expo_detected_url_and_qr_clear_when_running_instance_is_replaced() {
    let temp = TempDir::new();
    let backend = Arc::new(FakeBackend::default());
    let state = app(
        &temp,
        &[project("expo", vec![expo_instance("app", None)])],
        backend.clone(),
    );
    state.instance_start("expo", "app").unwrap();
    wait_until(|| backend.active.lock().unwrap().contains_key("app"));
    send_line(&backend, "app", "Metro waiting on exp://192.168.1.20:8081");
    wait_until(|| {
        state.project_detail("expo").unwrap().instances[0]
            .expo_url
            .as_deref()
            == Some("exp://192.168.1.20:8081")
    });
    assert!(
        state.project_detail("expo").unwrap().instances[0]
            .expo_qr
            .is_some()
    );

    let result = state
        .instance_settings_save(
            "expo",
            "app",
            InstanceSettings {
                command: SettingsCommand {
                    executable: PathBuf::from("replacement-test-command"),
                    args: Vec::new(),
                },
                working_directory: PathBuf::from("."),
                flags: Vec::new(),
                manual_url: None,
            },
        )
        .unwrap();
    assert!(matches!(result, InstanceSettingsSaveResult::Restarted));
    wait_until(|| {
        let detail = state.project_detail("expo").unwrap();
        detail.instances[0].expo_url.is_none() && detail.instances[0].expo_qr.is_none()
    });
}
