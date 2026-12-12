use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
};

use stackpad_app::{AppState, SettingsCommand};
use stackpad_core::{
    model::{Command, DetectedStack, Instance, InstanceId, ProcessMetrics, Project, ProjectId},
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
    store::ProjectStore,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("stackpad-settings-{}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn seed(path: PathBuf, instances: Vec<Instance>) {
    let mut store = ProjectStore::open(path);
    store
        .add_metadata(&Project {
            id: ProjectId::new("project".into()).unwrap(),
            name: "Project".into(),
            root: PathBuf::from("."),
            instances,
            last_run: None,
        })
        .unwrap();
}

struct Handle(String);
impl ProcessHandle for Handle {}

#[derive(Default)]
struct FakeBackend {
    active: Mutex<BTreeMap<String, mpsc::Sender<ProcessEvent>>>,
    starts: Mutex<Vec<Instance>>,
    stops: Mutex<Vec<String>>,
    events: Mutex<Vec<String>>,
    fail_start: Mutex<bool>,
    fail_stop: Mutex<bool>,
}

impl ProcessBackend for FakeBackend {
    fn start(
        &self,
        instance: &Instance,
        events: mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        let id = instance.id.as_str().to_owned();
        self.events.lock().unwrap().push(format!("start:{id}"));
        if std::mem::take(&mut *self.fail_start.lock().unwrap()) {
            return Err(ProcessError::Launch(std::io::Error::other(
                "synthetic start failure",
            )));
        }
        self.starts.lock().unwrap().push(instance.clone());
        self.active.lock().unwrap().insert(id.clone(), events);
        Ok(Box::new(Handle(id)))
    }

    fn stop(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError> {
        let handle = run as *const dyn ProcessHandle as *const Handle;
        // The backend only receives handles it created.
        let id = unsafe { &*handle }.0.clone();
        self.events.lock().unwrap().push(format!("stop:{id}"));
        self.stops.lock().unwrap().push(id.clone());
        if *self.fail_stop.lock().unwrap() {
            return Err(ProcessError::Stop(std::io::Error::other(
                "synthetic stop failure",
            )));
        }
        if let Some(events) = self.active.lock().unwrap().remove(&id) {
            events
                .send(ProcessEvent::Exited {
                    instance_id: InstanceId::new(id).unwrap(),
                    exit: stackpad_core::model::ProcessExit {
                        code: 0,
                        forced: false,
                        cause: stackpad_core::model::ProcessExitCause::RequestedStop,
                    },
                })
                .map_err(|_| ProcessError::RunEnded)?;
        }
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

fn instance() -> Instance {
    Instance {
        id: InstanceId::new("instance".into()).unwrap(),
        name: "Instance".into(),
        working_dir: PathBuf::from("."),
        stack: DetectedStack::Node,
        command: Command {
            executable: PathBuf::from("old-command"),
            args: vec!["old arg".into()],
        },
        flags: vec!["--old".into()],
        environment: Default::default(),
        manual_url: None,
    }
}

#[test]
fn settings_round_trip_and_unchanged_save_is_saved_only() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    seed(store_path.clone(), vec![instance()]);
    let state = AppState::open(store_path);
    let original = state.instance_settings_get("project", "instance").unwrap();
    assert_eq!(original.command.args, ["old arg"]);

    let result = state
        .instance_settings_save("project", "instance", original.clone())
        .unwrap();
    assert!(matches!(
        result,
        stackpad_app::InstanceSettingsSaveResult::SavedOnly
    ));
    assert_eq!(
        state.instance_settings_get("project", "instance").unwrap(),
        original
    );
}

#[test]
fn settings_save_rejects_a_stale_editor_baseline_and_accepts_a_fresh_one() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    seed(store_path.clone(), vec![instance()]);
    let editor = AppState::open(store_path.clone());
    let peer = AppState::open(store_path.clone());
    let baseline = editor.instance_settings_get("project", "instance").unwrap();

    let mut peer_settings = peer.instance_settings_get("project", "instance").unwrap();
    peer_settings.flags = vec!["--peer".into()];
    peer.instance_settings_save("project", "instance", peer_settings.clone())
        .unwrap();

    let mut stale_edit = baseline.clone();
    stale_edit.manual_url = Some("http://localhost:4321".into());
    let outcome =
        editor.instance_settings_save_with_baseline("project", "instance", stale_edit, baseline);
    let saved = AppState::open(store_path);
    let fresh = saved.instance_settings_get("project", "instance").unwrap();
    assert_eq!(
        (outcome.err().map(|error| error.code), &fresh),
        (Some("instance_settings_stale".into()), &peer_settings)
    );

    let mut updated = fresh.clone();
    updated.manual_url = Some("http://localhost:4321".into());
    editor
        .instance_settings_save_with_baseline("project", "instance", updated.clone(), fresh)
        .unwrap();
    assert_eq!(
        saved.instance_settings_get("project", "instance").unwrap(),
        updated
    );
}

#[test]
fn invalid_settings_are_rejected_before_runtime_changes() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    seed(store_path.clone(), vec![instance()]);
    let state = AppState::open(store_path);
    let mut settings = state.instance_settings_get("project", "instance").unwrap();
    settings.command.executable = PathBuf::new();
    assert!(
        state
            .instance_settings_save("project", "instance", settings)
            .is_err()
    );
}

#[test]
fn malformed_url_and_changed_working_directory_are_rejected() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    seed(store_path.clone(), vec![instance()]);
    let state = AppState::open(store_path);
    let original = state.instance_settings_get("project", "instance").unwrap();

    let mut malformed_url = original.clone();
    malformed_url.manual_url = Some("http://bad[host".into());
    assert!(
        state
            .instance_settings_save("project", "instance", malformed_url)
            .is_err()
    );
    let mut malformed_path = original.clone();
    malformed_path.working_directory = PathBuf::from("relative/nonexistent");
    assert!(
        state
            .instance_settings_save("project", "instance", malformed_path)
            .is_err()
    );
    assert_eq!(
        state.instance_settings_get("project", "instance").unwrap(),
        original
    );
}

