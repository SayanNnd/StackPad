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

use super::{ActiveTunnel, LocalOrigin, ShareSnapshot, TunnelBackend, TunnelFailure, local_origin};
use crate::{AppState, CommandError, ShareWorkerObservation, WorkerCommand};
use stackpad_core::{
    model::{
        Command, DetectedStack, Instance, InstanceId, InstanceState, LogLine, OutputStream,
        ProcessExit, ProcessExitCause, ProcessMetrics, Project, ProjectId,
    },
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle, RunProcessMembership},
    store::ProjectStore,
};

const PROJECT: &str = "share-project";
const INSTANCE: &str = "share-instance";
const MANUAL: &str = "http://127.0.0.1:5173";
const ORIGIN: &str = "http://127.0.0.1:4173";
const URL: &str = "https://offline-preview.trycloudflare.com";
const MEMBER_PID: u32 = 54321;
const LAUNCH_WAIT: Duration = Duration::from_secs(5);

struct LaunchGate {
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

#[derive(Default)]
struct FakeProcess(
    Mutex<Option<mpsc::Sender<ProcessEvent>>>,
    Mutex<Option<StartObservation>>,
);

struct StartObservation {
    old_output: Arc<Mutex<FakeOutput>>,
    drops_at_start: mpsc::Sender<usize>,
}

struct FakeRun;

impl ProcessHandle for FakeRun {}

impl FakeProcess {
    fn exit(&self, cause: ProcessExitCause) -> Result<(), ProcessError> {
        if let Some(events) = self.0.lock().unwrap().take() {
            events
                .send(ProcessEvent::Exited {
                    instance_id: InstanceId::new(INSTANCE.into()).unwrap(),
                    exit: ProcessExit {
                        code: 0,
                        forced: false,
                        cause,
                    },
                })
                .map_err(|_| ProcessError::RunEnded)?;
        }
        Ok(())
    }
}

impl ProcessBackend for FakeProcess {
    fn start(
        &self,
        _: &Instance,
        events: mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        if let Some(observation) = self.1.lock().unwrap().take() {
            let drops = observation.old_output.lock().unwrap().drops;
            let _ = observation.drops_at_start.send(drops);
        }
        assert!(self.0.lock().unwrap().replace(events).is_none());
        Ok(Box::new(FakeRun))
    }

    fn stop(&self, _: &dyn ProcessHandle) -> Result<(), ProcessError> {
        self.stop_all()
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        self.exit(ProcessExitCause::RequestedStop)
    }

    fn sample_metrics(&self, _: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        Err(ProcessError::MetricsUnavailable)
    }

    fn run_process_membership(&self, _: &dyn ProcessHandle) -> Option<RunProcessMembership> {
        Some(Box::new(|pid| pid == MEMBER_PID))
    }
}

#[derive(Default)]
struct FakeOutput {
    polls: usize,
    candidate: Option<String>,
    drops: usize,
    poll_gate: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
}

struct FakeTunnel(Arc<Mutex<FakeOutput>>);

impl ActiveTunnel for FakeTunnel {
    fn poll(&mut self) -> Result<Option<String>, TunnelFailure> {
        let (candidate, gate) = {
            let mut output = self.0.lock().unwrap();
            output.polls += 1;
            (output.candidate.take(), output.poll_gate.take())
        };
        if let Some((entered, release)) = gate {
            entered.send(()).map_err(|_| TunnelFailure::StartupFailed)?;
            release
                .recv_timeout(LAUNCH_WAIT)
                .map_err(|_| TunnelFailure::StartupFailed)?;
        }
        Ok(candidate)
    }
}

impl Drop for FakeTunnel {
    fn drop(&mut self) {
        self.0.lock().unwrap().drops += 1;
    }
}

#[derive(Default)]
struct FakeProvider {
    failure: Option<TunnelFailure>,
    calls: Mutex<Vec<(LocalOrigin, bool, bool)>>,
    outputs: Mutex<Vec<Arc<Mutex<FakeOutput>>>>,
    launch_gate: Mutex<Option<LaunchGate>>,
}

impl FakeProvider {
    fn output_for_launch(&self, index: usize) -> Arc<Mutex<FakeOutput>> {
        self.outputs.lock().unwrap()[index].clone()
    }

    fn gate_next_launch(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered, launching) = mpsc::channel();
        let (release, released) = mpsc::channel();
        *self.launch_gate.lock().unwrap() = Some(LaunchGate {
            entered,
            release: released,
        });
        (launching, release)
    }
}

impl TunnelBackend for FakeProvider {
    fn start(
        &self,
        origin: LocalOrigin,
        belongs: RunProcessMembership,
    ) -> Result<Box<dyn ActiveTunnel>, TunnelFailure> {
        self.calls
            .lock()
            .unwrap()
            .push((origin, belongs(MEMBER_PID), belongs(MEMBER_PID + 1)));
        match self.failure {
            Some(failure) => Err(failure),
            None => {
                let output = Arc::new(Mutex::new(FakeOutput::default()));
                self.outputs.lock().unwrap().push(output.clone());
                let tunnel = FakeTunnel(output);
                let gate = self.launch_gate.lock().unwrap().take();
                if let Some(gate) = gate {
                    gate.entered
                        .send(())
                        .map_err(|_| TunnelFailure::StartupFailed)?;
                    gate.release
                        .recv_timeout(LAUNCH_WAIT)
                        .map_err(|_| TunnelFailure::StartupFailed)?;
                }
                Ok(Box::new(tunnel))
            }
        }
    }
}

struct Fixture {
    state: AppState,
    process: Arc<FakeProcess>,
    provider: Arc<FakeProvider>,
    root: PathBuf,
    saved: Vec<u8>,
}

impl Fixture {
    fn new(failure: Option<TunnelFailure>) -> Self {
        Self::with_state(failure, |state, _| state)
    }

    fn observe_share_worker() -> (Self, mpsc::Receiver<ShareWorkerObservation>) {
        let (observer, observations) = mpsc::channel();
        let fixture = Self::with_state(None, |mut state, _| {
            state.share_worker_observer = Some(observer);
            state
        });
        fixture.detect_origin();
        (fixture, observations)
    }

    fn enqueue_share_stop(&self) -> mpsc::Receiver<Result<ShareSnapshot, CommandError>> {
        let (reply, result) = mpsc::channel();
        self.state
            .worker_tx(PROJECT)
            .unwrap()
            .send(WorkerCommand::StopShare(
                InstanceId::new(INSTANCE.into()).unwrap(),
                reply,
            ))
            .unwrap();
        result
    }

