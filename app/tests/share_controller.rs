use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use stackpad_app::{
    AppState, InstanceSettings, InstanceSettingsSaveResult, SettingsCommand, ShareSnapshot,
};
use stackpad_core::{
    model::{
        Command, DetectedStack, Instance, InstanceId, InstanceState, LogLine, OutputStream,
        ProcessExit, ProcessExitCause, ProcessMetrics, Project, ProjectId,
    },
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
    store::ProjectStore,
};

const PROJECT: &str = "sample-project";
const INSTANCE: &str = "sample-instance";
const ORIGIN: &str = "http://127.0.0.1:4173";
const STOP_WAIT: Duration = Duration::from_secs(5);

struct StopGate {
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("stackpad-share-test-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create test directory: {error}"),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Handle;

impl ProcessHandle for Handle {}

#[derive(Default)]
struct FakeBackend {
    events: Mutex<Option<mpsc::Sender<ProcessEvent>>>,
    stop_gate: Mutex<Option<StopGate>>,
    fail_next_stop: Mutex<bool>,
}

impl ProcessBackend for FakeBackend {
    fn start(
        &self,
        instance: &Instance,
        events: mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        assert_eq!(instance.id.as_str(), INSTANCE);
        assert!(self.events.lock().unwrap().replace(events).is_none());
        Ok(Box::new(Handle))
    }

