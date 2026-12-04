#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use stackpad_app::AppState;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

fn discover_expo(port: u16) -> Option<String> {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(2);
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
    };
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, remaining()?).ok()?;
    stream.set_write_timeout(Some(remaining()?)).ok()?;
    stream.write_all(format!("GET /_expo/open?platform=android&runtime=expo HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut response = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        stream.set_read_timeout(Some(remaining()?)).ok()?;
        let count = stream.read(&mut buffer).ok()?;
        if count == 0 {
            break;
        }
        if response.len() + count > 65536 {
            return None;
        }
        response.extend_from_slice(&buffer[..count]);
    }
    let separator = response.windows(4).position(|part| part == b"\r\n\r\n")?;
    let headers = std::str::from_utf8(&response[..separator]).ok()?;
    let mut lines = headers.split("\r\n");
    let status = lines.next()?;
    if !status.starts_with("HTTP/1.0 200 ") && !status.starts_with("HTTP/1.1 200 ") {
        return None;
    }
    let mut json = false;
    let mut length = None;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-type") {
            json = value
                .split(';')
                .next()?
                .trim()
                .eq_ignore_ascii_case("application/json");
        } else if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() {
                return None;
            }
            length = Some(value.parse::<usize>().ok()?);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return None;
        }
    }
    let body = &response[separator + 4..];
    if !json || length.is_some_and(|expected| expected != body.len()) {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    if value.get("runtime")?.as_str()? != "expo" {
        return None;
    }
    Some(value.get("url")?.as_str()?.to_owned())
}

struct InvalidationForwarder {
    stop: std::sync::mpsc::Sender<()>,
    join: std::sync::Mutex<Option<JoinHandle<()>>>,
}
#[derive(Default)]
struct CloseHandshake {
    ready: AtomicBool,
    next_id: AtomicU64,
    pending: std::sync::Mutex<Option<(String, bool)>>,
}

fn vault_ipc_error() -> stackpad_app::CommandError {
    stackpad_app::CommandError {
        code: "store_unavailable".into(),
        message: "Projects are temporarily unavailable.".into(),
    }
}

#[tauri::command]
async fn vault_get_state(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::VaultState, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.vault_get_state())
        .await
        .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn vault_unlock(
    passphrase: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::VaultState, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.vault_unlock(passphrase))
        .await
        .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn vault_lock(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::VaultState, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.vault_lock())
        .await
        .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn instance_environment_list(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<String>, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_environment_list(&project_id, &instance_id)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn instance_environment_reveal(
    project_id: String,
    instance_id: String,
    key: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<String, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_environment_reveal(&project_id, &instance_id, &key)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum EnvironmentChangeInput {
    Set { key: String, value: String },
    Remove { key: String },
}

#[tauri::command]
async fn instance_environment_save(
    project_id: String,
    instance_id: String,
    changes: Vec<EnvironmentChangeInput>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let changes: Vec<_> = changes
        .into_iter()
        .map(|change| match change {
            EnvironmentChangeInput::Set { key, value } => {
                stackpad_core::store::EnvironmentChange::Set { key, value }
            }
            EnvironmentChangeInput::Remove { key } => {
                stackpad_core::store::EnvironmentChange::Remove { key }
            }
        })
        .collect();
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_environment_save(&project_id, &instance_id, &changes)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
fn close_handshake_ready(state: tauri::State<'_, Arc<CloseHandshake>>) {
    state.ready.store(true, Ordering::Release);
}

#[tauri::command]
fn close_handshake_reply(
    request_id: String,
    allow: bool,
    state: tauri::State<'_, Arc<CloseHandshake>>,
    window: tauri::WebviewWindow,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let mut pending = state.pending.lock().map_err(|_| "close unavailable")?;
    if pending.as_ref().map(|(id, _)| id) != Some(&request_id) {
        return Ok(());
    }
    if allow {
        return Err("confirmation required".into());
    }
    *pending = None;
    Ok(())
}

#[tauri::command]
async fn close_handshake_check(
    request_id: String,
    window: tauri::WebviewWindow,
) -> Result<bool, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let handshake = app.state::<Arc<CloseHandshake>>().inner().clone();
        let mut pending = handshake.pending.lock().map_err(|_| "close unavailable")?;
        if pending.as_ref().map(|(id, _)| id) != Some(&request_id) {
            return Err("stale close request".to_string());
        }
        let closing = app.state::<Arc<AtomicBool>>().inner().clone();
        if closing.swap(true, Ordering::AcqRel) {
            return Err("close unavailable".to_string());
        }
        match app.state::<Arc<AppState>>().shutdown_if_idle() {
            Ok(true) => {
                *pending = None;
                app.state::<Arc<InvalidationForwarder>>().finish();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.destroy();
                }
                Ok(true)
            }
            Ok(false) => {
                *pending = Some((request_id, true));
                closing.store(false, Ordering::Release);
                Ok(false)
            }
            Err(_) => {
                *pending = None;
                closing.store(false, Ordering::Release);
                Err("shutdown failed".to_string())
            }
        }
    })
    .await
    .map_err(|_| "close unavailable".to_string())?
}

