#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use stackpad_app::AppState;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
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

#[derive(serde::Deserialize)]
#[serde(from = "EnvironmentChangeInput")]
struct EnvironmentProfileEntryInput(stackpad_core::store::EnvironmentChange);

impl From<EnvironmentChangeInput> for EnvironmentProfileEntryInput {
    fn from(input: EnvironmentChangeInput) -> Self {
        use stackpad_core::store::EnvironmentChange;

        Self(match input {
            EnvironmentChangeInput::Set { key, value } => EnvironmentChange::Set { key, value },
            EnvironmentChangeInput::Remove { key } => EnvironmentChange::Remove { key },
        })
    }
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
async fn environment_profile_names(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<String>, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_profile_names(&project_id, &instance_id)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_profile_create(
    project_id: String,
    instance_id: String,
    name: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_profile_create(&project_id, &instance_id, &name)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_profile_delete(
    project_id: String,
    instance_id: String,
    name: String,
    expected_working_dir: String,
    expected_revision: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_profile_delete(
            &project_id,
            &instance_id,
            &name,
            std::path::Path::new(&expected_working_dir),
            &expected_revision,
        )
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_profile_import_preview(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::EnvironmentProfileImportPreview, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_profile_import_preview(&project_id, &instance_id)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_profile_create_with_entries(
    project_id: String,
    instance_id: String,
    name: String,
    entries: Vec<EnvironmentProfileEntryInput>,
    import: Option<stackpad_app::EnvironmentProfileImport>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let entries: Vec<_> = entries.into_iter().map(|entry| entry.0).collect();
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_profile_create_with_entries(
            &project_id,
            &instance_id,
            &name,
            &entries,
            import,
        )
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_profile_editor(
    project_id: String,
    instance_id: String,
    name: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::EnvironmentProfileEditor, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_profile_editor(&project_id, &instance_id, &name)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_profile_keys(
    project_id: String,
    instance_id: String,
    name: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<String>, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_profile_keys(&project_id, &instance_id, &name)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_profile_reveal(
    project_id: String,
    instance_id: String,
    name: String,
    key: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<String, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_profile_reveal(&project_id, &instance_id, &name, &key)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn default_environment_keys(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<String>, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.default_environment_keys(&project_id, &instance_id)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn default_environment_reveal(
    project_id: String,
    instance_id: String,
    key: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<String, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.default_environment_reveal(&project_id, &instance_id, &key)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_file_preview(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::EnvironmentFilePreview, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_file_preview(&project_id, &instance_id)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum EnvironmentFileIntentInput {
    Create,
    Edit,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum EnvironmentMigrationSourceInput {
    EncryptedDefault,
    LegacyOverrides,
}

#[tauri::command]
async fn environment_file_migrate(
    project_id: String,
    instance_id: String,
    source: EnvironmentMigrationSourceInput,
    expected_revision: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let source = match source {
        EnvironmentMigrationSourceInput::EncryptedDefault => {
            stackpad_app::EnvironmentMigrationSource::EncryptedDefault
        }
        EnvironmentMigrationSourceInput::LegacyOverrides => {
            stackpad_app::EnvironmentMigrationSource::LegacyOverrides
        }
    };
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_file_migrate(&project_id, &instance_id, source, &expected_revision)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_migration_sources(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::EnvironmentMigrationSources, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_migration_sources(&project_id, &instance_id)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[derive(Default)]
struct CloneOperations(Mutex<BTreeMap<String, (u64, Arc<stackpad_app::CloneCommitGate>)>>);
static NEXT_CLONE_OPERATION: AtomicU64 = AtomicU64::new(1);

#[tauri::command]
fn github_clone_preview(
    repository: String,
    destination_name: String,
) -> Result<stackpad_app::GitHubClonePreview, String> {
    stackpad_app::preview_github_clone(&repository, &destination_name)
        .map_err(|_| "Clone request is invalid.".into())
}

#[tauri::command]
fn github_clone_cancel(
    operation_id: String,
    operations: tauri::State<'_, Arc<CloneOperations>>,
) -> bool {
    operations.0.lock().ok().is_some_and(|ops| {
        ops.get(&operation_id)
            .is_some_and(|(_, gate)| gate.cancel())
    })
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CloneIpcError {
    code: String,
    message: String,
}

impl From<stackpad_app::GitHubCloneError> for CloneIpcError {
    fn from(error: stackpad_app::GitHubCloneError) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

#[tauri::command]
async fn github_clone_start(
    operation_id: String,
    repository: String,
    destination_name: String,
    parent: String,
    operations: tauri::State<'_, Arc<CloneOperations>>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Option<stackpad_app::ProjectDraft>, CloneIpcError> {
    if operation_id.is_empty() || operation_id.len() > 128 {
        return Err(CloneIpcError {
            code: "invalid_request".into(),
            message: "Clone request is invalid.".into(),
        });
    }
    let plan = stackpad_app::plan_github_clone(&repository, &destination_name).map_err(|_| {
        CloneIpcError {
            code: "invalid_request".into(),
            message: "Clone request is invalid.".into(),
        }
    })?;
    let parent = PathBuf::from(parent);
    if !parent.is_absolute() {
        return Err(CloneIpcError {
            code: "invalid_request".into(),
            message: "Clone request is invalid.".into(),
        });
    }
    let generation = NEXT_CLONE_OPERATION.fetch_add(1, Ordering::Relaxed);
    let cancelled = Arc::new(stackpad_app::CloneCommitGate::default());
    {
        let mut ops = operations.0.lock().map_err(|_| CloneIpcError {
            code: "clone_failed".into(),
            message: "Clone could not be started.".into(),
        })?;
        if ops.contains_key(&operation_id) {
            return Err(CloneIpcError {
                code: "invalid_request".into(),
                message: "Clone operation is already active.".into(),
            });
        }
        ops.insert(operation_id.clone(), (generation, cancelled.clone()));
    }
    let operations = operations.inner().clone();
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let backend = state.process_backend();
        let result = stackpad_app::add_project_clone_with_gate(
            &plan,
            &parent,
            &cancelled,
            backend.as_ref(),
            std::env::var_os("PATH").as_deref(),
        );
        if let Ok(mut ops) = operations.0.lock()
            && ops
                .get(&operation_id)
                .is_some_and(|(current, _)| *current == generation)
        {
            ops.remove(&operation_id);
        }
        result
    })
    .await
    .map_err(|_| CloneIpcError {
        code: "clone_failed".into(),
        message: "Clone could not be completed.".into(),
    })?
    .map_err(Into::into)
}

#[tauri::command]
async fn instance_environment_legacy_migrate(
    project_id: String,
    instance_id: String,
    name: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_environment_legacy_migrate(&project_id, &instance_id, &name)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_file_save(
    project_id: String,
    instance_id: String,
    intent: EnvironmentFileIntentInput,
    expected_revision: String,
    changes: Vec<EnvironmentChangeInput>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let intent = match intent {
        EnvironmentFileIntentInput::Create => stackpad_app::EnvironmentFileIntent::Create,
        EnvironmentFileIntentInput::Edit => stackpad_app::EnvironmentFileIntent::Edit,
    };
    let changes = changes
        .into_iter()
        .map(|change| match change {
            EnvironmentChangeInput::Set { key, value } => {
                stackpad_app::EnvironmentFileChange::Set { key, value }
            }
            EnvironmentChangeInput::Remove { key } => {
                stackpad_app::EnvironmentFileChange::Remove { key }
            }
        })
        .collect::<Vec<_>>();
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_file_save(
            &project_id,
            &instance_id,
            intent,
            &expected_revision,
            &changes,
        )
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn environment_profile_save(
    project_id: String,
    instance_id: String,
    name: String,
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
        state.environment_profile_save(&project_id, &instance_id, &name, &changes)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn instance_environment_profile(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Option<String>, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_environment_profile(&project_id, &instance_id)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn instance_environment_profile_select(
    project_id: String,
    instance_id: String,
    profile_name: Option<String>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.instance_environment_profile_select(
            &project_id,
            &instance_id,
            profile_name.as_deref(),
        )
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn instance_restart(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.instance_restart(&project_id, &instance_id))
        .await
        .map_err(|_| stackpad_app::CommandError {
            code: "run_failed".into(),
            message: "The instance could not be restarted.".into(),
        })?
}

#[tauri::command]
fn close_handshake_ready(state: tauri::State<'_, Arc<CloseHandshake>>) {
    state.ready.store(true, Ordering::Release);
}

#[tauri::command]
fn close_handshake_reply<R: tauri::Runtime>(
    request_id: String,
    allow: bool,
    state: tauri::State<'_, Arc<CloseHandshake>>,
    window: tauri::WebviewWindow<R>,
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
async fn close_handshake_check<R: tauri::Runtime>(
    request_id: String,
    window: tauri::WebviewWindow<R>,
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
fn close_handshake_confirm<R: tauri::Runtime>(
    request_id: String,
    state: tauri::State<'_, Arc<CloseHandshake>>,
    window: tauri::WebviewWindow<R>,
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

fn close_main_window<R: tauri::Runtime>(app: tauri::AppHandle<R>) {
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
async fn instance_environment_example(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::EnvironmentExample, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.environment_example_info(&project_id, &instance_id)
    })
    .await
    .unwrap_or_else(|_| {
        Err(stackpad_app::CommandError {
            code: "environment_example_unavailable".into(),
            message: "Example variables are unavailable.".into(),
        })
    })
}

#[tauri::command]
async fn draft_environment_example(
    folder: std::path::PathBuf,
    working_dir: std::path::PathBuf,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::EnvironmentExample, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.draft_environment_example_at(&folder, &working_dir)
    })
    .await
    .unwrap_or_else(|_| {
        Err(stackpad_app::CommandError {
            code: "environment_example_unavailable".into(),
            message: "Example variables are unavailable.".into(),
        })
    })
}

#[tauri::command]
async fn draft_environment_file_preview(
    folder: std::path::PathBuf,
    working_dir: std::path::PathBuf,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::EnvironmentFilePreview, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.draft_environment_file_preview(&folder, &working_dir)
    })
    .await
    .map_err(|_| vault_ipc_error())?
}

#[tauri::command]
async fn draft_environment_file_save(
    folder: std::path::PathBuf,
    working_dir: std::path::PathBuf,
    intent: EnvironmentFileIntentInput,
    expected_revision: String,
    changes: Vec<EnvironmentChangeInput>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    let intent = match intent {
        EnvironmentFileIntentInput::Create => stackpad_app::EnvironmentFileIntent::Create,
        EnvironmentFileIntentInput::Edit => stackpad_app::EnvironmentFileIntent::Edit,
    };
    let changes = changes
        .into_iter()
        .map(|change| match change {
            EnvironmentChangeInput::Set { key, value } => {
                stackpad_app::EnvironmentFileChange::Set { key, value }
            }
            EnvironmentChangeInput::Remove { key } => {
                stackpad_app::EnvironmentFileChange::Remove { key }
            }
        })
        .collect::<Vec<_>>();
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.draft_environment_file_save(
            &folder,
            &working_dir,
            intent,
            &expected_revision,
            &changes,
        )
    })
    .await
    .map_err(|_| vault_ipc_error())?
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
async fn app_settings_get(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::AppSettings, stackpad_app::CommandError> {
    state.app_settings_get()
}

#[tauri::command]
async fn app_settings_set_default_add_project_folder(
    folder: Option<std::path::PathBuf>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    state.app_settings_set_default_add_project_folder(folder)
}

#[tauri::command]
async fn app_settings_open_logs_folder(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), stackpad_app::CommandError> {
    state.open_logs_folder(|path| {
        tauri_plugin_opener::open_path(path, None::<&str>).map_err(|_| log_error())
    })
}

#[derive(serde::Serialize)]
struct AppInfo {
    name: String,
    version: String,
}

/// Canonical runtime identity, read from the packaged Tauri app instead of a UI constant.
#[tauri::command]
fn app_info<R: tauri::Runtime>(app: tauri::AppHandle<R>) -> AppInfo {
    let package = app.package_info();
    AppInfo {
        name: package.name.clone(),
        version: package.version.to_string(),
    }
}

#[tauri::command]
async fn app_settings_pick_folder<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
) -> Result<Option<std::path::PathBuf>, stackpad_app::CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .blocking_pick_folder()
            .map(|path| path.into_path())
            .transpose()
            .map_err(|_| stackpad_app::CommandError {
                code: "invalid_request".into(),
                message: "Choose an existing folder.".into(),
            })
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
    expected_settings: Option<stackpad_app::InstanceSettings>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::InstanceSettingsSaveResult, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || match expected_settings {
        Some(expected_settings) => state.instance_settings_save_with_baseline(
            &project_id,
            &instance_id,
            settings,
            expected_settings,
        ),
        None => state.instance_settings_save(&project_id, &instance_id, settings),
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
async fn share_status(
    project_id: String,
    instance_id: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::ShareView, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.share_status_for_view(&project_id, &instance_id)
    })
    .await
    .map_err(|_| share_unavailable())?
}

#[tauri::command]
async fn share_start(
    project_id: String,
    instance_id: String,
    consent: bool,
    start_guard: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::ShareSnapshot, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.share_start_guarded(&project_id, &instance_id, consent, &start_guard)
    })
    .await
    .map_err(|_| share_unavailable())?
}

#[tauri::command]
async fn share_stop(
    project_id: String,
    instance_id: String,
    expected_generation: u64,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<stackpad_app::ShareSnapshot, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.share_stop_guarded(&project_id, &instance_id, expected_generation)
    })
    .await
    .map_err(|_| share_unavailable())?
}

fn share_unavailable() -> stackpad_app::CommandError {
    stackpad_app::CommandError {
        code: "share_unavailable".into(),
        message: "Sharing is unavailable.".into(),
    }
}

#[tauri::command]
async fn add_project_pick_folder<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Option<stackpad_app::ProjectDraft>, stackpad_app::CommandError> {
    let start = state
        .app_settings_get()
        .ok()
        .and_then(|settings| settings.default_add_project_folder);
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = window.dialog().file().set_parent(&window);
        if let Some(start) = start.filter(|path| path.is_dir()) {
            dialog = dialog.set_directory(start);
        }
        let Some(folder) = dialog.blocking_pick_folder() else {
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
async fn open_local_html_preview<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
) -> Result<bool, stackpad_app::CommandError> {
    let open_failed = || stackpad_app::CommandError {
        code: "static_preview_open_failed".into(),
        message: "Could not open index.html. Try again.".into(),
    };
    tauri::async_runtime::spawn_blocking(move || {
        let Some(folder) = window
            .dialog()
            .file()
            .set_parent(&window)
            .blocking_pick_folder()
        else {
            return Ok(false);
        };
        let folder = folder.into_path().map_err(|_| stackpad_app::CommandError {
            code: "static_preview_unavailable".into(),
            message: "Choose a standalone folder containing index.html.".into(),
        })?;
        stackpad_app::open_local_html_preview(&folder, |path| {
            tauri_plugin_opener::open_path(path, None::<&str>).map_err(|_| open_failed())
        })?;
        Ok(true)
    })
    .await
    .unwrap_or_else(|_| Err(open_failed()))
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
async fn dependency_setup_preview(
    draft: stackpad_app::ProjectDraft,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<stackpad_app::DependencySetupStep>, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.dependency_setup_preview(&draft))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "store_unavailable".into(),
                message: "Projects are temporarily unavailable.".into(),
            })
        })
}

#[tauri::command]
async fn dependency_setup_install(
    draft: stackpad_app::ProjectDraft,
    steps: Vec<stackpad_app::DependencySetupStep>,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<stackpad_app::DependencySetupOutcome>, stackpad_app::CommandError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.dependency_setup_install(&draft, &steps))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "store_unavailable".into(),
                message: "Projects are temporarily unavailable.".into(),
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
            let state =
                AppState::with_backend(root.join("projects.json"), root.join("logs"), backend)
                    .with_expo_discovery(discover_expo);
            #[cfg(windows)]
            let state = match app.path().resource_dir() {
                Ok(resource_root) => state.with_bundled_tunnel(resource_root, root),
                Err(_) => state,
            };
            let state = Arc::new(state);
            let receiver = state.subscribe_invalidations();
            app.manage(state.clone());
            app.manage(Arc::new(CloneOperations::default()));
            #[cfg(windows)]
            window_chrome::install(app.handle())?;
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
        .invoke_handler(invoke_handler())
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

#[cfg(test)]
#[path = "../tests/support/share_ipc_cases.rs"]
mod share_ipc_cases;

fn invoke_handler<R: tauri::Runtime>()
-> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        vault_get_state,
        vault_unlock,
        vault_lock,
        instance_environment_list,
        instance_environment_reveal,
        instance_environment_save,
        environment_profile_names,
        environment_profile_create,
        environment_profile_delete,
        environment_profile_import_preview,
        environment_profile_create_with_entries,
        environment_profile_editor,
        environment_profile_keys,
        environment_profile_reveal,
        default_environment_keys,
        default_environment_reveal,
        environment_file_preview,
        environment_file_save,
        environment_file_migrate,
        environment_migration_sources,
        instance_environment_legacy_migrate,
        environment_profile_save,
        instance_environment_profile,
        instance_environment_profile_select,
        projects_list,
        project_detail,
        instance_environment_example,
        draft_environment_example,
        draft_environment_file_preview,
        draft_environment_file_save,
        instance_logs,
        instance_log_available,
        clear_instance_logs,
        open_instance_log,
        app_settings_get,
        app_settings_set_default_add_project_folder,
        app_settings_open_logs_folder,
        app_info,
        app_settings_pick_folder,
        instance_open_browser,
        project_open_browser,
        instance_start,
        instance_restart,
        instance_stop,
        share_status,
        share_start,
        share_stop,
        instance_settings_get,
        instance_settings_save,
        add_project_pick_folder,
        open_local_html_preview,
        add_project_detect_dropped_folder,
        project_add,
        dependency_setup_preview,
        dependency_setup_install,
        project_instance_detect,
        project_instance_add,
        project_run,
        project_stop,
        project_remove,
        close_handshake_ready,
        close_handshake_reply,
        close_handshake_check,
        close_handshake_confirm,
        window_control,
        window_control_state,
        window_control_bounds,
        github_clone_preview,
        github_clone_start,
        github_clone_cancel
    ]
}

#[tauri::command]
fn window_control<R: tauri::Runtime>(
    action: String,
    window: tauri::WebviewWindow<R>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    match action.as_str() {
        "minimize" => {
            #[cfg(windows)]
            return window_chrome::minimize(window);
            #[cfg(not(windows))]
            return window.minimize().map_err(|_| "window unavailable".into());
        }
        "close" => window.close().map_err(|_| "window unavailable".into()),
        "toggle-maximize" => {
            if window.is_maximized().map_err(|_| "window unavailable")? {
                window.unmaximize().map_err(|_| "window unavailable".into())
            } else {
                window.maximize().map_err(|_| "window unavailable".into())
            }
        }
        _ => Err("invalid action".into()),
    }
}

#[tauri::command]
fn window_control_bounds<R: tauri::Runtime>(
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    window: tauri::WebviewWindow<R>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let size = window.inner_size().map_err(|_| "window unavailable")?;
    let width = right - left;
    let height = bottom - top;
    if ![left, top, right, bottom].into_iter().all(f64::is_finite)
        || left < 0.0
        || top < 0.0
        || right <= left
        || bottom <= top
        || !(12.0..=400.0).contains(&width)
        || !(12.0..=240.0).contains(&height)
        || right > f64::from(i32::MAX)
        || right > f64::from(size.width) + 16.0
        || bottom > f64::from(size.height) + 16.0
    {
        return Err("invalid window control bounds".into());
    }
    #[cfg(windows)]
    window_chrome::set_bounds([
        left.round() as i32,
        top.round() as i32,
        right.round() as i32,
        bottom.round() as i32,
    ])?;
    Ok(())
}

#[tauri::command]
fn window_control_state<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
) -> Result<bool, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    window
        .is_maximized()
        .map_err(|_| "window unavailable".into())
}

#[cfg(windows)]
mod window_chrome {
    use std::sync::{Mutex, OnceLock};
    use tauri::Manager;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::ScreenToClient,
        UI::{
            HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::{
                GetClientRect, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT,
                HTMAXBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, ICON_BIG, ICON_SMALL, IsZoomed,
                SM_CXSIZEFRAME, SM_CYSIZEFRAME, SW_MINIMIZE, SWP_FRAMECHANGED, SWP_NOMOVE,
                SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetWindowPos, ShowWindow, WM_GETICON,
                WM_NCHITTEST, WM_SETICON,
            },
        },
    };

    static CONTROL_BOUNDS: OnceLock<Mutex<Option<[i32; 4]>>> = OnceLock::new();
    const SUBCLASS_ID: usize = 0x5354_4143_4b50_4144;
    fn bounds() -> &'static Mutex<Option<[i32; 4]>> {
        CONTROL_BOUNDS.get_or_init(|| Mutex::new(None))
    }
    pub fn set_bounds(value: [i32; 4]) -> Result<(), String> {
        *bounds().lock().map_err(|_| "window unavailable")? = Some(value);
        Ok(())
    }

    pub fn install(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
        let Some(window) = app.get_webview_window("main") else {
            return Err("main window unavailable".into());
        };
        let hwnd = window.hwnd()?.0;
        // SAFETY: hwnd is Tauri's live main-window handle and this call runs during setup on its owning UI thread.
        if unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: hwnd is the live subclassed window on its owning UI thread. The icon
        // handle is borrowed from Tauri's window and stays valid for its lifetime.
        // The position flags preserve size, position, and z-order.
        unsafe {
            // Tauri sets the small icon; also provide it for the Windows shell.
            let icon = SendMessageW(hwnd, WM_GETICON, ICON_SMALL as WPARAM, 0);
            if icon != 0 {
                SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, icon);
            }
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }
        Ok(())
    }

    pub fn minimize<R: tauri::Runtime>(window: tauri::WebviewWindow<R>) -> Result<(), String> {
        let hwnd = window.hwnd().map_err(|_| "window unavailable")?.0 as usize;
        window
            .run_on_main_thread(move || {
                let hwnd = hwnd as HWND;
                // SAFETY: hwnd is the live main window; all style and show operations run on its owning UI thread.
                unsafe {
                    ShowWindow(hwnd, SW_MINIMIZE);
                }
            })
            .map_err(|_| "window unavailable".into())
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _subclass_id: usize,
        _ref_data: usize,
    ) -> LRESULT {
        if message == WM_NCHITTEST {
            // SAFETY: WM_NCHITTEST lParam packs signed physical screen coordinates per Win32.
            // SAFETY: RECT is a plain C output structure and all-zero is a valid initial value.
            let mut window_rect: RECT = unsafe { std::mem::zeroed() };
            // SAFETY: hwnd is the subclassed live window and window_rect is writable storage.
            if unsafe { GetWindowRect(hwnd, &mut window_rect) } != 0 {
                // SAFETY: hwnd is the live window receiving this subclass callback.
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let scale = f64::from(dpi) / 96.0;
                // SAFETY: the metric indices and current window DPI are valid Win32 inputs.
                let border_x = unsafe { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) }.max(1);
                // SAFETY: same validated metric/DPI inputs; obtains the vertical resize border.
                let border_y = unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) }.max(1);
                let x = i32::from((lparam as u32 as u16) as i16);
                let y = i32::from(((lparam as u32 >> 16) as u16) as i16);
                let left = x < window_rect.left + border_x;
                let right = x >= window_rect.right - border_x;
                let top = y < window_rect.top + border_y;
                let bottom = y >= window_rect.bottom - border_y;
                // SAFETY: hwnd is the live window receiving this subclass callback.
                let maximized = unsafe { IsZoomed(hwnd) } != 0;
                let resize_hit = if maximized {
                    None
                } else {
                    match (left, right, top, bottom) {
                        (true, _, true, _) => Some(HTTOPLEFT),
                        (_, true, true, _) => Some(HTTOPRIGHT),
                        (true, _, _, true) => Some(HTBOTTOMLEFT),
                        (_, true, _, true) => Some(HTBOTTOMRIGHT),
                        (true, _, _, _) => Some(HTLEFT),
                        (_, true, _, _) => Some(HTRIGHT),
                        (_, _, true, _) => Some(HTTOP),
                        (_, _, _, true) => Some(HTBOTTOM),
                        _ => None,
                    }
                };
                if let Some(hit) = resize_hit {
                    return hit as LRESULT;
                }
                // SAFETY: RECT is a plain C output structure and all-zero is a valid initial value.
                let mut client_rect: RECT = unsafe { std::mem::zeroed() };
                // SAFETY: hwnd is the live subclassed window and client_rect is writable storage.
                if unsafe { GetClientRect(hwnd, &mut client_rect) } == 0 {
                    // SAFETY: forwards this message to the next subclass/default window procedure.
                    return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
                }
                let mut client_point = POINT { x, y };
                // SAFETY: hwnd is this live window and client_point stores a screen coordinate.
                if unsafe { ScreenToClient(hwnd, &mut client_point) } == 0 {
                    // SAFETY: forwards this message to the next subclass/default window procedure.
                    return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
                }
                let reported = bounds().lock().ok().and_then(|value| *value);
                let [left, top, right, bottom] = reported
                    .filter(|[left, top, right, bottom]| {
                        *left >= 0
                            && *top >= 0
                            && *right <= client_rect.right
                            && *bottom <= client_rect.bottom
                    })
                    .unwrap_or_else(|| {
                        let client_right = f64::from(client_rect.right);
                        let button_width = 46.0 * scale;
                        [
                            (client_right - 2.0 * button_width).round() as i32,
                            0,
                            (client_right - button_width).round() as i32,
                            (57.0 * scale).round() as i32,
                        ]
                    });
                if client_point.x >= left
                    && client_point.x < right
                    && client_point.y >= top
                    && client_point.y < bottom
                {
                    return HTMAXBUTTON as LRESULT;
                }
            }
        }
        // SAFETY: forwards unhandled native messages to the next window subclass.
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }
}

#[tauri::command]
async fn add_project_detect_dropped_folder(
    paths: Vec<std::path::PathBuf>,
) -> Result<stackpad_app::ProjectDraft, stackpad_app::CommandError> {
    tauri::async_runtime::spawn_blocking(move || stackpad_app::detect_dropped_project(&paths))
        .await
        .unwrap_or_else(|_| {
            Err(stackpad_app::CommandError {
                code: "detection_failed".into(),
                message: "Could not read project metadata. Check folder permissions and try again."
                    .into(),
            })
        })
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