    fn with_state(
        failure: Option<TunnelFailure>,
        configure: impl FnOnce(AppState, &std::path::Path) -> AppState,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "stackpad-share-backend-{}-{id}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create fake share directory: {error}"),
            }
        };
        let store_path = root.join("projects.json");
        ProjectStore::open(store_path.clone())
            .add_metadata(&Project {
                id: ProjectId::new(PROJECT.into()).unwrap(),
                name: PROJECT.into(),
                root: root.clone(),
                instances: vec![Instance {
                    id: InstanceId::new(INSTANCE.into()).unwrap(),
                    name: INSTANCE.into(),
                    working_dir: PathBuf::from("."),
                    stack: DetectedStack::Node,
                    command: Command {
                        executable: PathBuf::from("synthetic-build"),
                        args: Vec::new(),
                    },
                    flags: Vec::new(),
                    environment: Default::default(),
                    manual_url: Some(MANUAL.into()),
                }],
                last_run: None,
            })
            .unwrap();
        let process = Arc::new(FakeProcess::default());
        let provider = Arc::new(FakeProvider {
            failure,
            ..FakeProvider::default()
        });
        let mut state =
            AppState::with_backend(store_path.clone(), root.join("logs"), process.clone());
        state.tunnel_backend = Some(provider.clone());
        let state = configure(state, &root);
        state.instance_start(PROJECT, INSTANCE).unwrap();
        let saved = fs::read(store_path).unwrap();
        Self {
            state,
            process,
            provider,
            root,
            saved,
        }
    }

    fn emit_build_line(&self, text: String) {
        let events = self.process.0.lock().unwrap().as_ref().unwrap().clone();
        events
            .send(ProcessEvent::Line {
                instance_id: InstanceId::new(INSTANCE.into()).unwrap(),
                line: LogLine {
                    stream: OutputStream::Stdout,
                    text,
                },
            })
            .unwrap();
    }

    fn detect_origin(&self) {
        self.emit_build_line(format!("Local: {ORIGIN}"));
        wait_for("detected share origin", || match self.status() {
            ShareSnapshot::Off { origin } => origin.filter(|origin| origin == ORIGIN),
            other => panic!("detecting an origin should not start a share: {other:?}"),
        });
    }

    fn build_logs(&self) -> Vec<String> {
        self.state
            .instance_logs(PROJECT, INSTANCE, "", false)
            .unwrap()
            .into_iter()
            .map(|line| line.text)
            .collect()
    }

    fn status(&self) -> ShareSnapshot {
        self.state.share_status(PROJECT, INSTANCE).unwrap()
    }

    fn exit_build(&self) {
        self.process.exit(ProcessExitCause::Unrequested).unwrap();
        wait_for("worker projection of natural build exit", || {
            let all = self.state.views.lock().unwrap();
            let view = &all[PROJECT];
            (view.states.get(INSTANCE) == Some(&InstanceState::Exited)
                && view.exits.get(INSTANCE) == Some(&0))
            .then_some(())
        });
    }

    fn start(&self) -> u64 {
        let snapshot = self
            .state
            .share_start(PROJECT, INSTANCE, true)
            .expect("consented start must launch the injected provider");
        let ShareSnapshot::Starting { origin, generation } = snapshot else {
            panic!("expected Starting from a pending provider, got {snapshot:?}");
        };
        assert_eq!(origin, ORIGIN);
        generation
    }

    fn assert_one_launch(&self) {
        assert_eq!(
            *self.provider.calls.lock().unwrap(),
            [(local_origin(ORIGIN).unwrap(), true, false)]
        );
    }

    fn assert_build_running_and_store_unchanged(&self) {
        assert_eq!(
            self.state.project_detail(PROJECT).unwrap().instances[0].state,
            InstanceState::Running
        );
        assert!(self.process.0.lock().unwrap().is_some());
        assert_eq!(
            fs::read(self.root.join("projects.json")).unwrap(),
            self.saved
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.state.shutdown();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn wait_for<T>(description: &str, mut observe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(observation) = observe() {
            return observation;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        std::thread::yield_now();
    }
}

fn off_start_guard(fixture: &Fixture, origin: &str) -> String {
    let view = fixture
        .state
        .share_status_for_view(PROJECT, INSTANCE)
        .unwrap();
    assert_eq!(
        view.snapshot,
        ShareSnapshot::Off {
            origin: Some(origin.into())
        }
    );
    view.start_guard
        .expect("a shareable Off view must include a Start guard")
}

fn assert_stale_start_rejected(fixture: &Fixture, guard: &str, current_origin: &str) {
    let result = fixture
        .state
        .share_start_guarded(PROJECT, INSTANCE, true, guard);
    let launches = fixture.provider.calls.lock().unwrap().len();
    assert!(
        result.is_err() && launches == 0,
        "stale Start must be rejected without calling the provider: {result:?}, {launches} launches"
    );
    let refreshed = off_start_guard(fixture, current_origin);
    let started = fixture
        .state
        .share_start_guarded(PROJECT, INSTANCE, true, &refreshed)
        .unwrap();
    assert!(matches!(started, ShareSnapshot::Starting { origin, .. } if origin == current_origin));
    fixture.assert_one_launch();
}

#[test]
fn guarded_start_rejects_guard_from_another_project_first_run() {
    const OTHER: &str = "other-share-project";
    let fixture = Fixture::with_state(None, |state, root| {
        ProjectStore::open(root.join("projects.json"))
            .add_metadata(&Project {
                id: ProjectId::new(OTHER.into()).unwrap(),
                name: OTHER.into(),
                root: root.to_path_buf(),
                instances: vec![Instance {
                    id: InstanceId::new(INSTANCE.into()).unwrap(),
                    name: INSTANCE.into(),
                    working_dir: PathBuf::from("."),
                    stack: DetectedStack::Node,
                    command: Command {
                        executable: PathBuf::from("synthetic-build"),
                        args: Vec::new(),
                    },
                    flags: Vec::new(),
                    environment: Default::default(),
                    manual_url: Some(MANUAL.into()),
                }],
                last_run: None,
            })
            .unwrap();
        state
    });
    fixture.detect_origin();
    let guard = off_start_guard(&fixture, ORIGIN);
    fixture.state.instance_stop(PROJECT, INSTANCE).unwrap();
    fixture.state.instance_start(OTHER, INSTANCE).unwrap();
    fixture.emit_build_line(format!("Local: {ORIGIN}"));
    let fresh = wait_for("other project's detected origin", || {
        let view = fixture
            .state
            .share_status_for_view(OTHER, INSTANCE)
            .unwrap();
        if view.snapshot
            == (ShareSnapshot::Off {
                origin: Some(ORIGIN.into()),
            })
        {
            view.start_guard
        } else {
            None
        }
    });

    let result = fixture
        .state
        .share_start_guarded(OTHER, INSTANCE, true, &guard);
    let launches = fixture.provider.calls.lock().unwrap().len();
    assert!(
        result.is_err() && launches == 0,
        "another project's Start guard must be rejected without launching: {result:?}, {launches} launches"
    );
    assert!(matches!(
        fixture.state.share_start_guarded(OTHER, INSTANCE, true, &fresh).unwrap(),
        ShareSnapshot::Starting { origin, .. } if origin == ORIGIN
    ));
    fixture.assert_one_launch();
}

#[test]
fn guarded_start_rejects_off_view_from_before_same_port_restart() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let guard = off_start_guard(&fixture, ORIGIN);

    fixture.state.instance_restart(PROJECT, INSTANCE).unwrap();
    assert_eq!(fixture.status(), ShareSnapshot::Off { origin: None });
    fixture.detect_origin();

    assert_stale_start_rejected(&fixture, &guard, ORIGIN);
}

#[test]
fn guarded_start_rejects_off_view_after_detected_origin_changes_in_same_run() {
    let fixture = Fixture::new(None);
    let first_origin = "http://127.0.0.1:3173";
    fixture.emit_build_line(format!("Listening on {first_origin}"));
    wait_for("first detected origin", || match fixture.status() {
        ShareSnapshot::Off { origin } => origin.filter(|origin| origin == first_origin),
        other => panic!("expected Off after the first detected origin: {other:?}"),
    });
    let guard = off_start_guard(&fixture, first_origin);

    // The scanner prefers the Local label to an unlabeled loopback URL.
    fixture.detect_origin();

    assert_stale_start_rejected(&fixture, &guard, ORIGIN);
}

#[test]
fn guarded_stop_cannot_clear_newer_live_generation() {
    let (fixture, observations) = Fixture::observe_share_worker();
    let state = &fixture.state;
    let first = fixture.start();
    let off = state.share_stop_guarded(PROJECT, INSTANCE, first).unwrap();
    assert_eq!(
        off,
        ShareSnapshot::Off {
            origin: Some(ORIGIN.into())
        }
    );
    assert_eq!(
        fixture.provider.output_for_launch(0).lock().unwrap().drops,
        1
    );

    let replacement = fixture.start();
    assert!(replacement > first);
    let output = fixture.provider.output_for_launch(1);
    output.lock().unwrap().candidate = Some(URL.into());
    wait_for("replacement share to be projected Live", || {
        observations
            .try_iter()
            .any(|event| event == ShareWorkerObservation::LiveProjected)
            .then_some(())
    });
    let live = ShareSnapshot::Live {
        origin: ORIGIN.into(),
        generation: replacement,
        url: URL.into(),
    };
    assert_eq!(
        state
            .share_status_for_view(PROJECT, INSTANCE)
            .unwrap()
            .snapshot,
        live
    );

    let stale = state.share_stop_guarded(PROJECT, INSTANCE, first);
    let after = state
        .share_status_for_view(PROJECT, INSTANCE)
        .unwrap()
        .snapshot;
    let drops = output.lock().unwrap().drops;
    assert!(
        after == live && drops == 0,
        "stale Stop must preserve the newer live share: {stale:?}, {after:?}, {drops} drops"
    );
    if let Ok(snapshot) = stale {
        assert_eq!(snapshot, live);
    }
    for _ in 0..2 {
        assert_eq!(
            state
                .share_stop_guarded(PROJECT, INSTANCE, replacement)
                .unwrap(),
            off
        );
        assert_eq!(
            state
                .share_status_for_view(PROJECT, INSTANCE)
                .unwrap()
                .snapshot,
            off
        );
        assert_eq!(output.lock().unwrap().drops, 1);
    }
}

#[test]
fn guarded_stop_cannot_cancel_newer_pending_generation() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let state = &fixture.state;
    let first = fixture.start();
    let off = state.share_stop_guarded(PROJECT, INSTANCE, first).unwrap();
    assert_eq!(
        off,
        ShareSnapshot::Off {
            origin: Some(ORIGIN.into())
        }
    );
    let guard = off_start_guard(&fixture, ORIGIN);
    let (launching, release) = fixture.provider.gate_next_launch();

    let replacement = std::thread::scope(|scope| {
        // Disconnect the gate before the scope joins if an assertion panics.
        let release = release;
        let start = scope.spawn(|| state.share_start_guarded(PROJECT, INSTANCE, true, &guard));
        launching
            .recv_timeout(LAUNCH_WAIT)
            .expect("replacement provider launch must enter the gate");
        let stop = scope.spawn(|| state.share_stop_guarded(PROJECT, INSTANCE, first));
        wait_for(
            "stale Stop reply or cancellation of replacement Start",
            || (stop.is_finished() || start.is_finished()).then_some(()),
        );
        release
            .send(())
            .expect("release replacement provider launch");
        let started = start.join().unwrap();
        let stale = stop.join().unwrap();
        let ShareSnapshot::Starting { origin, generation } =
            started.expect("stale Stop must not cancel replacement Start")
        else {
            panic!("replacement must remain Starting with no URL ready");
        };
        assert_eq!(origin, ORIGIN);
        if let Ok(snapshot) = stale {
            assert_eq!(snapshot, ShareSnapshot::Starting { origin, generation });
        }
        generation
    });

    assert!(replacement > first);
    assert_eq!(
        state
            .share_status_for_view(PROJECT, INSTANCE)
            .unwrap()
            .snapshot,
        ShareSnapshot::Starting {
            origin: ORIGIN.into(),
            generation: replacement
        }
    );
    let output = fixture.provider.output_for_launch(1);
    assert_eq!(output.lock().unwrap().drops, 0);
    assert_eq!(
        state
            .share_stop_guarded(PROJECT, INSTANCE, replacement)
            .unwrap(),
        off
    );
    assert_eq!(fixture.status(), off);
    assert_eq!(output.lock().unwrap().drops, 1);
}