#[tauri::command]
fn close_handshake_confirm(
    request_id: String,
    state: tauri::State<'_, Arc<CloseHandshake>>,
    window: tauri::WebviewWindow,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let mut pending = state.pending.lock().map_err(|_| "close unavailable")?;
    if pending.as_ref() == Some(&(request_id, true)) {
        *pending = None;
        close_main_window(window.app_handle().clone());
    }
    Ok(())
}

fn close_main_window(app: tauri::AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let forwarder = app.state::<Arc<InvalidationForwarder>>().inner().clone();
    let closing = app.state::<Arc<AtomicBool>>().inner().clone();
    if closing.swap(true, Ordering::AcqRel) {
        return;
    }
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
async fn project_open_browser(
    project_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.project_open_browser(&project_id, |url| {
            tauri_plugin_opener::open_url(url, None::<&str>).map_err(|_| ())
        })
    })
    .await
    .unwrap_or_else(|_| {
        Err(stackpad_app::CommandError {
            code: "browser_open_failed".into(),
            message: "Could not open the browser.".into(),
        })
    })
}

#[tauri::command]
async fn instance_open_browser(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_open_browser(&project_id, &instance_id, |url| {
            tauri_plugin_opener::open_url(url, None::<&str>).map_err(|_| ())
        })
    })
    .await
    .unwrap_or_else(|_| {
        Err(stackpad_app::CommandError {
            code: "browser_open_failed".into(),
            message: "Could not open the browser.".into(),
        })
    })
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
async fn instance_settings_get(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::InstanceSettings, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_settings_get(&project_id, &instance_id)
    })
    .await
    .unwrap_or_else(|_| {
        Err(stackpad_app::CommandError {
            code: "store_unavailable".into(),
            message: "Projects are temporarily unavailable.".into(),
        })
    })
}

#[tauri::command]
async fn instance_settings_save(
    project_id: String,
    instance_id: String,
    settings: stackpad_app::InstanceSettings,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::InstanceSettingsSaveResult, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_settings_save(&project_id, &instance_id, settings)
    })
    .await
    .unwrap_or_else(|_| {
        Err(stackpad_app::CommandError {
            code: "store_unavailable".into(),
            message: "Projects are temporarily unavailable.".into(),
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
async fn project_instance_detect(
    project_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::ProjectDraft, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let detail = state.project_detail(&project_id)?;
        stackpad_app::detect_project(std::path::Path::new(&detail.path))
    })
    .await
    .unwrap_or_else(|_| {
        Err(stackpad_app::CommandError {
            code: "detection_failed".into(),
            message: "Could not read project metadata.".into(),
        })
    })
}

#[tauri::command]
async fn project_instance_add(
    project_id: String,
    draft: stackpad_app::InstanceDraft,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<String, stackpad_app::AddProjectError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state
            .project_instance_add(&project_id, &draft)
            .map(|id| id.to_string())
    })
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
            let state = Arc::new(
                AppState::with_backend(root.join("projects.json"), root.join("logs"), backend)
                    .with_expo_discovery(discover_expo),
            );
            let receiver = state.subscribe_invalidations();
            app.manage(state.clone());
            app.manage(Arc::new(AtomicBool::new(false)));
            app.manage(Arc::new(CloseHandshake::default()));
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
            vault_get_state,
            vault_unlock,
            vault_lock,
            instance_environment_list,
            instance_environment_reveal,
            instance_environment_save,
            projects_list,
            project_detail,
            instance_logs,
            instance_log_available,
            clear_instance_logs,
            open_instance_log,
            instance_open_browser,
            project_open_browser,
            instance_start,
            instance_stop,
            instance_settings_get,
            instance_settings_save,
            add_project_pick_folder,
            project_add,
            project_instance_detect,
            project_instance_add,
            project_run,
            project_stop,
            project_remove,
            close_handshake_ready,
            close_handshake_reply,
            close_handshake_check,
            close_handshake_confirm
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if window.state::<Arc<AtomicBool>>().load(Ordering::Acquire) {
                    return;
                }
                let handshake = window.state::<Arc<CloseHandshake>>().inner().clone();
                if !handshake.ready.load(Ordering::Acquire) {
                    close_main_window(window.app_handle().clone());
                    return;
                }
                if let Ok(mut pending) = handshake.pending.lock() {
                    if pending.is_some() {
                        return;
                    }
                    let id = handshake
                        .next_id
                        .fetch_add(1, Ordering::Relaxed)
                        .to_string();
                    *pending = Some((id.clone(), false));
                    if window.emit("stackpad://close-request", id).is_err() {
                        *pending = None;
                    }
                }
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
