use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use stackpad_core::{
    logstore::LogStore,
    model::{
        Command, DetectedStack, Instance, InstanceId, InstanceState, LogLine, OutputStream,
        ProcessExit, ProcessExitCause, ProcessMetrics, Project, ProjectId,
    },
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
    session::{Session, SessionEventData},
    store::ProjectStore,
};

struct FakeHandle {
    _instance_id: String,
    events: Arc<Mutex<Option<mpsc::Sender<ProcessEvent>>>>,
}
impl Drop for FakeHandle {
    fn drop(&mut self) {
        self.events.lock().unwrap().take();
    }
}
impl ProcessHandle for FakeHandle {}

type RunEvents = Arc<Mutex<Option<mpsc::Sender<ProcessEvent>>>>;
type RunRegistry = Mutex<BTreeMap<usize, (String, RunEvents)>>;

struct TemporaryLogDirectory(PathBuf);

impl TemporaryLogDirectory {
    fn new() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-session-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TemporaryLogDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temporary_logs() -> (TemporaryLogDirectory, LogStore) {
    let directory = TemporaryLogDirectory::new();
    let logs = LogStore::new(directory.0.clone());
    (directory, logs)
}

fn receive_log_lines(
    receiver: &mpsc::Receiver<stackpad_core::session::SessionEvent>,
    expected: usize,
) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut lines = Vec::new();
    while lines.len() < expected {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let event = receiver
            .recv_timeout(remaining)
            .expect("expected session log lines before timeout");
        if let SessionEventData::Log(line) = event.data {
            lines.push(line.line.text);
        }
    }
    lines
}

#[derive(Default)]
struct FakeBackend {
    events: RunRegistry,
    active: Mutex<BTreeSet<String>>,
    fail_start: Mutex<BTreeSet<String>>,
    fail_stop: Mutex<BTreeSet<String>>,
    stop_exit: Mutex<BTreeMap<String, ProcessExit>>,
}

impl ProcessBackend for FakeBackend {
    fn start(
        &self,
        instance: &Instance,
        events: mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        let id = instance.id.as_str().to_owned();
        if self.fail_start.lock().unwrap().remove(&id) {
            return Err(ProcessError::Launch(std::io::Error::other(
                "injected failure",
            )));
        }
        let events = Arc::new(Mutex::new(Some(events)));
        let handle: Box<dyn ProcessHandle> = Box::new(FakeHandle {
            _instance_id: id.clone(),
            events: events.clone(),
        });
        let token = (&*handle as *const dyn ProcessHandle) as *const () as usize;
        self.events
            .lock()
            .unwrap()
            .insert(token, (id.clone(), events));
        self.active.lock().unwrap().insert(id);
        Ok(handle)
    }

    fn stop(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError> {
        let token = (run as *const dyn ProcessHandle) as *const () as usize;
        let id = self
            .events
            .lock()
            .unwrap()
            .get(&token)
            .map(|(id, _)| id.clone());
        let Some(id) = id else {
            return Ok(());
        };
        if self.fail_stop.lock().unwrap().contains(&id) {
            return Err(ProcessError::Stop(std::io::Error::other(
                "injected stop failure",
            )));
        }
        let Some((_, events)) = self.events.lock().unwrap().remove(&token) else {
            return Ok(());
        };
        self.active.lock().unwrap().remove(&id);
        let sender = events.lock().unwrap().take();
        if let Some(sender) = sender {
            sender
                .send(ProcessEvent::Exited {
                    instance_id: InstanceId::new(id.clone()).unwrap(),
                    exit: self
                        .stop_exit
                        .lock()
                        .unwrap()
                        .remove(&id)
                        .unwrap_or(ProcessExit {
                            code: 0,
                            forced: false,
                            cause: ProcessExitCause::RequestedStop,
                        }),
                })
                .map_err(|_| ProcessError::RunEnded)?;
        }
        Ok(())
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        let runs = std::mem::take(&mut *self.events.lock().unwrap());
        let mut active = self.active.lock().unwrap();
        for (_, (id, events)) in runs {
            active.remove(&id);
            if let Some(sender) = events.lock().unwrap().take() {
                sender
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
        }
        Ok(())
    }

    fn sample_metrics(&self, _: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        Ok(ProcessMetrics {
            cpu_percent: Some(0.0),
            working_set_bytes: 1024,
        })
    }
}

fn session_project(id: &str) -> Project {
    Project {
        id: ProjectId::new("status-project".into()).unwrap(),
        name: "Status project".into(),
        root: PathBuf::from("fixtures/status-project"),
        instances: vec![instance(id, id, "5173")],
        last_run: None,
    }
}

fn session_for<'a>(
    project: Project,
    backend: &'a FakeBackend,
    events: mpsc::Sender<stackpad_core::session::SessionEvent>,
    logs: &'a LogStore,
    store: &'a mut ProjectStore,
) -> Session<'a> {
    Session::new(project, backend, logs, store, events)
}