#[test]
fn unchanged_legacy_working_directory_and_empty_literal_arguments_are_valid() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    seed(store_path.clone(), vec![instance()]);
    let state = AppState::open(store_path);
    let mut settings = state.instance_settings_get("project", "instance").unwrap();
    settings.command.args.clear();
    assert!(matches!(
        state
            .instance_settings_save("project", "instance", settings.clone())
            .unwrap(),
        stackpad_app::InstanceSettingsSaveResult::SavedOnly
    ));
    assert_eq!(
        state.instance_settings_get("project", "instance").unwrap(),
        settings
    );
}

#[test]
fn locked_vault_after_external_override_keeps_running_target_and_preserves_override() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    let backend = Arc::new(FakeBackend::default());
    seed(store_path.clone(), vec![instance()]);
    let state = AppState::with_backend(store_path.clone(), temp.0.join("logs"), backend.clone());
    state.instance_start("project", "instance").unwrap();

    let mut store = ProjectStore::open(store_path.clone());
    store.unlock("synthetic test passphrase").unwrap();
    let mut project = store.list_unlocked().unwrap().remove(0);
    project.instances[0]
        .environment
        .insert("SYNTHETIC_KEY".into(), "synthetic-secret-value".into());
    store.update(&project).unwrap();
    store.lock();

    let mut settings = state.instance_settings_get("project", "instance").unwrap();
    settings.flags = vec!["--saved-while-locked".into()];
    assert!(matches!(
        state
            .instance_settings_save("project", "instance", settings.clone())
            .unwrap(),
        stackpad_app::InstanceSettingsSaveResult::SavedButRuntimeError { stage, .. }
            if stage == "preflight"
    ));
    assert_eq!(backend.starts.lock().unwrap().len(), 1);
    assert!(backend.stops.lock().unwrap().is_empty());
    assert!(backend.active.lock().unwrap().contains_key("instance"));
    assert_eq!(
        AppState::open(store_path.clone())
            .instance_settings_get("project", "instance")
            .unwrap(),
        settings
    );

    store.unlock("synthetic test passphrase").unwrap();
    let reloaded = store.list_unlocked().unwrap().remove(0);
    assert_eq!(
        reloaded.instances[0].environment.get("SYNTHETIC_KEY"),
        Some(&"synthetic-secret-value".to_owned())
    );
}

#[test]
fn editing_idle_target_does_not_start_it_when_sibling_is_active() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    let mut sibling = instance();
    sibling.id = InstanceId::new("sibling".into()).unwrap();
    let backend = Arc::new(FakeBackend::default());
    seed(store_path.clone(), vec![instance(), sibling]);
    let state = AppState::with_backend(store_path, temp.0.join("logs"), backend.clone());

    state.instance_start("project", "sibling").unwrap();
    let mut settings = state.instance_settings_get("project", "instance").unwrap();
    settings.flags = vec!["--new".into()];
    assert!(matches!(
        state
            .instance_settings_save("project", "instance", settings)
            .unwrap(),
        stackpad_app::InstanceSettingsSaveResult::SavedOnly
    ));

    assert_eq!(
        backend
            .starts
            .lock()
            .unwrap()
            .iter()
            .map(|run| run.id.as_str())
            .collect::<Vec<_>>(),
        ["sibling"]
    );
    assert!(backend.stops.lock().unwrap().is_empty());
}

