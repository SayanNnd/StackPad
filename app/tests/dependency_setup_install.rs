use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
};

use stackpad_app::{
    AppState, DependencySetupOutcome, DependencySetupStep, DraftStack, InstanceDraft, ProjectDraft,
};
use stackpad_core::{
    model::{Instance, InstanceId, ProcessExit, ProcessExitCause, ProcessMetrics},
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-dependency-install-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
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

struct Handle;
impl ProcessHandle for Handle {}

#[derive(Default)]
struct FakeBackend {
    starts: Mutex<Vec<Instance>>,
    write_lockfile: bool,
}

impl ProcessBackend for FakeBackend {
    fn start(
        &self,
        instance: &Instance,
        events: mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        self.starts.lock().unwrap().push(instance.clone());
        if self.write_lockfile {
            fs::write(
                instance.working_dir.join("package-lock.json"),
                b"synthetic package lock",
            )
            .unwrap();
        }
        let code = if instance.working_dir.ends_with("bad") {
            17
        } else {
            0
        };
        events
            .send(ProcessEvent::Exited {
                instance_id: instance.id.clone(),
                exit: ProcessExit {
                    code,
                    forced: false,
                    cause: ProcessExitCause::Unrequested,
                },
            })
            .map_err(|_| ProcessError::RunEnded)?;
        Ok(Box::new(Handle))
    }

    fn stop(&self, _: &dyn ProcessHandle) -> Result<(), ProcessError> {
        Ok(())
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        Ok(())
    }

    fn sample_metrics(&self, _: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        Ok(ProcessMetrics {
            cpu_percent: None,
            working_set_bytes: 0,
        })
    }
}

fn app(temp: &TempDir, backend: Arc<dyn ProcessBackend>) -> AppState {
    AppState::with_backend(
        temp.path().join("projects.json"),
        temp.path().join("logs"),
        backend,
    )
}

fn draft(root: &Path) -> ProjectDraft {
    let instances = ["good", "bad"]
        .into_iter()
        .map(|name| {
            let folder = root.join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(
                folder.join("package.json"),
                r#"{"dependencies":{"vite":"*"},"scripts":{"dev":"vite"}}"#,
            )
            .unwrap();
            InstanceDraft {
                name: name.into(),
                working_dir: folder,
                executable: "npm".into(),
                args: vec!["run".into(), "dev".into()],
                stack: DraftStack::Vite,
                selected: true,
                edited_command: None,
            }
        })
        .collect();
    ProjectDraft {
        folder: root.into(),
        instances,
    }
}

fn assert_outcome(outcome: &DependencySetupOutcome, step: &DependencySetupStep, succeeded: bool) {
    assert_eq!(&outcome.step, step);
    assert_eq!(outcome.succeeded, succeeded);
}

#[test]
fn install_reports_each_exit_and_retry_runs_only_failed_approved_step() {
    let temp = TempDir::new();
    let root = temp.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let draft = draft(&root);
    let backend = Arc::new(FakeBackend::default());
    let state = app(&temp, backend.clone());
    let plan = state.dependency_setup_preview(&draft).unwrap();

    assert!(backend.starts.lock().unwrap().is_empty());
    state.project_add(&draft).unwrap();
    assert!(
        backend.starts.lock().unwrap().is_empty(),
        "saving without install must not launch commands"
    );

    let first = state.dependency_setup_install(&draft, &plan).unwrap();
    assert_eq!(first.len(), 2);
    assert_outcome(&first[0], &plan[0], true);
    assert_outcome(&first[1], &plan[1], false);
    assert_eq!(backend.starts.lock().unwrap().len(), 2);

    let retry = state
        .dependency_setup_install(&draft, std::slice::from_ref(&first[1].step))
        .unwrap();
    assert_eq!(retry.len(), 1);
    assert_outcome(&retry[0], &plan[1], false);
    assert_eq!(
        backend.starts.lock().unwrap().len(),
        3,
        "retry must not rerun the successful command"
    );

    let starts = backend.starts.lock().unwrap();
    assert_eq!(starts[0].working_dir, plan[0].working_dir);
    assert_eq!(starts[0].command.executable, plan[0].executable);
    assert_eq!(starts[0].command.args, plan[0].args);
    assert_eq!(starts[0].environment, BTreeMap::new());
    assert_eq!(starts[1].working_dir, plan[1].working_dir);
    assert_eq!(starts[2].working_dir, plan[1].working_dir);
    assert_eq!(state.projects_list().unwrap().total_count, 1);
}

#[test]
fn tampered_duplicate_and_stale_approved_steps_are_rejected_before_launch() {
    let temp = TempDir::new();
    let root = temp.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let draft = draft(&root);
    let backend = Arc::new(FakeBackend::default());
    let state = app(&temp, backend.clone());
    let plan = state.dependency_setup_preview(&draft).unwrap();
    let mut tampered = plan[0].clone();
    tampered.working_dir = root.clone();
    assert!(state.dependency_setup_install(&draft, &[tampered]).is_err());
    assert!(
        state
            .dependency_setup_install(&draft, &[plan[0].clone(), plan[0].clone()])
            .is_err()
    );
    fs::remove_file(plan[0].working_dir.join("package.json")).unwrap();
    assert!(
        state
            .dependency_setup_install(&draft, std::slice::from_ref(&plan[0]))
            .is_err()
    );
    assert!(backend.starts.lock().unwrap().is_empty());
}

#[test]
fn install_does_not_save_project_automatically() {
    let temp = TempDir::new();
    let root = temp.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let draft = draft(&root);
    let backend = Arc::new(FakeBackend::default());
    let state = app(&temp, backend);
    let plan = state.dependency_setup_preview(&draft).unwrap();

    state.dependency_setup_install(&draft, &plan).unwrap();

    assert_eq!(state.projects_list().unwrap().total_count, 0);
}

#[test]
fn successful_first_lockless_install_does_not_invalidate_other_approved_steps() {
    let temp = TempDir::new();
    let root = temp.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let mut draft = draft(&root);
    let second_folder = root.join("second-success");
    fs::rename(root.join("bad"), &second_folder).unwrap();
    draft.instances[1].working_dir = second_folder;
    let backend = Arc::new(FakeBackend {
        write_lockfile: true,
        ..FakeBackend::default()
    });
    let state = app(&temp, backend.clone());
    let approved = state.dependency_setup_preview(&draft).unwrap();
    assert_eq!(approved.len(), 2);

    let first = state
        .dependency_setup_install(&draft, std::slice::from_ref(&approved[0]))
        .unwrap();
    assert_outcome(&first[0], &approved[0], true);
    assert!(approved[0].working_dir.join("package-lock.json").is_file());

    let second = state
        .dependency_setup_install(&draft, std::slice::from_ref(&approved[1]))
        .unwrap();
    assert_eq!(second.len(), 1);
    assert_outcome(&second[0], &approved[1], true);
    assert_eq!(backend.starts.lock().unwrap().len(), 2);
}

#[test]
fn changed_dependency_inputs_allow_reinstall_of_same_approved_step() {
    let temp = TempDir::new();
    let root = temp.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let folder = root.join("good");
    fs::create_dir_all(&folder).unwrap();
    let manifest = folder.join("package.json");
    fs::write(
        &manifest,
        r#"{"dependencies":{"vite":"^1.0.0"},"scripts":{"dev":"vite"}}"#,
    )
    .unwrap();
    let draft = ProjectDraft {
        folder: root,
        instances: vec![InstanceDraft {
            name: "good".into(),
            working_dir: folder,
            executable: "npm".into(),
            args: vec!["run".into(), "dev".into()],
            stack: DraftStack::Vite,
            selected: true,
            edited_command: None,
        }],
    };
    let backend = Arc::new(FakeBackend::default());
    let state = app(&temp, backend.clone());
    let first_plan = state.dependency_setup_preview(&draft).unwrap();
    state.dependency_setup_install(&draft, &first_plan).unwrap();

    fs::write(
        &manifest,
        r#"{"dependencies":{"vite":"^2.0.0"},"scripts":{"dev":"vite"}}"#,
    )
    .unwrap();
    let refreshed_plan = state.dependency_setup_preview(&draft).unwrap();
    assert_eq!(refreshed_plan, first_plan);
    state
        .dependency_setup_install(&draft, &refreshed_plan)
        .unwrap();

    assert_eq!(
        backend.starts.lock().unwrap().len(),
        2,
        "changed package inputs must not reuse the prior success"
    );
}

#[derive(Default)]
struct WaitingBackend {
    started: Mutex<Option<mpsc::Sender<String>>>,
    active: Mutex<Option<(InstanceId, mpsc::Sender<ProcessEvent>)>>,
    starts: Mutex<Vec<String>>,
    stopped: Mutex<Vec<String>>,
    stop_all_calls: Mutex<usize>,
}

struct WaitingHandle;
impl ProcessHandle for WaitingHandle {}

impl ProcessBackend for WaitingBackend {
    fn start(
        &self,
        instance: &Instance,
        events: mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        self.starts
            .lock()
            .unwrap()
            .push(instance.working_dir.display().to_string());
        self.active
            .lock()
            .unwrap()
            .replace((instance.id.clone(), events));
        if let Some(started) = self.started.lock().unwrap().as_ref() {
            started
                .send(instance.working_dir.display().to_string())
                .unwrap();
        }
        Ok(Box::new(WaitingHandle))
    }

    fn stop(&self, _: &dyn ProcessHandle) -> Result<(), ProcessError> {
        let (id, events) = self.active.lock().unwrap().take().unwrap();
        self.stopped.lock().unwrap().push(id.to_string());
        events
            .send(ProcessEvent::Exited {
                instance_id: id,
                exit: ProcessExit {
                    code: 1,
                    forced: false,
                    cause: ProcessExitCause::RequestedStop,
                },
            })
            .map_err(|_| ProcessError::RunEnded)
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        *self.stop_all_calls.lock().unwrap() += 1;
        Ok(())
    }

    fn sample_metrics(&self, _: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        Ok(ProcessMetrics {
            cpu_percent: None,
            working_set_bytes: 0,
        })
    }
}

#[test]
fn shutdown_cancels_active_install_and_does_not_start_next_step_or_save() {
    let temp = TempDir::new();
    let root = temp.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let draft = draft(&root);
    let (started_tx, started_rx) = mpsc::channel();
    let backend = Arc::new(WaitingBackend {
        started: Mutex::new(Some(started_tx)),
        ..WaitingBackend::default()
    });
    let state = Arc::new(app(&temp, backend.clone()));
    let plan = state.dependency_setup_preview(&draft).unwrap();
    let install_state = state.clone();
    let install = std::thread::spawn(move || install_state.dependency_setup_install(&draft, &plan));

    let started = started_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    assert_eq!(
        fs::canonicalize(started).unwrap(),
        fs::canonicalize(root.join("good")).unwrap()
    );
    let idle_shutdown = state.shutdown_if_idle().unwrap();
    if !idle_shutdown {
        state.shutdown().unwrap();
    }
    assert!(install.join().unwrap().is_err());
    assert!(
        !idle_shutdown,
        "active dependency setup must prevent idle shutdown"
    );
    assert_eq!(backend.starts.lock().unwrap().len(), 1);
    assert_eq!(backend.stopped.lock().unwrap().len(), 1);
    assert_eq!(*backend.stop_all_calls.lock().unwrap(), 0);
    assert_eq!(
        backend.active.lock().unwrap().as_ref().map(|(id, _)| id),
        None
    );
    assert_eq!(state.projects_list().unwrap().total_count, 0);
}