impl FakeBackend {
    fn emit(&self, id: &str, event: ProcessEvent) {
        let terminal = matches!(event, ProcessEvent::Exited { .. });
        let sender = {
            let mut events = self.events.lock().unwrap();
            let token = events
                .iter()
                .find(|(_, (instance_id, _))| instance_id == id)
                .map(|(token, _)| *token)
                .expect("instance run was started");
            if terminal {
                events.remove(&token).unwrap().1
            } else {
                events.get(&token).unwrap().1.clone()
            }
        };
        let sender = if terminal {
            sender.lock().unwrap().take()
        } else {
            sender.lock().unwrap().as_ref().cloned()
        }
        .expect("run sender is active");
        sender
            .send(event)
            .expect("session still receives process events");
        if terminal {
            self.active.lock().unwrap().remove(id);
        }
    }
}

fn receive_status(
    receiver: &mpsc::Receiver<stackpad_core::session::SessionEvent>,
    instance_id: &InstanceId,
    state: InstanceState,
) -> stackpad_core::model::InstanceStatus {
    loop {
        let event = receiver
            .recv_timeout(Duration::from_secs(2))
            .expect("expected session status event before timeout");
        if event.instance_id == *instance_id
            && let SessionEventData::Status(status) = event.data
            && status.state() == state
        {
            return status;
        }
    }
}

fn receive_status_sequence(
    receiver: &mpsc::Receiver<stackpad_core::session::SessionEvent>,
    instance_id: &InstanceId,
    expected: &[InstanceState],
) {
    let mut states = Vec::new();
    while states.len() < expected.len() {
        let event = receiver
            .recv_timeout(Duration::from_secs(2))
            .expect("expected session status sequence before timeout");
        if event.instance_id == *instance_id
            && let SessionEventData::Status(status) = event.data
        {
            states.push(status.state());
        }
    }
    assert_eq!(states, expected);
}

fn instance(id: &str, name: &str, port: &str) -> Instance {
    Instance {
        id: InstanceId::new(id.into()).unwrap(),
        name: name.into(),
        working_dir: PathBuf::from(format!("fixtures/{name}")),
        stack: DetectedStack::Vite,
        command: Command {
            executable: PathBuf::from("npm"),
            args: vec!["run".into(), "dev".into()],
        },
        flags: vec!["--".into(), "--port".into(), port.into()],
        environment: BTreeMap::new(),
        manual_url: None,
    }
}