#[test]
fn guarded_status_exposes_pending_generation_before_start_reply_for_matching_stop() {
    let (fixture, observations) = Fixture::observe_share_worker();
    let state = &fixture.state;
    let guard = off_start_guard(&fixture, ORIGIN);
    let (launching, release) = fixture.provider.gate_next_launch();

    std::thread::scope(|scope| {
        // Disconnect the gate before the scope joins if status hides the pending launch.
        let release = release;
        let (reply, started) = mpsc::channel();
        let start = scope.spawn(move || {
            let _ = reply.send(state.share_start_guarded(PROJECT, INSTANCE, true, &guard));
        });
        launching
            .recv_timeout(LAUNCH_WAIT)
            .expect("provider launch must enter the gate");
        let output = fixture.provider.output_for_launch(0);
        output.lock().unwrap().candidate = Some(URL.into());
        assert!(matches!(started.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let view = state.share_status_for_view(PROJECT, INSTANCE).unwrap();
        let ShareSnapshot::Starting { origin, generation } = view.snapshot else {
            panic!(
                "guarded status must expose Starting before the Start reply: {:?}",
                view.snapshot
            );
        };
        assert_eq!(origin, ORIGIN);

        let stopped_output = output.clone();
        let stop = scope.spawn(move || {
            let stopped = state.share_stop_guarded(PROJECT, INSTANCE, generation);
            let drops_at_reply = stopped_output.lock().unwrap().drops;
            (stopped, drops_at_reply)
        });
        let cancelled = started.recv_timeout(Duration::from_secs(3));
        release.send(()).expect("release cancelled provider launch");
        start.join().unwrap();
        let (stopped, drops_at_reply) = stop.join().unwrap();

        cancelled
            .expect("matching Stop must cancel Start while provider is gated")
            .expect_err("cancelled Start must fail");
        let off = ShareSnapshot::Off {
            origin: Some(ORIGIN.into()),
        };
        assert_eq!(stopped.unwrap(), off);
        assert_eq!(drops_at_reply, 1);
        assert_eq!(
            state
                .share_status_for_view(PROJECT, INSTANCE)
                .unwrap()
                .snapshot,
            off
        );
        let output = output.lock().unwrap();
        assert_eq!(output.drops, 1);
        assert_eq!(output.polls, 0);
        assert_eq!(output.candidate.as_deref(), Some(URL));
        assert!(
            !observations
                .try_iter()
                .any(|event| event == ShareWorkerObservation::LiveProjected)
        );
    });
    fixture.assert_one_launch();
}

fn park_ready_poll(output: &Mutex<FakeOutput>) -> mpsc::Sender<()> {
    let (entered, polling) = mpsc::channel();
    let (release, released) = mpsc::channel();
    {
        let mut output = output.lock().unwrap();
        output.candidate = Some(URL.into());
        output.poll_gate = Some((entered, released));
    }
    polling
        .recv_timeout(LAUNCH_WAIT)
        .expect("worker must enter the candidate-producing poll");
    release
}

#[test]
fn readiness_poll_stop_queued_before_candidate_release_never_projects_live() {
    let (fixture, observations) = Fixture::observe_share_worker();
    let generation = fixture.start();
    let output = fixture.provider.output_for_launch(0);
    let release = park_ready_poll(&output);
    assert_eq!(
        fixture.status(),
        ShareSnapshot::Starting {
            origin: ORIGIN.into(),
            generation,
        }
    );
    let stopped = fixture.enqueue_share_stop();
    release.send(()).unwrap();

    let off = ShareSnapshot::Off {
        origin: Some(ORIGIN.into()),
    };
    assert_eq!(stopped.recv_timeout(LAUNCH_WAIT).unwrap().unwrap(), off);
    assert_eq!(fixture.status(), off);
    assert_eq!(output.lock().unwrap().drops, 1);
    assert_eq!(
        observations.try_iter().collect::<Vec<_>>(),
        [ShareWorkerObservation::StopDispatched],
        "a StopShare already queued during readiness must prevent any transient Live projection"
    );
}

#[test]
fn readiness_poll_live_committed_before_stop_is_valid() {
    let (fixture, observations) = Fixture::observe_share_worker();
    let generation = fixture.start();
    let output = fixture.provider.output_for_launch(0);
    park_ready_poll(&output).send(()).unwrap();

    assert_eq!(
        observations.recv_timeout(LAUNCH_WAIT).unwrap(),
        ShareWorkerObservation::LiveProjected
    );
    assert_eq!(
        fixture.status(),
        ShareSnapshot::Live {
            origin: ORIGIN.into(),
            generation,
            url: URL.into(),
        }
    );
    let stopped = fixture.enqueue_share_stop();
    let off = ShareSnapshot::Off {
        origin: Some(ORIGIN.into()),
    };
    assert_eq!(stopped.recv_timeout(LAUNCH_WAIT).unwrap().unwrap(), off);
    assert_eq!(fixture.status(), off);
    assert_eq!(output.lock().unwrap().drops, 1);
    assert_eq!(
        observations.try_iter().collect::<Vec<_>>(),
        [ShareWorkerObservation::StopDispatched]
    );
}

#[test]
fn readiness_poll_natural_exit_before_candidate_release_never_projects_live() {
    let (fixture, observations) = Fixture::observe_share_worker();
    fixture.start();
    let output = fixture.provider.output_for_launch(0);
    let release = park_ready_poll(&output);

    fixture.process.exit(ProcessExitCause::Unrequested).unwrap();
    // The event thread clears this only after the Session drain updates shared status.
    wait_for("Session exit status to reach the event thread", || {
        let all = fixture.state.views.lock().unwrap();
        (!all[PROJECT].browser_runs[INSTANCE].active).then_some(())
    });
    release.send(()).unwrap();

    wait_for("tunnel drop after natural exit", || {
        (output.lock().unwrap().drops == 1).then_some(())
    });
    assert_eq!(fixture.status(), ShareSnapshot::Off { origin: None });
    assert!(matches!(
        observations.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
}

#[cfg(windows)]
#[test]
fn bundled_provider_attachment_is_lazy_and_reports_missing_resources_after_consent() {
    let fixture = Fixture::with_state(None, |state, root| {
        let resources = root.join("resources");
        let workspace = root.join("tunnel-workspace");
        let state = state.with_bundled_tunnel(resources.clone(), workspace.clone());
        assert!(state.workers.lock().unwrap().is_empty());
        assert!(!resources.try_exists().unwrap());
        assert!(!workspace.try_exists().unwrap());
        state
    });
    fixture.detect_origin();
    let off = ShareSnapshot::Off {
        origin: Some(ORIGIN.into()),
    };
    assert_eq!(
        fixture
            .state
            .share_start(PROJECT, INSTANCE, false)
            .unwrap_err()
            .code,
        "share_consent_required"
    );
    assert_eq!(fixture.status(), off);
    assert!(fixture.provider.calls.lock().unwrap().is_empty());
    assert!(!fixture.root.join("resources").try_exists().unwrap());
    let workspace = fixture.root.join("tunnel-workspace");
    assert!(!workspace.try_exists().unwrap());
    fixture.assert_build_running_and_store_unchanged();

    let build_logs = fixture.build_logs();
    assert_eq!(build_logs, [format!("Local: {ORIGIN}")]);

    let started = fixture.state.share_start(PROJECT, INSTANCE, true).unwrap();
    let ShareSnapshot::Failed { origin, reason, .. } = &started else {
        panic!("missing bundled resources must produce Failed, got {started:?}");
    };
    assert_eq!(origin, ORIGIN);
    assert_eq!(reason, "share_unavailable");
    assert_eq!(fixture.status(), started);
    assert!(fixture.provider.calls.lock().unwrap().is_empty());
    assert!(!workspace.try_exists().unwrap());
    assert_eq!(fixture.build_logs(), build_logs);
    fixture.assert_build_running_and_store_unchanged();
}

#[test]
fn detected_origin_launches_one_provider_and_publishes_only_a_valid_endpoint() {
    let fixture = Fixture::new(None);
    assert_eq!(
        fixture
            .state
            .share_start(PROJECT, INSTANCE, true)
            .unwrap_err()
            .code,
        "share_origin_unavailable"
    );
    assert!(fixture.provider.calls.lock().unwrap().is_empty());
    fixture.detect_origin();
    let generation = fixture.start();
    let starting = ShareSnapshot::Starting {
        origin: ORIGIN.into(),
        generation,
    };
    let output = fixture.provider.output_for_launch(0);
    wait_for("provider pending poll", || {
        assert_eq!(fixture.status(), starting);
        (output.lock().unwrap().polls > 0).then_some(())
    });

    if let Ok(snapshot) = fixture.state.share_start(PROJECT, INSTANCE, true) {
        assert_eq!(snapshot, starting);
    }
    assert_eq!(fixture.status(), starting);
    fixture.assert_one_launch();

    output.lock().unwrap().candidate = Some(URL.into());
    let live = wait_for("validated provider endpoint", || match fixture.status() {
        snapshot if snapshot == starting => None,
        snapshot => Some(snapshot),
    });
    assert_eq!(
        live,
        ShareSnapshot::Live {
            origin: ORIGIN.into(),
            generation,
            url: URL.into(),
        }
    );
    fixture.assert_one_launch();
    fixture.assert_build_running_and_store_unchanged();
}

#[test]
fn malformed_provider_urls_fail_with_a_stable_sanitized_reason() {
    let mut reasons = Vec::new();
    for candidate in [
        "https://private-output-one.trycloudflare.com.example.test",
        "https://preview.trycloudflare.com/private-output-two",
    ] {
        let fixture = Fixture::new(None);
        fixture.detect_origin();
        let generation = fixture.start();
        let output = fixture.provider.output_for_launch(0);
        output.lock().unwrap().candidate = Some(candidate.into());
        let failed = wait_for("malformed provider endpoint rejection", || {
            match fixture.status() {
                ShareSnapshot::Starting { .. } => None,
                snapshot => Some(snapshot),
            }
        });
        let ShareSnapshot::Failed {
            origin,
            generation: failed_generation,
            reason,
        } = failed
        else {
            panic!("malformed provider endpoint must produce Failed, got {failed:?}");
        };
        assert_eq!(origin, ORIGIN);
        assert_eq!(failed_generation, generation);
        assert!(!reason.trim().is_empty());
        assert!(!reason.contains("https://") && !reason.contains("private-output"));
        reasons.push(reason);
        fixture.assert_one_launch();
        fixture.assert_build_running_and_store_unchanged();
    }
    assert_eq!(reasons[0], reasons[1]);
}

#[test]
fn provider_startup_failure_is_reported_without_stopping_the_build() {
    let fixture = Fixture::new(Some(TunnelFailure::StartupFailed));
    fixture.detect_origin();
    let started = fixture.state.share_start(PROJECT, INSTANCE, true);
    fixture.assert_one_launch();
    let status = fixture.status();
    let ShareSnapshot::Failed { origin, reason, .. } = &status else {
        panic!("attempted provider startup must leave a Failed status, got {status:?}");
    };
    assert_eq!(origin, ORIGIN);
    assert!(!reason.trim().is_empty() && !reason.contains("https://"));
    match started {
        Ok(snapshot) => assert_eq!(snapshot, status),
        Err(error) => {
            assert!(error.code.starts_with("share_"));
            assert!(!error.message.trim().is_empty() && !error.message.contains("https://"));
        }
    }
    fixture.assert_build_running_and_store_unchanged();
}

#[test]
fn shutdown_rejects_and_drops_a_tunnel_whose_launch_completes_after_shutdown_begins() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let state = &fixture.state;
    let (entered, launching) = mpsc::channel();
    let (release, released) = mpsc::channel();
    *fixture.provider.launch_gate.lock().unwrap() = Some(LaunchGate {
        entered,
        release: released,
    });

    std::thread::scope(|scope| {
        // Scope owns the release sender so unwinding unblocks the fake launch before joining.
        let release = release;
        let start = scope.spawn(|| state.share_start(PROJECT, INSTANCE, true));
        launching
            .recv_timeout(LAUNCH_WAIT)
            .expect("provider launch must enter the gate");
        let shutdown = scope.spawn(|| state.shutdown());
        wait_for("shutdown flag", || {
            (*state.shutting_down.lock().unwrap()).then_some(())
        });

        let status_during_launch = fixture.status();
        release.send(()).expect("release provider launch");
        let start = start.join().unwrap();
        let status_after_launch = fixture.status();
        shutdown.join().unwrap().unwrap();

        assert_eq!(status_during_launch, ShareSnapshot::Off { origin: None });
        assert!(start.is_err(), "shutdown must reject the launch: {start:?}");
        assert_eq!(status_after_launch, ShareSnapshot::Off { origin: None });
        assert_eq!(fixture.status(), ShareSnapshot::Off { origin: None });
        fixture.assert_one_launch();
        let output = fixture.provider.output_for_launch(0);
        assert_eq!(output.lock().unwrap().drops, 1);
    });
}

#[test]
fn share_stop_during_shutdown_cannot_report_off_before_provider_cleanup() {
    let fixture = Arc::new(Fixture::new(None));
    fixture.detect_origin();
    let (entered, launching) = mpsc::channel();
    let (release, released) = mpsc::channel();
    *fixture.provider.launch_gate.lock().unwrap() = Some(LaunchGate {
        entered,
        release: released,
    });

    let starting = fixture.clone();
    let start = std::thread::spawn(move || starting.state.share_start(PROJECT, INSTANCE, true));
    launching
        .recv_timeout(LAUNCH_WAIT)
        .expect("provider launch must enter the gate");
    let output = fixture.provider.output_for_launch(0);

    // Pause shutdown after it sets its flag, before it takes the operations lock.
    let dependency_setup = fixture.state.dependency_setup.lock().unwrap();
    let closing = fixture.clone();
    let shutdown = std::thread::spawn(move || closing.state.shutdown());
    wait_for("shutdown admission with the provider still gated", || {
        (*fixture.state.shutting_down.lock().unwrap()).then_some(())
    });
    assert_eq!(output.lock().unwrap().drops, 0);

    let stopping = fixture.clone();
    let stopped_output = output.clone();
    let (reply, result) = mpsc::channel();
    let stop = std::thread::spawn(move || {
        let snapshot = stopping.state.share_stop(PROJECT, INSTANCE);
        let drops = stopped_output.lock().unwrap().drops;
        let _ = reply.send((snapshot, drops));
    });
    // Stop may reject immediately or wait for cleanup. Give immediate replies
    // a chance to arrive while cleanup is still impossible.
    let while_gated = result.recv_timeout(Duration::from_secs(1));
    let released = release.send(());
    drop(dependency_setup);

    wait_for(
        "share start, stop and shutdown to finish after release",
        || (start.is_finished() && stop.is_finished() && shutdown.is_finished()).then_some(()),
    );
    assert!(start.join().unwrap().is_err());
    stop.join().unwrap();
    shutdown.join().unwrap().unwrap();
    released.expect("provider must still be gated when released");
    assert_eq!(output.lock().unwrap().drops, 1);

    let (stopped, drops_at_stop) = while_gated.unwrap_or_else(|error| {
        assert_eq!(error, mpsc::RecvTimeoutError::Timeout);
        result.try_recv().expect("Stop must reply after cleanup")
    });
    if let Ok(snapshot) = stopped {
        assert!(
            matches!(snapshot, ShareSnapshot::Off { .. }) && drops_at_stop == 1,
            "Stop returned Ok({snapshot:?}) after {drops_at_stop} provider drops; success requires Off after cleanup"
        );
    }
}

#[test]
fn explicit_share_stop_clears_live_link_once_and_preserves_the_running_build() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let build_logs = fixture.build_logs();
    assert_eq!(build_logs, [format!("Local: {ORIGIN}")]);
    let build_events = fixture.process.0.lock().unwrap().as_ref().unwrap().clone();

    let generation = fixture.start();
    let output = fixture.provider.output_for_launch(0);
    output.lock().unwrap().candidate = Some(URL.into());
    let live = wait_for("live preview before stop", || match fixture.status() {
        ShareSnapshot::Starting { .. } => None,
        snapshot => Some(snapshot),
    });
    assert_eq!(
        live,
        ShareSnapshot::Live {
            origin: ORIGIN.into(),
            generation,
            url: URL.into(),
        }
    );

    let off = ShareSnapshot::Off {
        origin: Some(ORIGIN.into()),
    };
    for _ in 0..2 {
        assert_eq!(fixture.state.share_stop(PROJECT, INSTANCE).unwrap(), off);
        assert_eq!(fixture.status(), off);
        assert_eq!(output.lock().unwrap().drops, 1);
        assert_eq!(fixture.build_logs(), build_logs);
        fixture.assert_build_running_and_store_unchanged();
    }
    fixture.assert_one_launch();

    let next_line = "original build still emits logs";
    build_events
        .send(ProcessEvent::Line {
            instance_id: InstanceId::new(INSTANCE.into()).unwrap(),
            line: LogLine {
                stream: OutputStream::Stdout,
                text: next_line.into(),
            },
        })
        .unwrap();
    let logs = wait_for("another line from the original build", || {
        let logs = fixture.build_logs();
        (logs.last().is_some_and(|line| line == next_line)).then_some(logs)
    });
    assert_eq!(logs, [build_logs[0].as_str(), next_line]);
    assert_eq!(fixture.status(), off);
    fixture.assert_build_running_and_store_unchanged();
}

#[test]
fn explicit_share_stop_cancels_starting_and_ignores_late_ready() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let generation = fixture.start();
    let cancelled = fixture.provider.output_for_launch(0);
    wait_for("pending poll from the first provider", || {
        (cancelled.lock().unwrap().polls > 0).then_some(())
    });
    assert_eq!(
        fixture.status(),
        ShareSnapshot::Starting {
            origin: ORIGIN.into(),
            generation,
        }
    );

    let off = ShareSnapshot::Off {
        origin: Some(ORIGIN.into()),
    };
    assert_eq!(fixture.state.share_stop(PROJECT, INSTANCE).unwrap(), off);
    assert_eq!(fixture.status(), off);
    assert_eq!(cancelled.lock().unwrap().drops, 1);
    fixture.assert_one_launch();
    fixture.assert_build_running_and_store_unchanged();

    cancelled.lock().unwrap().candidate = Some("https://cancelled.trycloudflare.com".into());
    assert_eq!(fixture.status(), off);
    let replacement_generation = fixture.start();
    assert!(replacement_generation > generation);
    let replacement = fixture.provider.output_for_launch(1);
    wait_for("pending poll from the replacement provider", || {
        (replacement.lock().unwrap().polls > 0).then_some(())
    });
    assert_eq!(
        fixture.status(),
        ShareSnapshot::Starting {
            origin: ORIGIN.into(),
            generation: replacement_generation,
        }
    );
    replacement.lock().unwrap().candidate = Some(URL.into());
    let live = wait_for("replacement link", || match fixture.status() {
        ShareSnapshot::Starting { .. } => None,
        snapshot => Some(snapshot),
    });
    assert_eq!(
        live,
        ShareSnapshot::Live {
            origin: ORIGIN.into(),
            generation: replacement_generation,
            url: URL.into(),
        }
    );
    let cancelled = cancelled.lock().unwrap();
    assert_eq!(cancelled.drops, 1);
    assert!(cancelled.candidate.is_some());
    assert_eq!(replacement.lock().unwrap().drops, 0);
    fixture.assert_build_running_and_store_unchanged();
}

#[test]
fn explicit_share_stop_cancels_gated_launch_and_awaits_cleanup() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let build_logs = fixture.build_logs();
    let state = &fixture.state;
    let (entered, launching) = mpsc::channel();
    let (release, released) = mpsc::channel();
    *fixture.provider.launch_gate.lock().unwrap() = Some(LaunchGate {
        entered,
        release: released,
    });

    std::thread::scope(|scope| {
        // Disconnect the gate before the scope joins if setup panics.
        let release = release;
        let (start_reply, start_result) = mpsc::channel();
        let start = scope.spawn(move || {
            let _ = start_reply.send(state.share_start(PROJECT, INSTANCE, true));
        });
        launching
            .recv_timeout(LAUNCH_WAIT)
            .expect("provider launch must enter the gate");
        let output = fixture.provider.output_for_launch(0);
        output.lock().unwrap().candidate = Some(URL.into());

        let (stop_reply, stop_result) = mpsc::channel();
        let stopped_output = output.clone();
        let stop = scope.spawn(move || {
            let result = state.share_stop(PROJECT, INSTANCE);
            let drops = stopped_output.lock().unwrap().drops;
            stop_reply.send((result, drops)).unwrap();
        });

        let start_while_gated = start_result.recv_timeout(Duration::from_secs(3));
        let stop_while_gated = stop_result.recv_timeout(Duration::from_millis(250));
        let released = release.send(());
        start.join().unwrap();
        stop.join().unwrap();

        released.expect("provider must still be gated when released");
        let error = start_while_gated
            .expect(
                "Stop sharing must cancel the original Start before provider launch is released",
            )
            .expect_err("cancelled Start must return an error");
        assert!(error.code.starts_with("share_"));
        assert!(!error.message.trim().is_empty());
        assert!(!error.message.contains("://") && !error.message.contains("trycloudflare.com"));
        assert!(matches!(
            stop_while_gated,
            Err(mpsc::RecvTimeoutError::Timeout)
        ));

        let off = ShareSnapshot::Off {
            origin: Some(ORIGIN.into()),
        };
        let (stopped, drops_at_stop) = stop_result.try_recv().unwrap();
        assert_eq!(stopped.unwrap(), off);
        assert_eq!(
            drops_at_stop, 1,
            "Stop must await the late handle's cleanup"
        );
        assert_eq!(fixture.status(), off);
        let output = output.lock().unwrap();
        assert_eq!(output.drops, 1);
        assert_eq!(output.polls, 0);
        assert_eq!(output.candidate.as_deref(), Some(URL));
    });

    fixture.assert_one_launch();
    assert_eq!(fixture.build_logs(), build_logs);
    fixture.assert_build_running_and_store_unchanged();
}