#[test]
fn saving_running_instance_stops_then_restarts_with_persisted_literal_settings() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    let cwd = temp.0.clone();
    let mut sibling = instance();
    sibling.id = InstanceId::new("sibling".into()).unwrap();
    let backend = Arc::new(FakeBackend::default());
    seed(store_path.clone(), vec![instance(), sibling]);
    let state = AppState::with_backend(store_path.clone(), temp.0.join("logs"), backend.clone());
    state.instance_start("project", "instance").unwrap();
    state.instance_start("project", "sibling").unwrap();
    let mut settings = state.instance_settings_get("project", "instance").unwrap();
    settings.command = SettingsCommand {
        executable: PathBuf::from("new-command"),
        args: vec!["two words".into(), "--literal=$VALUE".into()],
    };
    settings.working_directory = cwd.clone();
    settings.flags = vec!["--host=127.0.0.1".into(), "--port".into(), "0".into()];
    settings.manual_url = Some("http://localhost:4321".into());

    assert!(matches!(
        state
            .instance_settings_save("project", "instance", settings.clone())
            .unwrap(),
        stackpad_app::InstanceSettingsSaveResult::Restarted
    ));
    assert_eq!(
        &backend.events.lock().unwrap()[2..],
        ["stop:instance", "start:instance"]
    );
    assert_eq!(backend.stops.lock().unwrap().as_slice(), ["instance"]);
    let starts = backend.starts.lock().unwrap();
    assert_eq!(starts.len(), 3);
    let replacement = starts.last().unwrap();
    assert_eq!(replacement.command.args, ["two words", "--literal=$VALUE"]);
    assert_eq!(replacement.working_dir, cwd);
    assert_eq!(replacement.flags, settings.flags);
    assert_eq!(replacement.manual_url, settings.manual_url);
    let reloaded = AppState::open(store_path)
        .instance_settings_get("project", "instance")
        .unwrap();
    assert_eq!(reloaded, settings);
    assert!(backend.active.lock().unwrap().contains_key("sibling"));
}

#[test]
fn stop_failure_keeps_saved_settings_and_does_not_start_replacement() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    let backend = Arc::new(FakeBackend::default());
    seed(store_path.clone(), vec![instance()]);
    let state = AppState::with_backend(store_path.clone(), temp.0.join("logs"), backend.clone());
    state.instance_start("project", "instance").unwrap();
    *backend.fail_stop.lock().unwrap() = true;
    let mut settings = state.instance_settings_get("project", "instance").unwrap();
    settings.flags = vec!["--saved".into()];

    assert!(matches!(
        state
            .instance_settings_save("project", "instance", settings.clone())
            .unwrap(),
        stackpad_app::InstanceSettingsSaveResult::SavedButRuntimeError { stage, .. }
            if stage == "stop"
    ));
    assert_eq!(backend.starts.lock().unwrap().len(), 1);
    assert_eq!(
        AppState::open(store_path)
            .instance_settings_get("project", "instance")
            .unwrap(),
        settings
    );
}

#[test]
fn start_failure_saves_settings_and_retry_uses_saved_literal_arguments() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    let backend = Arc::new(FakeBackend::default());
    seed(store_path.clone(), vec![instance()]);
    let state = AppState::with_backend(store_path.clone(), temp.0.join("logs"), backend.clone());
    state.instance_start("project", "instance").unwrap();
    *backend.fail_start.lock().unwrap() = true;
    let mut settings = state.instance_settings_get("project", "instance").unwrap();
    settings.command.args = vec!["literal value".into(), "--raw=$TOKEN".into()];

    assert!(matches!(
        state
            .instance_settings_save("project", "instance", settings.clone())
            .unwrap(),
        stackpad_app::InstanceSettingsSaveResult::SavedButRuntimeError { stage, .. }
            if stage == "start"
    ));
    assert_eq!(
        AppState::open(store_path.clone())
            .instance_settings_get("project", "instance")
            .unwrap(),
        settings
    );
    state.instance_start("project", "instance").unwrap();
    assert_eq!(
        backend.starts.lock().unwrap().last().unwrap().command.args,
        ["literal value", "--raw=$TOKEN"]
    );
}
