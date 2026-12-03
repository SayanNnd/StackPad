#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use stackpad_app::AppState;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

struct InvalidationForwarder {
    stop: std::sync::mpsc::Sender<()>,
    join: std::sync::Mutex<Option<JoinHandle<()>>>,
}
impl InvalidationForwarder {
    fn finish(&self) {
        let _ = self.stop.send(());
        if let Ok(mut join) = self.join.lock()
            && let Some(join) = join.take()
        {
            let _ = join.join();
        }
    }
}
impl Drop for InvalidationForwarder {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Ok(join) = self.join.get_mut()
            && let Some(join) = join.take()
        {
            let _ = join.join();
        }
    }
}

#[tauri::command]
async fn projects_list(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::ProjectsSnapshot, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.projects_list())
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "store_unavailable".into(),
                message: "Projects are temporarily unavailable.".into(),
            })
        })
}

#[tauri::command]
async fn project_detail(
    project_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::ProjectDetail, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.project_detail(&project_id))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "store_unavailable".into(),
                message: "Projects are temporarily unavailable.".into(),
            })
        })
}

#[tauri::command]
async fn instance_logs(
    project_id: String,
    instance_id: String,
    search: String,
    errors_only: bool,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<stackpad_app::InstanceLogLine>, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_logs(&project_id, &instance_id, &search, errors_only)
    })
    .await
    .map_err(|_| log_error())?
}

fn log_error() -> stackpad_app::CommandError {
    stackpad_app::CommandError {
        code: "logs_unavailable".into(),
        message: "Logs are temporarily unavailable.".into(),
    }
}

#[tauri::command]
async fn instance_log_available(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<bool, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state
            .instance_log_path(&project_id, &instance_id)
            .map(|path| path.is_some())
    })
    .await
    .map_err(|_| log_error())?
}

#[tauri::command]
async fn clear_instance_logs(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.clear_instance_logs(&project_id, &instance_id)
    })
    .await
    .map_err(|_| log_error())?
}

#[tauri::command]
async fn open_instance_log(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = state
            .instance_log_path(&project_id, &instance_id)?
            .ok_or_else(log_error)?;
        tauri_plugin_opener::open_path(path, None::<&str>).map_err(|_| log_error())
    })
    .await
    .map_err(|_| log_error())?
}

#[tauri::command]
async fn instance_start(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.instance_start(&project_id, &instance_id))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "run_failed".into(),
                message: "The project could not be started.".into(),
            })
        })
}

#[tauri::command]
async fn instance_stop(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.instance_stop(&project_id, &instance_id))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "stop_failed".into(),
                message: "The project could not be stopped. Retry the operation.".into(),
            })
        })
}

#[tauri::command]
async fn add_project_pick_folder(
    window: tauri::WebviewWindow,
) -> Result<Option<stackpad_app::ProjectDraft>, stackpad_app::CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(folder) = window
            .dialog()
            .file()
            .set_parent(&window)
            .blocking_pick_folder()
        else {
            return Ok(None);
        };
        let folder = folder.into_path().map_err(|_| stackpad_app::CommandError {
            code: "folder_required".into(),
            message: "Choose an existing project folder.".into(),
        })?;
        stackpad_app::detect_project(&folder).map(Some)
    })
    .await
    .unwrap_or_else(|_| {
        Err(stackpad_app::CommandError {
            code: "detection_failed".into(),
            message: "Could not read project metadata. Check folder permissions and try again."
                .into(),
        })
    })
}

#[tauri::command]
async fn project_add(
    draft: stackpad_app::ProjectDraft,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<String, stackpad_app::AddProjectError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.project_add(&draft))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::AddProjectError {
                code: "store_unavailable".into(),
                message: "Projects are temporarily unavailable.".into(),
                fields: std::collections::BTreeMap::new(),
            })
        })
}

#[tauri::command]
async fn project_run(
    project_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.project_run(&project_id))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "run_failed".into(),
                message: "The project could not be started.".into(),
            })
        })
}

#[tauri::command]
async fn project_stop(
    project_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.project_stop(&project_id))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "stop_failed".into(),
                message: "The project could not be stopped. Retry the operation.".into(),
            })
        })
}