    fn stop(&self, _: &dyn ProcessHandle) -> Result<(), ProcessError> {
        if std::mem::take(&mut *self.fail_next_stop.lock().unwrap()) {
            return Err(ProcessError::Stop(std::io::Error::other(
                "synthetic stop failure",
            )));
        }
        let gate = self.stop_gate.lock().unwrap().take();
        let released = gate.map(|gate| {
            gate.entered.send(()).expect("notify test of backend stop");
            gate.release.recv_timeout(STOP_WAIT)
        });
        let stopped = self.stop_all();
        if let Some(released) = released {
            released.expect("test must release backend stop");
        }
        stopped
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        if let Some(events) = self.events.lock().unwrap().take() {
            events
                .send(ProcessEvent::Exited {
                    instance_id: InstanceId::new(INSTANCE.into()).unwrap(),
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
        Err(ProcessError::MetricsUnavailable)
    }
}

struct Fixture {
    state: AppState,
    backend: Arc<FakeBackend>,
    store_path: PathBuf,
    temp: TempDir,
}

impl Fixture {
    fn new(manual_url: Option<&str>) -> Self {
        let temp = TempDir::new();
        let store_path = temp.0.join("projects.json");
        ProjectStore::open(store_path.clone())
            .add_metadata(&Project {
                id: ProjectId::new(PROJECT.into()).unwrap(),
                name: PROJECT.into(),
                root: temp.0.clone(),
                instances: vec![Instance {
                    id: InstanceId::new(INSTANCE.into()).unwrap(),
                    name: INSTANCE.into(),
                    working_dir: PathBuf::from("."),
                    stack: DetectedStack::Node,
                    command: Command {
                        executable: PathBuf::from("synthetic-test-command"),
                        args: Vec::new(),
                    },
                    flags: Vec::new(),
                    environment: Default::default(),
                    manual_url: manual_url.map(str::to_owned),
                }],
                last_run: None,
            })
            .unwrap();
        let backend = Arc::new(FakeBackend::default());
        let state =
            AppState::with_backend(store_path.clone(), temp.0.join("logs"), backend.clone());
        Self {
            state,
            backend,
            store_path,
            temp,
        }
    }

    fn send_output(&self, text: &str) {
        const MARKER: &str = "share test output complete";
        {
            let active = self.backend.events.lock().unwrap();
            let events = active.as_ref().expect("fake instance is running");
            for text in [text, MARKER] {
                events
                    .send(ProcessEvent::Line {
                        instance_id: InstanceId::new(INSTANCE.into()).unwrap(),
                        line: LogLine {
                            stream: OutputStream::Stdout,
                            text: text.into(),
                        },
                    })
                    .unwrap();
            }
        }

        // The following line proves the controller has processed earlier output.
        let deadline = Instant::now() + Duration::from_secs(2);
        while self
            .state
            .instance_logs(PROJECT, INSTANCE, MARKER, false)
            .unwrap()
            .is_empty()
        {
            assert!(Instant::now() < deadline, "timed out processing {text:?}");
            std::thread::yield_now();
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.state.shutdown();
    }
}

#[test]
fn idle_instance_has_no_share_origin() {
    let fixture = Fixture::new(None);
    assert_eq!(
        fixture.state.share_status(PROJECT, INSTANCE).unwrap(),
        ShareSnapshot::Off { origin: None }
    );
}

#[test]
fn starting_share_requires_explicit_consent() {
    let fixture = Fixture::new(None);
    fixture.state.instance_start(PROJECT, INSTANCE).unwrap();
    fixture.send_output(&format!("Local: {ORIGIN}"));

    assert_eq!(
        fixture
            .state
            .share_start(PROJECT, INSTANCE, false)
            .unwrap_err()
            .code,
        "share_consent_required"
    );
}

#[test]
fn consent_cannot_start_a_share_for_an_inactive_build() {
    let fixture = Fixture::new(None);
    assert_eq!(
        fixture
            .state
            .share_start(PROJECT, INSTANCE, true)
            .unwrap_err()
            .code,
        "share_not_running"
    );
}

#[test]
fn share_commands_reject_invalid_ids() {
    let fixture = Fixture::new(None);
    for (project, instance) in [("", INSTANCE), (PROJECT, "")] {
        assert_eq!(
            fixture
                .state
                .share_status(project, instance)
                .unwrap_err()
                .code,
            "invalid_request"
        );
        assert_eq!(
            fixture
                .state
                .share_start(project, instance, true)
                .unwrap_err()
                .code,
            "invalid_request"
        );
    }
}

#[test]
fn share_commands_reject_unknown_projects_and_instances() {
    let fixture = Fixture::new(None);
    for (project, instance, code) in [
        ("missing-project", INSTANCE, "project_not_found"),
        (PROJECT, "missing-instance", "instance_not_found"),
    ] {
        assert_eq!(
            fixture
                .state
                .share_status(project, instance)
                .unwrap_err()
                .code,
            code
        );
        assert_eq!(
            fixture
                .state
                .share_start(project, instance, true)
                .unwrap_err()
                .code,
            code
        );
    }
}

#[test]
fn detected_root_http_ipv4_loopback_is_eligible_without_saving_share_state() {
    let fixture = Fixture::new(Some("http://127.0.0.1:5173"));
    fixture.state.instance_start(PROJECT, INSTANCE).unwrap();
    let saved = fs::read(&fixture.store_path).unwrap();
    fixture.send_output(&format!("Local: {ORIGIN}"));

    assert_eq!(
        fixture.state.share_status(PROJECT, INSTANCE).unwrap(),
        ShareSnapshot::Off {
            origin: Some(ORIGIN.into()),
        }
    );
    fixture.state.shutdown().unwrap();
    assert_eq!(fs::read(&fixture.store_path).unwrap(), saved);

    let reopened = AppState::with_backend(
        fixture.store_path.clone(),
        fixture.temp.0.join("logs"),
        Arc::new(FakeBackend::default()),
    );
    assert_eq!(
        reopened.share_status(PROJECT, INSTANCE).unwrap(),
        ShareSnapshot::Off { origin: None }
    );
}

#[test]
fn localhost_root_announcements_are_eligible_without_saving_share_state() {
    for (announcement, origin) in [
        (
            "➜  Local:   http://localhost:5173/",
            "http://localhost:5173",
        ),
        (
            "ready - started server on 0.0.0.0:3000, url: http://localhost:3000",
            "http://localhost:3000",
        ),
        ("Local: http://[::1]:4173/", "http://[::1]:4173"),
    ] {
        let fixture = Fixture::new(None);
        fixture.state.instance_start(PROJECT, INSTANCE).unwrap();
        let saved = fs::read(&fixture.store_path).unwrap();
        fixture.send_output(announcement);

        assert_eq!(
            fixture.state.share_status(PROJECT, INSTANCE).unwrap(),
            ShareSnapshot::Off {
                origin: Some(origin.into()),
            },
            "{announcement}"
        );
        assert_eq!(fs::read(&fixture.store_path).unwrap(), saved);
    }
}

#[test]
fn configured_manual_url_never_supplies_a_share_origin() {
    let fixture = Fixture::new(Some(ORIGIN));
    fixture.state.instance_start(PROJECT, INSTANCE).unwrap();
    fixture.send_output("Build ready");

    assert_eq!(
        fixture.state.share_status(PROJECT, INSTANCE).unwrap(),
        ShareSnapshot::Off { origin: None }
    );
}

#[test]
fn output_without_a_strict_loopback_http_root_never_supplies_a_share_origin() {
    for url in [
        "http://example.test:4173/",
        "https://127.0.0.1:4173/",
        "exp://127.0.0.1:4173/",
        "http://localhost.evil.test:4173/",
        "http://127.0.0.1.evil.test:4173/",
        "http://0.0.0.0:4173/",
        "http://[::ffff:127.0.0.1]:4173/",
        "http://[fe80::1%25lo0]:4173/",
        "http://127.0.0.1:4173/nested",
        "http://127.0.0.1:4173/?preview=true",
        "http://127.0.0.1:4173/#preview",
    ] {
        let fixture = Fixture::new(None);
        fixture.state.instance_start(PROJECT, INSTANCE).unwrap();
        fixture.send_output(&format!("Local: {url}"));

        assert_eq!(
            fixture.state.share_status(PROJECT, INSTANCE).unwrap(),
            ShareSnapshot::Off { origin: None },
            "{url}"
        );
    }
}

#[test]
fn share_cannot_use_the_old_origin_while_instance_restart_stops_the_build() {
    assert_share_blocked_during_stop(|state| state.instance_restart(PROJECT, INSTANCE));
}

#[test]
fn share_origin_becomes_eligible_again_when_instance_restart_cannot_stop_the_build() {
    assert_share_restored_after_failed_stop(|state| {
        assert_eq!(
            state.instance_restart(PROJECT, INSTANCE).unwrap_err().code,
            "run_failed"
        );
    });
}

#[test]
fn share_origin_becomes_eligible_again_when_saved_settings_cannot_stop_the_build() {
    assert_share_restored_after_failed_stop(|state| {
        let saved = state
            .instance_settings_save(
                PROJECT,
                INSTANCE,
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
        assert!(matches!(
            saved,
            InstanceSettingsSaveResult::SavedButRuntimeError { stage, .. } if stage == "stop"
        ));
    });
}

fn assert_share_restored_after_failed_stop(restart: impl FnOnce(&AppState)) {
    let fixture = Fixture::new(None);
    let state = &fixture.state;
    state.instance_start(PROJECT, INSTANCE).unwrap();
    fixture.send_output(&format!("Local: {ORIGIN}"));
    let offer = ShareSnapshot::Off {
        origin: Some(ORIGIN.into()),
    };
    assert_eq!(state.share_status(PROJECT, INSTANCE).unwrap(), offer);

    *fixture.backend.fail_next_stop.lock().unwrap() = true;
    restart(state);

    assert_eq!(
        state.project_detail(PROJECT).unwrap().instances[0].state,
        InstanceState::Running
    );
    state
        .instance_open_browser(PROJECT, INSTANCE, |url| {
            assert_eq!(url, ORIGIN);
            Ok(())
        })
        .unwrap();
    assert_eq!(state.share_status(PROJECT, INSTANCE).unwrap(), offer);
}

#[test]
fn share_cannot_use_the_old_origin_while_app_shutdown_stops_the_build() {
    assert_share_blocked_during_stop(AppState::shutdown);
}

fn assert_share_blocked_during_stop(
    stop: impl FnOnce(&AppState) -> Result<(), stackpad_app::CommandError> + Send,
) {
    let fixture = Fixture::new(None);
    let state = &fixture.state;
    state.instance_start(PROJECT, INSTANCE).unwrap();
    fixture.send_output(&format!("Local: {ORIGIN}"));
    assert_eq!(
        state.share_status(PROJECT, INSTANCE).unwrap(),
        ShareSnapshot::Off {
            origin: Some(ORIGIN.into()),
        }
    );

    let (entered, stopping) = mpsc::channel();
    let (release, released) = mpsc::channel();
    *fixture.backend.stop_gate.lock().unwrap() = Some(StopGate {
        entered,
        release: released,
    });
    std::thread::scope(|scope| {
        let stop = scope.spawn(move || stop(state));
        if let Err(error) = stopping.recv_timeout(STOP_WAIT) {
            drop(release);
            panic!("backend stop must enter the gate: {error:?}");
        }

        let (observed, result) = mpsc::channel();
        scope.spawn(move || {
            let status = state.share_status(PROJECT, INSTANCE);
            let start = state.share_start(PROJECT, INSTANCE, true);
            let _ = observed.send((status, start));
        });
        let observation = result.recv_timeout(STOP_WAIT / 2);
        release.send(()).expect("release backend stop");
        stop.join().unwrap().expect("stop operation must finish");
        let (status, start) =
            observation.expect("share commands must finish while stop is blocked");
        assert_eq!(
            (status.unwrap(), start.map_err(|error| error.code)),
            (
                ShareSnapshot::Off { origin: None },
                Err("share_not_running".into())
            )
        );
    });
}