#[test]
fn instance_stop_awaits_cleanup_of_a_gated_share_launch() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let state = &fixture.state;
    let (entered, launching) = mpsc::channel();
    let (release, released) = mpsc::channel();
    *fixture.provider.launch_gate.lock().unwrap() = Some(LaunchGate {
        entered,
        release: released,
    });

    std::thread::scope(|scope| {
        // Disconnect the gate before the scope joins if setup or admission fails.
        let release = release;
        let start = scope.spawn(|| state.share_start(PROJECT, INSTANCE, true));
        launching
            .recv_timeout(LAUNCH_WAIT)
            .expect("provider launch must enter the gate");
        let output = fixture.provider.output_for_launch(0);
        output.lock().unwrap().candidate = Some(URL.into());

        let stopped_output = output.clone();
        let (stop_reply, stop_result) = mpsc::channel();
        let stop = scope.spawn(move || {
            let result = state.instance_stop(PROJECT, INSTANCE);
            let drops = stopped_output.lock().unwrap().drops;
            stop_reply.send((result, drops)).unwrap();
        });
        wait_for(
            "instance Stop to stop the process or cancel pending Share Start",
            || (fixture.process.0.lock().unwrap().is_none() || start.is_finished()).then_some(()),
        );
        let stop_while_gated = stop_result.recv_timeout(Duration::from_millis(250));
        let released = release.send(());
        let started = start.join().unwrap();
        stop.join().unwrap();

        released.expect("provider must still be gated when released");
        assert!(
            started.is_err(),
            "instance Stop must cancel Share Start: {started:?}"
        );
        wait_for("late tunnel cleanup", || {
            (output.lock().unwrap().drops > 0).then_some(())
        });
        {
            let output = output.lock().unwrap();
            assert_eq!(output.drops, 1);
            assert_eq!(output.polls, 0);
            assert_eq!(output.candidate.as_deref(), Some(URL));
        }
        assert_eq!(fixture.status(), ShareSnapshot::Off { origin: None });
        let detail = state.project_detail(PROJECT).unwrap();
        assert_eq!(detail.instances[0].state, InstanceState::Idle);
        assert_eq!(detail.instances[0].exit_code, Some(0));
        assert!(fixture.process.0.lock().unwrap().is_none());

        assert!(
            !matches!(stop_while_gated, Ok((Ok(()), _))),
            "instance Stop acknowledged success before the gated provider could return and drop its tunnel: {stop_while_gated:?}"
        );
        let (stopped, drops_at_stop) = stop_while_gated.unwrap_or_else(|error| {
            assert_eq!(error, mpsc::RecvTimeoutError::Timeout);
            stop_result
                .try_recv()
                .expect("instance Stop must reply after cleanup")
        });
        stopped.expect("instance Stop must succeed after cleanup");
        assert_eq!(
            drops_at_stop, 1,
            "instance Stop must await late tunnel cleanup"
        );
    });

    fixture.assert_one_launch();
}

