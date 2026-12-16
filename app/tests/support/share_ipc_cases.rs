use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

use serde_json::{Value, json};
use stackpad_app::AppState;
use stackpad_core::{
    model::{Command, DetectedStack, Instance, InstanceId, ProcessMetrics, Project, ProjectId},
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
    store::ProjectStore,
};
use tauri::{
    WebviewWindow, WebviewWindowBuilder,
    ipc::{CallbackFn, InvokeBody},
    test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets},
    webview::InvokeRequest,
};

const PROJECT: &str = "first-project";
const INSTANCE: &str = "first-instance";
const OTHER_PROJECT: &str = "second-project";
const OTHER_INSTANCE: &str = "second-instance";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("stackpad-share-ipc-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create IPC test directory: {error}"),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct NoProcesses;

impl ProcessBackend for NoProcesses {
    fn start(
        &self,
        _: &Instance,
        _: mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        panic!("share IPC must not start a build")
    }

    fn stop(&self, _: &dyn ProcessHandle) -> Result<(), ProcessError> {
        panic!("share IPC must not stop a build")
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        Ok(())
    }

    fn sample_metrics(&self, _: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        Err(ProcessError::MetricsUnavailable)
    }
}

fn with_saved_instances(test: impl FnOnce(&WebviewWindow<MockRuntime>)) {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    let mut store = ProjectStore::open(store_path.clone());
    for (project, instance) in [(PROJECT, INSTANCE), (OTHER_PROJECT, OTHER_INSTANCE)] {
        let root = temp.0.join(project);
        fs::create_dir(&root).unwrap();
        store
            .add_metadata(&Project {
                id: ProjectId::new(project.into()).unwrap(),
                name: project.into(),
                root,
                instances: vec![Instance {
                    id: InstanceId::new(instance.into()).unwrap(),
                    name: instance.into(),
                    working_dir: PathBuf::from("."),
                    stack: DetectedStack::Node,
                    command: Command {
                        executable: PathBuf::from("synthetic-test-command"),
                        args: Vec::new(),
                    },
                    flags: Vec::new(),
                    environment: Default::default(),
                    manual_url: Some("http://127.0.0.1:4173".into()),
                }],
                last_run: None,
            })
            .unwrap();
    }

    let app = mock_builder()
        .manage(Arc::new(AppState::with_backend(
            store_path,
            temp.0.join("logs"),
            Arc::new(NoProcesses),
        )))
        .invoke_handler(super::invoke_handler())
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    test(&window);
}

fn invoke(window: &WebviewWindow<MockRuntime>, command: &str, body: Value) -> Result<Value, Value> {
    get_ipc_response(
        window,
        InvokeRequest {
            cmd: command.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "http://tauri.localhost".parse().unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        },
    )
    .map(|body| body.deserialize().expect("share response must be JSON"))
}

fn request(command: &str, project: &str, instance: &str) -> Value {
    let mut body = json!({ "projectId": project, "instanceId": instance });
    if command == "share_start" {
        body["consent"] = json!(true);
        body["startGuard"] = json!("test-start-guard");
    }
    if command == "share_stop" {
        body["expectedGeneration"] = json!(1);
    }
    body
}

#[test]
fn share_status_is_off_without_a_url_for_a_saved_inactive_instance() {
    with_saved_instances(|window| {
        let command = "share_status";
        assert_eq!(
            invoke(window, command, request(command, PROJECT, INSTANCE)),
            Ok(json!({ "status": "off", "origin": null, "startGuard": null }))
        );
    });
}

#[test]
fn share_stop_is_idempotently_off_for_a_saved_inactive_instance() {
    with_saved_instances(|window| {
        let command = "share_stop";
        for attempt in 1..=2 {
            assert_eq!(
                invoke(window, command, request(command, PROJECT, INSTANCE)),
                Ok(json!({ "status": "off", "origin": null })),
                "stop attempt {attempt}"
            );
        }
    });
}

#[test]
fn share_start_rejects_false_consent_with_a_sanitized_error() {
    with_saved_instances(|window| {
        assert_eq!(
            invoke(
                window,
                "share_start",
                json!({
                    "projectId": PROJECT,
                    "instanceId": INSTANCE,
                    "consent": false,
                    "startGuard": "test-start-guard"
                })
            ),
            Err(json!({
                "code": "share_consent_required",
                "message": "Confirm that anyone with the link can access the build."
            }))
        );
    });
}

#[test]
fn share_start_with_consent_rejects_an_inactive_instance() {
    with_saved_instances(|window| {
        let command = "share_start";
        assert_eq!(
            invoke(window, command, request(command, PROJECT, INSTANCE)),
            Err(json!({
                "code": "share_not_running",
                "message": "Start the instance before sharing its build."
            }))
        );
    });
}

#[test]
fn share_ipc_rejects_invalid_ids_and_mismatched_saved_targets() {
    with_saved_instances(|window| {
        for command in ["share_status", "share_start", "share_stop"] {
            for (project, instance, code, message) in [
                ("", INSTANCE, "invalid_request", "Request is invalid."),
                (PROJECT, "", "invalid_request", "Request is invalid."),
                (
                    "missing-project",
                    INSTANCE,
                    "project_not_found",
                    "Project was not found.",
                ),
                (
                    PROJECT,
                    OTHER_INSTANCE,
                    "instance_not_found",
                    "Projects are temporarily unavailable.",
                ),
            ] {
                assert_eq!(
                    invoke(window, command, request(command, project, instance)),
                    Err(json!({ "code": code, "message": message })),
                    "{command} for project {project:?}, instance {instance:?}"
                );
            }
        }
    });
}

#[test]
fn share_ipc_rejects_missing_and_wrong_argument_types() {
    with_saved_instances(|window| {
        let mut failures = Vec::new();
        for command in ["share_status", "share_start", "share_stop"] {
            let valid = request(command, PROJECT, INSTANCE);
            for key in valid.as_object().unwrap().keys() {
                let mut missing = valid.clone();
                missing.as_object_mut().unwrap().remove(key);
                let mut wrong_type = valid.clone();
                wrong_type[key] = if key == "expectedGeneration" {
                    json!(-1)
                } else {
                    json!(42)
                };
                for (case, body) in [("missing", missing), ("wrong type", wrong_type)] {
                    let prefix = format!("invalid args `{key}` for command `{command}`:");
                    match invoke(window, command, body) {
                        Err(error)
                            if error.as_str().is_some_and(|text| text.starts_with(&prefix)) => {}
                        result => failures.push(format!(
                            "{command} with {case} {key}: {}",
                            match result {
                                Ok(value) => format!("accepted {value}"),
                                Err(error) => error.to_string(),
                            }
                        )),
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}