#[tauri::command]
async fn project_remove(
    project_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.project_remove(&project_id))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "store_unavailable".into(),
                message: "Projects are temporarily unavailable.".into(),
            })
        })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    match stackpad_core::process::run_cargo_terminal_helper(
        &std::env::args_os().skip(1).collect::<Vec<_>>(),
    ) {
        Ok(Some(code)) => std::process::exit(code as i32),
        Ok(None) => {}
        Err(_) => std::process::exit(1),
    }
    tauri::Builder::default()
        .setup(|app| {
            let appdata = std::env::var_os("APPDATA")
                .filter(|value| !value.is_empty())
                .ok_or("APPDATA is not set; StackPad requires a Windows user profile")?;
            let root = std::path::PathBuf::from(appdata).join("stackpad");
            std::fs::create_dir_all(&root)?;
            #[cfg(windows)]
            let backend: Arc<dyn stackpad_core::process::ProcessBackend> =
                Arc::from(stackpad_core::process::make_windows_cargo_terminal_backend(
                    std::env::current_exe()?,
                )?);
            #[cfg(not(windows))]
            let backend: Arc<dyn stackpad_core::process::ProcessBackend> =
                Arc::new(UnsupportedBackend);
            let state = Arc::new(AppState::with_backend(
                root.join("projects.json"),
                root.join("logs"),
                backend,
            ));
            let receiver = state.subscribe_invalidations();
            app.manage(state.clone());
            app.manage(Arc::new(AtomicBool::new(false)));
            let handle = app.handle().clone();
            let (stop, stopped) = std::sync::mpsc::channel();
            let join = thread::spawn(move || {
                loop {
                    match receiver.recv_timeout(std::time::Duration::from_millis(100)) {
                        Ok(()) => {
                            if handle
                                .emit_to(
                                    "main",
                                    "stackpad://app-event",
                                    serde_json::json!({"kind":"projectsInvalidated"}),
                                )
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            if stopped.try_recv().is_ok() {
                                break;
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
            app.manage(Arc::new(InvalidationForwarder {
                stop,
                join: std::sync::Mutex::new(Some(join)),
            }));
            Ok(())
        })
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            projects_list,
            project_detail,
            instance_logs,
            instance_log_available,
            clear_instance_logs,
            open_instance_log,
            instance_start,
            instance_stop,
            add_project_pick_folder,
            project_add,
            project_run,
            project_stop,
            project_remove
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let closing = window.state::<Arc<AtomicBool>>().inner().clone();
                if closing.swap(true, Ordering::AcqRel) {
                    return;
                }
                let state = window.state::<Arc<AppState>>().inner().clone();
                let forwarder = window.state::<Arc<InvalidationForwarder>>().inner().clone();
                let app = window.app_handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if state.shutdown().is_ok() {
                        forwarder.finish();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.destroy();
                        }
                    } else {
                        closing.store(false, Ordering::Release);
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.emit("stackpad://shutdown-error", ());
                        }
                    }
                });
            }
        })
        .run(tauri::generate_context!())?;
    Ok(())
}

#[cfg(not(windows))]
struct UnsupportedBackend;
#[cfg(not(windows))]
impl stackpad_core::process::ProcessBackend for UnsupportedBackend {
    fn start(
        &self,
        _: &stackpad_core::model::Instance,
        _: std::sync::mpsc::Sender<stackpad_core::process::ProcessEvent>,
    ) -> Result<Box<dyn stackpad_core::process::ProcessHandle>, stackpad_core::process::ProcessError>
    {
        Err(stackpad_core::process::ProcessError::RunEnded)
    }
    fn stop(
        &self,
        _: &dyn stackpad_core::process::ProcessHandle,
    ) -> Result<(), stackpad_core::process::ProcessError> {
        Err(stackpad_core::process::ProcessError::RunEnded)
    }
    fn stop_all(&self) -> Result<(), stackpad_core::process::ProcessError> {
        Ok(())
    }
    fn sample_metrics(
        &self,
        _: &dyn stackpad_core::process::ProcessHandle,
    ) -> Result<stackpad_core::model::ProcessMetrics, stackpad_core::process::ProcessError> {
        Err(stackpad_core::process::ProcessError::RunEnded)
    }
}