#[test]
fn instance_restart_discards_gated_share_before_replacement_build_starts() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let state = &fixture.state;
    let (launching, release) = fixture.provider.gate_next_launch();

    let (old_output, drops_at_replacement) = std::thread::scope(|scope| {
        // Unwinding disconnects the provider gate before the scope joins.
        let release = release;
        let (start_reply, start_result) = mpsc::channel();
        let start = scope.spawn(move || {
            let _ = start_reply.send(state.share_start(PROJECT, INSTANCE, true));
        });
        launching
            .recv_timeout(LAUNCH_WAIT)
            .expect("provider launch must enter the gate");
        let old_output = fixture.provider.output_for_launch(0);
        old_output.lock().unwrap().candidate = Some(URL.into());
        let (drops_at_start, replacement) = mpsc::channel();
        *fixture.process.1.lock().unwrap() = Some(StartObservation {
            old_output: old_output.clone(),
            drops_at_start,
        });

        let restart = scope.spawn(|| state.instance_restart(PROJECT, INSTANCE));
        let start_while_gated = start_result.recv_timeout(Duration::from_secs(3));
        let released = release.send(());
        start.join().unwrap();
        restart.join().unwrap().expect("restart must succeed");

        released.expect("provider must still be gated when released");
        start_while_gated
            .expect("Restart must cancel Share Start while the provider is gated")
            .expect_err("Restart must reject the original Share Start");
        let drops = replacement
            .try_recv()
            .expect("replacement build must start");
        (old_output, drops)
    });

    wait_for("late tunnel cleanup", || {
        (old_output.lock().unwrap().drops > 0).then_some(())
    });
    assert_eq!(fixture.status(), ShareSnapshot::Off { origin: None });
    assert_eq!(
        state.project_detail(PROJECT).unwrap().instances[0].state,
        InstanceState::Running
    );
    fixture.detect_origin();
    assert_eq!(
        state
            .share_start(PROJECT, INSTANCE, false)
            .unwrap_err()
            .code,
        "share_consent_required"
    );
    assert_eq!(
        fixture.status(),
        ShareSnapshot::Off {
            origin: Some(ORIGIN.into())
        }
    );
    fixture.assert_one_launch();
    fixture.start();
    assert_eq!(fixture.provider.calls.lock().unwrap().len(), 2);
    let old_output = old_output.lock().unwrap();
    assert_eq!(old_output.drops, 1);
    assert_eq!(old_output.polls, 0);
    assert_eq!(old_output.candidate.as_deref(), Some(URL));
    assert_eq!(
        drops_at_replacement, 1,
        "replacement build started before the old tunnel was discarded"
    );
}