#[test]
fn concurrent_instances_keep_event_attribution_and_per_instance_order() {
    let project_id = ProjectId::new("web-project".into()).unwrap();
    let first = instance("frontend", "frontend", "5173");
    let second = instance("storybook", "storybook", "6006");
    let first_id = first.id.clone();
    let second_id = second.id.clone();
    let project = Project {
        id: project_id,
        name: "Web project".into(),
        root: PathBuf::from("fixtures/web-project"),
        instances: vec![first, second],
        last_run: None,
    };
    let backend = Arc::new(FakeBackend::default());
    let (_temp_logs, logs) = temporary_logs();
    let mut store = ProjectStore::open(PathBuf::from("projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = Session::new(project, backend.as_ref(), &logs, &mut store, sender);

    session.start(&first_id).unwrap();
    session.start(&second_id).unwrap();

    assert_eq!(
        backend.active.lock().unwrap().clone(),
        BTreeSet::from(["frontend".to_owned(), "storybook".to_owned()]),
        "both process runs remain active at once"
    );
    assert_eq!(
        session.status(&first_id).unwrap().state(),
        InstanceState::Running
    );
    assert_eq!(
        session.status(&second_id).unwrap().state(),
        InstanceState::Running
    );

    // Deliberately interleave the runs. Only each instance's own sequence is contractual.
    backend.emit(
        "frontend",
        ProcessEvent::Line {
            instance_id: first_id.clone(),
            line: LogLine {
                stream: OutputStream::Stdout,
                text: "> vite".into(),
            },
        },
    );
    backend.emit(
        "storybook",
        ProcessEvent::Line {
            instance_id: second_id.clone(),
            line: LogLine {
                stream: OutputStream::Stdout,
                text: "storybook dev server".into(),
            },
        },
    );
    backend.emit(
        "frontend",
        ProcessEvent::Line {
            instance_id: first_id.clone(),
            line: LogLine {
                stream: OutputStream::Stderr,
                text: "Local: http://localhost:5173/".into(),
            },
        },
    );
    drop(session);

    let received: Vec<_> = receiver.try_iter().collect();
    assert!(
        received
            .iter()
            .all(|event| { event.instance_id == first_id || event.instance_id == second_id }),
        "every delivered event identifies one of the started instances"
    );
    let mut logs_by_instance: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for event in &received {
        if let SessionEventData::Log(log) = &event.data {
            logs_by_instance
                .entry(event.instance_id.as_str().to_owned())
                .or_default()
                .push(log.line.text.clone());
        }
    }
    assert_eq!(
        logs_by_instance.get("frontend"),
        Some(&vec![
            "> vite".to_owned(),
            "Local: http://localhost:5173/".to_owned()
        ]),
        "frontend lines retain their per-instance order"
    );
    assert_eq!(
        logs_by_instance.get("storybook"),
        Some(&vec!["storybook dev server".to_owned()]),
        "storybook output remains attributed to storybook"
    );
}

#[test]
fn concurrent_log_events_classify_errors_per_instance() {
    let first = instance("error-instance", "error-instance", "5173");
    let second = instance("benign-instance", "benign-instance", "6006");
    let first_id = first.id.clone();
    let second_id = second.id.clone();
    let project = Project {
        id: ProjectId::new("classification-project".into()).unwrap(),
        name: "Classification project".into(),
        root: PathBuf::from("fixtures/classification-project"),
        instances: vec![first, second],
        last_run: None,
    };
    let backend = FakeBackend::default();
    let (_temp_logs, logs) = temporary_logs();
    let mut store = ProjectStore::open(PathBuf::from("projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = Session::new(project, &backend, &logs, &mut store, sender);
    session.start(&first_id).unwrap();
    session.start(&second_id).unwrap();

    let error_text = "ERROR: compiler failed";
    let benign_text = "Build complete";
    for (id, text) in [(&first_id, error_text), (&second_id, benign_text)] {
        backend.emit(
            id.as_str(),
            ProcessEvent::Line {
                instance_id: id.clone(),
                line: LogLine {
                    stream: OutputStream::Stderr,
                    text: text.into(),
                },
            },
        );
    }

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut received = BTreeMap::new();
    while received.len() < 2 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let event = receiver
            .recv_timeout(remaining)
            .expect("expected both session log events before timeout");
        if let SessionEventData::Log(log) = event.data {
            received.insert(
                event.instance_id.as_str().to_owned(),
                (log.line.text, log.error_looking),
            );
        }
    }

    assert_eq!(
        received.get(first_id.as_str()),
        Some(&(error_text.to_owned(), true))
    );
    assert_eq!(
        received.get(second_id.as_str()),
        Some(&(benign_text.to_owned(), false))
    );
    assert_eq!(
        session.status(&first_id).unwrap().state(),
        InstanceState::Running
    );
    assert_eq!(
        session.status(&second_id).unwrap().state(),
        InstanceState::Running
    );
}

#[test]
fn asynchronous_exit_updates_only_its_instance_status() {
    let first = instance("frontend", "frontend", "5173");
    let second = instance("storybook", "storybook", "6006");
    let first_id = first.id.clone();
    let second_id = second.id.clone();
    let project = Project {
        id: ProjectId::new("web-project".into()).unwrap(),
        name: "Web project".into(),
        root: PathBuf::from("fixtures/web-project"),
        instances: vec![first, second],
        last_run: None,
    };
    let backend = Arc::new(FakeBackend::default());
    let (_temp_logs, logs) = temporary_logs();
    let mut store = ProjectStore::open(PathBuf::from("projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = Session::new(project, backend.as_ref(), &logs, &mut store, sender);
    session.start(&first_id).unwrap();
    session.start(&second_id).unwrap();

    backend.emit(
        "frontend",
        ProcessEvent::Exited {
            instance_id: first_id.clone(),
            exit: ProcessExit {
                code: 23,
                forced: true,
                cause: ProcessExitCause::Unrequested,
            },
        },
    );
    let event_status = receive_status(&receiver, &first_id, InstanceState::Failed);
    assert_eq!(event_status.exit().unwrap().code, 23);
    assert!(event_status.exit().unwrap().forced);
    assert_eq!(
        event_status.exit().unwrap().cause,
        ProcessExitCause::Unrequested
    );
    assert_eq!(
        session.status(&first_id).unwrap().state(),
        InstanceState::Failed
    );
    assert_eq!(session.status(&first_id).unwrap().exit().unwrap().code, 23);
    assert_eq!(
        session.status(&second_id).unwrap().state(),
        InstanceState::Running,
        "peer remains running after frontend exits"
    );
}

#[test]
fn launch_failure_fails_only_that_instance_without_exit_details() {
    let first = instance("frontend", "frontend", "5173");
    let second = instance("storybook", "storybook", "6006");
    let first_id = first.id.clone();
    let second_id = second.id.clone();
    let project = Project {
        id: ProjectId::new("web-project".into()).unwrap(),
        name: "Web project".into(),
        root: PathBuf::from("fixtures/web-project"),
        instances: vec![first, second],
        last_run: None,
    };
    let backend = Arc::new(FakeBackend::default());
    backend.fail_start.lock().unwrap().insert("frontend".into());
    let (_temp_logs, logs) = temporary_logs();
    let mut store = ProjectStore::open(PathBuf::from("projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = Session::new(project, backend.as_ref(), &logs, &mut store, sender);

    assert!(session.start(&first_id).is_err());
    assert_eq!(
        session.status(&first_id).unwrap().state(),
        InstanceState::Failed
    );
    assert!(session.status(&first_id).unwrap().exit().is_none());
    session.start(&second_id).unwrap();
    assert_eq!(
        session.status(&second_id).unwrap().state(),
        InstanceState::Running
    );
    receive_status_sequence(
        &receiver,
        &first_id,
        &[InstanceState::Starting, InstanceState::Failed],
    );
    assert_eq!(
        *backend.active.lock().unwrap(),
        BTreeSet::from(["storybook".to_owned()])
    );
    drop(session);
    let events: Vec<_> = receiver.try_iter().collect();
    assert!(
        events
            .iter()
            .all(|event| event.instance_id == first_id || event.instance_id == second_id),
        "failure and peer events retain their instance IDs"
    );
}

#[test]
fn run_all_continues_after_launch_failure_and_keeps_peer_running() {
    let first = instance("frontend", "frontend", "5173");
    let second = instance("storybook", "storybook", "6006");
    let first_id = first.id.clone();
    let second_id = second.id.clone();
    let project = Project {
        id: ProjectId::new("web-project".into()).unwrap(),
        name: "Web project".into(),
        root: PathBuf::from("fixtures/web-project"),
        instances: vec![first, second],
        last_run: None,
    };
    let backend = FakeBackend::default();
    backend.fail_start.lock().unwrap().insert("frontend".into());
    let (_temp_logs, logs) = temporary_logs();
    let mut store = ProjectStore::open(PathBuf::from("projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = Session::new(project, &backend, &logs, &mut store, sender);

    assert!(session.run_all().is_err());
    assert_eq!(
        session.status(&first_id).unwrap().state(),
        InstanceState::Failed
    );
    assert!(session.status(&first_id).unwrap().exit().is_none());
    assert_eq!(
        session.status(&second_id).unwrap().state(),
        InstanceState::Running
    );
    assert_eq!(
        *backend.active.lock().unwrap(),
        BTreeSet::from(["storybook".to_owned()])
    );
    receive_status_sequence(
        &receiver,
        &first_id,
        &[InstanceState::Starting, InstanceState::Failed],
    );
    receive_status_sequence(
        &receiver,
        &second_id,
        &[InstanceState::Starting, InstanceState::Running],
    );
}

#[test]
fn run_all_skips_running_instance_and_starts_idle_peer() {
    let first = instance("frontend", "frontend", "5173");
    let second = instance("storybook", "storybook", "6006");
    let first_id = first.id.clone();
    let second_id = second.id.clone();
    let project = Project {
        id: ProjectId::new("web-project".into()).unwrap(),
        name: "Web project".into(),
        root: PathBuf::from("fixtures/web-project"),
        instances: vec![first, second],
        last_run: None,
    };
    let backend = FakeBackend::default();
    let (_temp_logs, logs) = temporary_logs();
    let mut store = ProjectStore::open(PathBuf::from("projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = Session::new(project, &backend, &logs, &mut store, sender);

    session.start(&first_id).unwrap();
    receive_status_sequence(
        &receiver,
        &first_id,
        &[InstanceState::Starting, InstanceState::Running],
    );

    session.run_all().unwrap();

    assert_eq!(
        session.status(&first_id).unwrap().state(),
        InstanceState::Running
    );
    assert_eq!(
        session.status(&second_id).unwrap().state(),
        InstanceState::Running
    );
    let events: Vec<_> = receiver.try_iter().collect();
    assert!(
        events.iter().all(|event| {
            event.instance_id != first_id || !matches!(event.data, SessionEventData::Status(_))
        }),
        "running instance emits no duplicate status"
    );
    let peer_statuses: Vec<_> = events
        .iter()
        .filter(|event| event.instance_id == second_id)
        .filter_map(|event| match &event.data {
            SessionEventData::Status(status) => Some(status.state()),
            _ => None,
        })
        .collect();
    assert_eq!(
        peer_statuses,
        [InstanceState::Starting, InstanceState::Running]
    );
}

#[test]
fn run_all_child_exit_only_fails_its_instance() {
    let first = instance("frontend", "frontend", "5173");
    let second = instance("storybook", "storybook", "6006");
    let first_id = first.id.clone();
    let second_id = second.id.clone();
    let project = Project {
        id: ProjectId::new("web-project".into()).unwrap(),
        name: "Web project".into(),
        root: PathBuf::from("fixtures/web-project"),
        instances: vec![first, second],
        last_run: None,
    };
    let backend = FakeBackend::default();
    let (_temp_logs, logs) = temporary_logs();
    let mut store = ProjectStore::open(PathBuf::from("projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = Session::new(project, &backend, &logs, &mut store, sender);

    session.run_all().unwrap();
    receive_status_sequence(
        &receiver,
        &first_id,
        &[InstanceState::Starting, InstanceState::Running],
    );
    receive_status_sequence(
        &receiver,
        &second_id,
        &[InstanceState::Starting, InstanceState::Running],
    );
    backend.emit(
        "frontend",
        ProcessEvent::Exited {
            instance_id: first_id.clone(),
            exit: ProcessExit {
                code: 23,
                forced: true,
                cause: ProcessExitCause::Unrequested,
            },
        },
    );

    let failed_event = receive_status(&receiver, &first_id, InstanceState::Failed);
    assert_eq!(failed_event.exit().unwrap().code, 23);
    assert_eq!(
        failed_event.exit().unwrap().cause,
        ProcessExitCause::Unrequested
    );
    assert_eq!(
        session.status(&first_id).unwrap().state(),
        InstanceState::Failed
    );
    assert_eq!(session.status(&first_id).unwrap().exit().unwrap().code, 23);
    assert_eq!(
        session.status(&second_id).unwrap().state(),
        InstanceState::Running
    );
    assert!(session.status(&second_id).unwrap().exit().is_none());
    assert_eq!(
        *backend.active.lock().unwrap(),
        BTreeSet::from(["storybook".to_owned()])
    );
}

#[test]
fn drop_finishes_after_stop_error_releases_sender_with_handle() {
    let backend = Arc::new(FakeBackend::default());
    backend.fail_stop.lock().unwrap().insert("frontend".into());
    let project = Project {
        id: ProjectId::new("drop-project".into()).unwrap(),
        name: "Drop project".into(),
        root: PathBuf::from("fixtures/drop-project"),
        instances: vec![instance("frontend", "frontend", "5173")],
        last_run: None,
    };
    let (done_tx, done_rx) = mpsc::channel();
    let worker_backend = backend.clone();
    std::thread::spawn(move || {
        let (_temp_logs, logs) = temporary_logs();
        let mut store = ProjectStore::open(PathBuf::from("projects.json"));
        let (events, _receiver) = mpsc::channel();
        let mut session = Session::new(project, worker_backend.as_ref(), &logs, &mut store, events);
        let id = InstanceId::new("frontend".into()).unwrap();
        session.start(&id).unwrap();
        drop(session);
        done_tx.send(()).unwrap();
    });

    done_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("session drop must complete after failed stop releases the run sender");
}

#[test]
fn natural_exits_map_to_terminal_states_and_restarts_clear_old_details() {
    for (code, expected) in [(0, InstanceState::Exited), (23, InstanceState::Failed)] {
        let backend = FakeBackend::default();
        let id = InstanceId::new("server".into()).unwrap();
        let (_temp_logs, logs) = temporary_logs();
        let mut store = ProjectStore::open(PathBuf::from("projects.json"));
        let (sender, receiver) = mpsc::channel();
        let mut session = session_for(
            session_project("server"),
            &backend,
            sender,
            &logs,
            &mut store,
        );
        session.start(&id).unwrap();
        receive_status_sequence(
            &receiver,
            &id,
            &[InstanceState::Starting, InstanceState::Running],
        );
        backend.emit(
            "server",
            ProcessEvent::Exited {
                instance_id: id.clone(),
                exit: ProcessExit {
                    code,
                    forced: code != 0,
                    cause: ProcessExitCause::Unrequested,
                },
            },
        );
        receive_status_sequence(&receiver, &id, &[expected]);
        let status = session.status(&id).unwrap();
        assert_eq!(status.exit().unwrap().code, code);
        assert_eq!(status.exit().unwrap().cause, ProcessExitCause::Unrequested);
        assert_eq!(session.status(&id).unwrap().state(), expected);
        session.start(&id).unwrap();
        receive_status_sequence(
            &receiver,
            &id,
            &[InstanceState::Starting, InstanceState::Running],
        );
        assert_eq!(session.status(&id).unwrap().state(), InstanceState::Running);
        assert!(session.status(&id).unwrap().exit().is_none());
    }
}

#[test]
fn requested_nonzero_forced_exit_is_stopped_and_retains_exit_details() {
    let backend = FakeBackend::default();
    backend.stop_exit.lock().unwrap().insert(
        "server".into(),
        ProcessExit {
            code: 23,
            forced: true,
            cause: ProcessExitCause::RequestedStop,
        },
    );
    let id = InstanceId::new("server".into()).unwrap();
    let (_temp_logs, logs) = temporary_logs();
    let mut store = ProjectStore::open(PathBuf::from("projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = session_for(
        session_project("server"),
        &backend,
        sender,
        &logs,
        &mut store,
    );
    session.start(&id).unwrap();
    receive_status_sequence(
        &receiver,
        &id,
        &[InstanceState::Starting, InstanceState::Running],
    );
    session.stop(&id).unwrap();
    receive_status_sequence(&receiver, &id, &[InstanceState::Stopped]);
    let status = session.status(&id).unwrap();
    assert_eq!(
        status.exit(),
        Some(&ProcessExit {
            code: 23,
            forced: true,
            cause: ProcessExitCause::RequestedStop,
        })
    );
    assert_eq!(session.status(&id).unwrap().state(), InstanceState::Stopped);
    assert_eq!(session.status(&id).unwrap().exit(), status.exit());
    session.start(&id).unwrap();
    receive_status_sequence(
        &receiver,
        &id,
        &[InstanceState::Starting, InstanceState::Running],
    );
    assert_eq!(session.status(&id).unwrap().state(), InstanceState::Running);
    assert!(session.status(&id).unwrap().exit().is_none());
}

#[test]
fn invalid_operations_preserve_status_and_exit_details() {
    let backend = FakeBackend::default();
    let id = InstanceId::new("server".into()).unwrap();
    let (_temp_logs, logs) = temporary_logs();
    let mut store = ProjectStore::open(PathBuf::from("projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = session_for(
        session_project("server"),
        &backend,
        sender,
        &logs,
        &mut store,
    );

    session.stop(&id).unwrap();
    assert_eq!(session.status(&id).unwrap().state(), InstanceState::Idle);
    assert!(receiver.try_recv().is_err(), "idle stop emits no status");
    session.start(&id).unwrap();
    receive_status_sequence(
        &receiver,
        &id,
        &[InstanceState::Starting, InstanceState::Running],
    );
    assert!(session.start(&id).is_err());
    assert_eq!(session.status(&id).unwrap().state(), InstanceState::Running);
    assert!(
        receiver.try_recv().is_err(),
        "duplicate start emits no status"
    );
    backend.emit(
        "server",
        ProcessEvent::Exited {
            instance_id: id.clone(),
            exit: ProcessExit {
                code: 23,
                forced: true,
                cause: ProcessExitCause::Unrequested,
            },
        },
    );
    receive_status_sequence(&receiver, &id, &[InstanceState::Failed]);
    let exit = session.status(&id).unwrap().exit().unwrap().clone();
    session.stop(&id).unwrap();
    assert_eq!(session.status(&id).unwrap().state(), InstanceState::Failed);
    assert_eq!(session.status(&id).unwrap().exit(), Some(&exit));
    assert!(
        receiver.try_recv().is_err(),
        "terminal stop emits no status"
    );
}

#[test]
fn configured_environment_values_are_redacted_before_live_output_and_saved_logs() {
    let mut instance = instance("server", "server", "5173");
    instance.environment = BTreeMap::from([
        (
            "URL_TOKEN".into(),
            "http://localhost:48123/url-secret".into(),
        ),
        ("REPEATED".into(), "repeat-sensitive".into()),
        ("OVERLAP_A".into(), "overlap-sensitive".into()),
        ("OVERLAP_B".into(), "sensitive-tail".into()),
        ("CONTAINER".into(), "contained-sensitive-value".into()),
        ("CONTAINED".into(), "sensitive".into()),
    ]);
    let id = instance.id.clone();
    let project = Project {
        id: ProjectId::new("redaction-project".into()).unwrap(),
        name: "Redaction project".into(),
        root: PathBuf::from("fixtures/redaction-project"),
        instances: vec![instance],
        last_run: None,
    };
    let backend = FakeBackend::default();
    let temp_logs = TemporaryLogDirectory::new();
    let logs = LogStore::new(temp_logs.0.clone());
    let mut store =
        ProjectStore::open(std::env::temp_dir().join("stackpad-redaction-projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = Session::new(project, &backend, &logs, &mut store, sender);
    session.start(&id).unwrap();
    for text in [
        "value=http://localhost:48123/url-secret",
        "before repeat-sensitive between repeat-sensitive after",
        "overlap-sensitive-tail",
        "contained-sensitive-value",
        "safe neighbor",
    ] {
        backend.emit(
            "server",
            ProcessEvent::Line {
                instance_id: id.clone(),
                line: LogLine {
                    stream: OutputStream::Stdout,
                    text: text.into(),
                },
            },
        );
    }

    let live_lines = receive_log_lines(&receiver, 5);
    let configured: [(&str, &str); 6] = [
        ("URL_TOKEN", "http://localhost:48123/url-secret"),
        ("REPEATED", "repeat-sensitive"),
        ("OVERLAP_A", "overlap-sensitive"),
        ("OVERLAP_B", "sensitive-tail"),
        ("CONTAINER", "contained-sensitive-value"),
        ("CONTAINED", "sensitive"),
    ];
    for (_, value) in configured {
        assert!(
            live_lines.iter().all(|line| !line.contains(value)),
            "configured value leaked in live output: {value}"
        );
    }
    assert!(live_lines.iter().any(|line| line == "safe neighbor"));
    assert!(
        receiver.try_iter().all(|event| match event.data {
            SessionEventData::Urls(urls) => {
                !urls
                    .browser
                    .as_deref()
                    .unwrap_or_default()
                    .contains("url-secret")
                    && !urls
                        .expo
                        .as_deref()
                        .unwrap_or_default()
                        .contains("url-secret")
            }
            _ => true,
        }),
        "secret URL must not be emitted"
    );

    let path = session
        .log_path(&id)
        .expect("started session has a log path");
    let path_text = path.to_string_lossy();
    let contents = fs::read_to_string(path).unwrap();
    for (key, value) in configured {
        assert!(
            !path_text.contains(key),
            "environment key leaked in log path: {key}"
        );
        assert!(
            !path_text.contains(value),
            "environment value leaked in log path: {value}"
        );
        assert!(
            !contents.contains(key),
            "environment key leaked in log metadata: {key}"
        );
        assert!(
            !contents.contains(value),
            "environment value leaked in saved log: {value}"
        );
    }
    assert!(contents.contains("safe neighbor"));
}

#[test]
fn redaction_marker_override_does_not_break_safe_output() {
    let mut instance = instance("server", "server", "5173");
    instance
        .environment
        .insert("TOKEN".into(), "[REDACTED]".into());
    let id = instance.id.clone();
    let project = Project {
        id: ProjectId::new("marker-project".into()).unwrap(),
        name: "Marker project".into(),
        root: PathBuf::from("fixtures/marker-project"),
        instances: vec![instance],
        last_run: None,
    };
    let backend = FakeBackend::default();
    let temp_logs = TemporaryLogDirectory::new();
    let logs = LogStore::new(temp_logs.0.clone());
    let mut store = ProjectStore::open(std::env::temp_dir().join("stackpad-marker-projects.json"));
    let (sender, receiver) = mpsc::channel();
    let mut session = Session::new(project, &backend, &logs, &mut store, sender);
    session.start(&id).unwrap();
    for text in ["safe neighbor", "literal [REDACTED] value"] {
        backend.emit(
            "server",
            ProcessEvent::Line {
                instance_id: id.clone(),
                line: LogLine {
                    stream: OutputStream::Stdout,
                    text: text.into(),
                },
            },
        );
    }
    let live_lines = receive_log_lines(&receiver, 2);
    assert!(live_lines.iter().any(|line| line == "safe neighbor"));
    assert!(
        live_lines.iter().all(|line| !line.contains("[REDACTED]")),
        "configured marker literal leaked in live output"
    );
    let path = session
        .log_path(&id)
        .expect("started session has a log path");
    let path_text = path.to_string_lossy();
    let contents = fs::read_to_string(path).unwrap();
    assert!(!path_text.contains("TOKEN"));
    assert!(!path_text.contains("[REDACTED]"));
    assert!(!contents.contains("TOKEN"));
    assert!(!contents.contains("[REDACTED]"));
    assert!(contents.contains("safe neighbor"));
}