#[test]
fn project_stop_awaits_cleanup_of_a_gated_share_launch() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let state = &fixture.state;
    let (launching, release) = fixture.provider.gate_next_launch();

    std::thread::scope(|scope| {
        // Unwinding disconnects the provider gate before the scope joins.
        let release = release;
        let start = scope.spawn(|| state.share_start(PROJECT, INSTANCE, true));
        launching
            .recv_timeout(LAUNCH_WAIT)
            .expect("provider launch must enter the gate");
        let output = fixture.provider.output_for_launch(0);
        output.lock().unwrap().candidate = Some(URL.into());

        let stopped_output = output.clone();
        let (stop_reply, stop_result) = mpsc::channel();
        let stop = scope.spawn(move || {
            let result = state.project_stop(PROJECT);
            let drops = stopped_output.lock().unwrap().drops;
            stop_reply.send((result, drops)).unwrap();
        });
        wait_for("project Stop admission or reply", || {
            let stopping = state.views.lock().unwrap()[PROJECT].stopping;
            (stopping || stop.is_finished()).then_some(())
        });
        let stop_while_gated = stop_result.recv_timeout(Duration::from_millis(250));
        let released = release.send(());
        let started = start.join().unwrap();
        stop.join().unwrap();

        released.expect("provider must still be gated when released");
        assert!(
            started.is_err(),
            "project Stop must cancel Share Start: {started:?}"
        );
        wait_for("late tunnel cleanup", || {
            (output.lock().unwrap().drops > 0).then_some(())
        });
        assert_eq!(fixture.status(), ShareSnapshot::Off { origin: None });
        let detail = state.project_detail(PROJECT).unwrap();
        assert_eq!(detail.instances[0].state, InstanceState::Idle);
        assert_eq!(detail.instances[0].exit_code, Some(0));
        assert!(fixture.process.0.lock().unwrap().is_none());
        let output = output.lock().unwrap();
        assert_eq!(output.drops, 1);
        assert_eq!(output.polls, 0);
        assert_eq!(output.candidate.as_deref(), Some(URL));

        assert!(
            !matches!(stop_while_gated, Ok((Ok(()), _))),
            "project Stop acknowledged success before the gated provider could return and drop its tunnel: {stop_while_gated:?}"
        );
        let (stopped, drops_at_stop) = stop_while_gated.unwrap_or_else(|error| {
            assert_eq!(error, mpsc::RecvTimeoutError::Timeout);
            stop_result
                .try_recv()
                .expect("project Stop must reply after cleanup")
        });
        stopped.expect("project Stop must succeed after cleanup");
        assert_eq!(
            drops_at_stop, 1,
            "project Stop must await late tunnel cleanup"
        );
    });

    fixture.assert_one_launch();
}

#[test]
fn natural_exit_clears_live_link_and_drops_tunnel_once() {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let generation = fixture.start();
    let output = fixture.provider.output_for_launch(0);
    output.lock().unwrap().candidate = Some(URL.into());
    let live = wait_for("live preview before natural exit", || {
        match fixture.status() {
            ShareSnapshot::Starting { .. } => None,
            snapshot => Some(snapshot),
        }
    });
    assert_eq!(
        live,
        ShareSnapshot::Live {
            origin: ORIGIN.into(),
            generation,
            url: URL.into(),
        }
    );

    fixture.exit_build();
    assert_eq!(fixture.status(), ShareSnapshot::Off { origin: None });
    wait_for("live tunnel cleanup after natural exit", || {
        (output.lock().unwrap().drops > 0).then_some(())
    });
    assert_eq!(output.lock().unwrap().drops, 1);
    fixture.assert_one_launch();
}

#[test]
fn natural_exit_discards_pending_share_before_instance_start() {
    assert_natural_exit_cleanup_before(|state| state.instance_start(PROJECT, INSTANCE));
}

#[test]
fn natural_exit_discards_pending_share_before_project_run() {
    assert_natural_exit_cleanup_before(|state| state.project_run(PROJECT));
}

fn assert_natural_exit_cleanup_before(
    start_replacement: impl FnOnce(&AppState) -> Result<(), crate::CommandError> + Send,
) {
    let fixture = Fixture::new(None);
    fixture.detect_origin();
    let state = &fixture.state;
    let (launching, release) = fixture.provider.gate_next_launch();

    let drops_at_replacement = std::thread::scope(|scope| {
        // Unwinding disconnects the provider gate before the scope joins.
        let release = release;
        let (start_reply, start_result) = mpsc::channel();
        let start = scope.spawn(move || {
            let _ = start_reply.send(state.share_start(PROJECT, INSTANCE, true));
        });
        launching
            .recv_timeout(LAUNCH_WAIT)
            .expect("provider launch must enter the gate");
        let output = fixture.provider.output_for_launch(0);
        output.lock().unwrap().candidate = Some(URL.into());

        fixture.exit_build();
        assert_eq!(fixture.status(), ShareSnapshot::Off { origin: None });
        let start_while_gated = start_result.recv_timeout(Duration::from_secs(1));

        let (drops_at_start, replacement) = mpsc::channel();
        *fixture.process.1.lock().unwrap() = Some(StartObservation {
            old_output: output.clone(),
            drops_at_start,
        });
        let replace = scope.spawn(move || start_replacement(state));
        let replacement_while_gated = replacement.recv_timeout(Duration::from_millis(250));
        let released = release.send(());
        start.join().unwrap();
        replace.join().unwrap().expect("replacement must succeed");

        released.expect("provider must still be gated when released");
        let error = start_while_gated
            .expect("natural exit must cancel Share Start while the provider is gated")
            .expect_err("natural exit must reject the original Share Start");
        assert_eq!(error.code, "share_not_running");
        wait_for("late tunnel cleanup after natural exit", || {
            (output.lock().unwrap().drops > 0).then_some(())
        });
        assert_eq!(fixture.status(), ShareSnapshot::Off { origin: None });
        fixture.detect_origin();
        fixture.assert_one_launch();
        let output = output.lock().unwrap();
        assert_eq!(output.drops, 1);
        assert_eq!(output.polls, 0);
        assert_eq!(output.candidate.as_deref(), Some(URL));

        replacement_while_gated.unwrap_or_else(|error| {
            assert_eq!(error, mpsc::RecvTimeoutError::Timeout);
            replacement
                .try_recv()
                .expect("replacement build must start")
        })
    });

    assert_eq!(
        drops_at_replacement, 1,
        "replacement build started before the old tunnel was discarded"
    );
}
