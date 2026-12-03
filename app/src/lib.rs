use serde::{Deserialize, Serialize};
use stackpad_core::{
    detect::{DetectError, Detector},
    logstore::LogStore,
    model::{
        Command, DetectedStack, Instance, InstanceId, InstanceState, ProcessMetrics, Project,
        ProjectId,
    },
    process::{ProcessBackend, ProcessEvent},
    session::{Session, SessionEventData},
    store::{ProjectStore, StoreError},
};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
        mpsc::Receiver,
    },
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectsSnapshot {
    pub projects: Vec<ProjectRow>,
    pub total_count: usize,
    pub running_count: usize,
    pub cpu_percent: f64,
    pub memory_bytes: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetail {
    pub id: String,
    pub name: String,
    pub path: String,
    pub status: ProjectStatus,
    pub uptime_seconds: Option<u64>,
    pub instances: Vec<InstanceDetail>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceDetail {
    pub id: String,
    pub name: String,
    pub stack: String,
    pub command: String,
    #[serde(serialize_with = "serialize_instance_state")]
    pub state: InstanceState,
    #[serde(serialize_with = "serialize_optional_metrics")]
    pub metrics: Option<ProcessMetrics>,
    pub loopback_port: Option<u16>,
    pub exit_code: Option<u32>,
}

fn serialize_instance_state<S>(state: &InstanceState, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(match state {
        InstanceState::Idle => "idle",
        InstanceState::Starting => "starting",
        InstanceState::Running => "running",
        InstanceState::Exited => "exited",
        InstanceState::Failed => "failed",
        InstanceState::Stopped => "stopped",
    })
}

fn serialize_optional_metrics<S>(
    metrics: &Option<ProcessMetrics>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match metrics {
        Some(metrics) => {
            use serde::ser::SerializeStruct;
            let mut value = serializer.serialize_struct("ProcessMetrics", 2)?;
            value.serialize_field("cpuPercent", &metrics.cpu_percent)?;
            value.serialize_field("workingSetBytes", &metrics.working_set_bytes)?;
            value.end()
        }
        None => serializer.serialize_none(),
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRow {
    pub id: String,
    pub name: String,
    pub path: String,
    pub stack_badges: Vec<String>,
    pub instance_names: Vec<String>,
    pub instance_count: usize,
    pub running_count: usize,
    pub status: ProjectStatus,
    pub last_run_unix_seconds: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectStatus {
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

impl From<StoreError> for CommandError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => Self::new("project_not_found"),
            _ => Self::new("store_unavailable"),
        }
    }
}

impl CommandError {
    fn new(code: &'static str) -> Self {
        Self {
            code: code.to_owned(),
            message: match code {
                "project_not_found" => "Project was not found.",
                "invalid_request" => "Request is invalid.",
                "project_active" => "Stop the project before removing it.",
                "action_in_progress" => "Another project action is in progress.",
                "no_instances" => "Project has no runnable instances.",
                "vault_locked" => "Unlock saved project settings before running this project.",
                "run_failed" => "The project could not be started.",
                "stop_failed" => "The project could not be stopped. Retry the operation.",
                "shutdown_failed" => "Some projects could not be stopped. Retry shutdown.",
                _ => "Projects are temporarily unavailable.",
            }
            .to_owned(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDraft {
    pub folder: PathBuf,
    pub instances: Vec<InstanceDraft>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceDraft {
    pub name: String,
    pub working_dir: PathBuf,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub stack: DraftStack,
    pub selected: bool,
    #[serde(default)]
    pub edited_command: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DraftStack {
    Unknown,
    Node,
    Vite,
    Expo,
    Cargo,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddProjectError {
    pub code: String,
    pub message: String,
    pub fields: BTreeMap<String, String>,
}

impl AddProjectError {
    fn invalid(fields: BTreeMap<String, String>) -> Self {
        Self {
            code: "invalid_project".into(),
            message: "Review the highlighted fields.".into(),
            fields,
        }
    }
}

static NEXT_PROJECT_ID: AtomicU64 = AtomicU64::new(0);

fn split_command(command: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            if chars.peek() == Some(&'"') && chars.clone().nth(1) == Some('"') {
                chars.next();
                chars.next();
                part.push('"');
                started = true;
            } else {
                quoted = !quoted;
                started = true;
            }
        } else if ch.is_whitespace() && !quoted {
            if started {
                parts.push(std::mem::take(&mut part));
                started = false;
            }
        } else {
            part.push(ch);
            started = true;
        }
    }
    if quoted {
        return None;
    }
    if started {
        parts.push(part);
    }
    Some(parts)
}

pub fn detect_project(folder: &Path) -> Result<ProjectDraft, CommandError> {
    let metadata = std::fs::metadata(folder).map_err(|_| CommandError {
        code: "folder_required".to_owned(),
        message: "Choose an existing project folder.".to_owned(),
    })?;
    if !metadata.is_dir() {
        return Err(CommandError::new("invalid_request"));
    }

    let instances = Detector
        .suggest_instances(folder)
        .map_err(|DetectError::Io { .. }| CommandError {
            code: "detection_failed".to_owned(),
            message: "Could not read project metadata. Check folder permissions and try again."
                .to_owned(),
        })?
        .into_iter()
        .map(|draft| InstanceDraft {
            name: draft.name,
            working_dir: draft.working_dir,
            executable: draft.command.executable,
            args: draft.command.args,
            stack: match draft.stack {
                DetectedStack::Node => DraftStack::Node,
                DetectedStack::Vite => DraftStack::Vite,
                DetectedStack::Expo => DraftStack::Expo,
                DetectedStack::Cargo => DraftStack::Cargo,
                DetectedStack::Unknown => DraftStack::Unknown,
            },
            selected: true,
            edited_command: None,
        })
        .collect();
    Ok(ProjectDraft {
        folder: folder.to_path_buf(),
        instances,
    })
}

enum WorkerCommand {
    Run(mpsc::Sender<Result<(), bool>>),
    Start(InstanceId, mpsc::Sender<Result<(), bool>>),
    StopInstance(InstanceId, mpsc::Sender<Result<(), ()>>),
    Stop(mpsc::Sender<Result<(), ()>>),
    Shutdown(mpsc::Sender<Result<(), ()>>),
    Active(mpsc::Sender<bool>),
    Metrics(mpsc::Sender<BTreeMap<String, ProcessMetrics>>),
    LogPath(InstanceId, mpsc::Sender<Option<PathBuf>>),
}

struct Worker {
    tx: mpsc::Sender<WorkerCommand>,
    join: Option<thread::JoinHandle<()>>,
}

struct WorkerView {
    states: BTreeMap<String, InstanceState>,
    metrics: BTreeMap<String, ProcessMetrics>,
    ports: BTreeMap<String, u16>,
    exits: BTreeMap<String, u32>,
    logs: BTreeMap<String, InstanceLogBuffer>,
    stopping: bool,
    running_since: Option<Instant>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceLogLine {
    pub stream: String,
    pub timestamp: String,
    pub error_looking: bool,
    pub text: String,
}

const MAX_INSTANCE_LOG_LINES: usize = 2_000;
const MAX_INSTANCE_LOG_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct InstanceLogBuffer {
    lines: VecDeque<InstanceLogLine>,
    text_bytes: usize,
    stdout_preview: Option<InstanceLogLine>,
    stderr_preview: Option<InstanceLogLine>,
}

impl InstanceLogBuffer {
    fn push(&mut self, line: InstanceLogLine) {
        self.clear_preview(&line.stream);
        let bytes = line.text.len();
        if bytes > MAX_INSTANCE_LOG_BYTES {
            return;
        }
        self.lines.push_back(line);
        self.text_bytes += bytes;
        self.trim();
    }

    fn trim(&mut self) {
        let previews = [self.stdout_preview.as_ref(), self.stderr_preview.as_ref()];
        let preview_bytes: usize = previews.iter().flatten().map(|line| line.text.len()).sum();
        let preview_count = previews.iter().flatten().count();
        while self.lines.len() + preview_count > MAX_INSTANCE_LOG_LINES
            || self.text_bytes + preview_bytes > MAX_INSTANCE_LOG_BYTES
        {
            let Some(oldest) = self.lines.pop_front() else {
                break;
            };
            self.text_bytes -= oldest.text.len();
        }
    }

    fn clear_preview(&mut self, stream: &str) {
        if stream == "stdout" {
            self.stdout_preview = None;
        } else {
            self.stderr_preview = None;
        }
    }

    fn preview(&mut self, line: InstanceLogLine) {
        self.clear_preview(&line.stream);
        if line.text.len() > MAX_INSTANCE_LOG_BYTES / 2 {
            return;
        }
        if line.stream == "stdout" {
            self.stdout_preview = Some(line);
        } else {
            self.stderr_preview = Some(line);
        }
        self.trim();
    }
}

fn epoch_millis() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis())
        .to_string()
}

pub struct AppState {
    store: Mutex<ProjectStore>,
    store_path: PathBuf,
    logs: Arc<LogStore>,
    backend: Arc<dyn ProcessBackend>,
    workers: Mutex<BTreeMap<String, Worker>>,
    views: Arc<Mutex<BTreeMap<String, WorkerView>>>,
    operations: Mutex<()>,
    shutting_down: Mutex<bool>,
    invalidations: Arc<Mutex<Vec<mpsc::SyncSender<()>>>>,
}

impl AppState {
    pub fn open(path: PathBuf) -> Self {
        Self::with_backend(
            path.clone(),
            path.with_extension("logs"),
            Arc::new(NullBackend),
        )
    }

    pub fn with_backend(path: PathBuf, logs: PathBuf, backend: Arc<dyn ProcessBackend>) -> Self {
        Self {
            store: Mutex::new(ProjectStore::open(path.clone())),
            store_path: path,
            logs: Arc::new(LogStore::new(logs)),
            backend,
            workers: Mutex::new(BTreeMap::new()),
            views: Arc::new(Mutex::new(BTreeMap::new())),
            operations: Mutex::new(()),
            shutting_down: Mutex::new(false),
            invalidations: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn projects_list(&self) -> Result<ProjectsSnapshot, CommandError> {
        self.refresh_metrics();
        let store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let projects = store.list().map_err(CommandError::from)?;
        let views = self
            .views
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let mut rows = Vec::with_capacity(projects.len());
        let mut total_running = 0;
        let mut cpu = 0.0;
        let mut memory = 0_u64;
        for summary in projects {
            let project = summary.project;
            let id = project.id.to_string();
            let view = views.get(&id);
            let mut stack_badges = Vec::new();
            for instance in &project.instances {
                if let Some(badge) = stack_label(instance.stack)
                    && !stack_badges.iter().any(|existing| existing == badge)
                {
                    stack_badges.push(badge.to_owned());
                }
            }
            let mut running = 0;
            let mut starting = false;
            let mut failed = false;
            for instance in &project.instances {
                let state = view.and_then(|v| v.states.get(instance.id.as_str()));
                match state.copied().unwrap_or(InstanceState::Idle) {
                    InstanceState::Running => {
                        running += 1;
                        if let Some(metrics) =
                            view.and_then(|v| v.metrics.get(instance.id.as_str()))
                        {
                            cpu += metrics.cpu_percent.unwrap_or(0.0);
                            memory = memory.saturating_add(metrics.working_set_bytes);
                        }
                    }
                    InstanceState::Starting => starting = true,
                    InstanceState::Failed => failed = true,
                    _ => {}
                }
            }
            total_running += running;
            let status = if view.is_some_and(|v| v.stopping) {
                ProjectStatus::Stopping
            } else if running > 0 {
                ProjectStatus::Running
            } else if starting {
                ProjectStatus::Starting
            } else if failed {
                ProjectStatus::Failed
            } else {
                ProjectStatus::Stopped
            };
            rows.push(ProjectRow {
                id,
                name: project.name,
                path: project.root.to_string_lossy().into_owned(),
                stack_badges,
                instance_names: project.instances.iter().map(|i| i.name.clone()).collect(),
                instance_count: project.instances.len(),
                running_count: running,
                status,
                last_run_unix_seconds: project.last_run.and_then(unix_seconds),
            });
        }
        Ok(ProjectsSnapshot {
            total_count: rows.len(),
            projects: rows,
            running_count: total_running,
            cpu_percent: cpu,
            memory_bytes: memory,
        })
    }

    pub fn project_detail(&self, id: &str) -> Result<ProjectDetail, CommandError> {
        self.refresh_metrics();
        let project_id =
            ProjectId::new(id.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        let project = self.load_project(&project_id)?;
        let views = self
            .views
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let view = views.get(id);
        let instances = project
            .instances
            .iter()
            .map(|instance| {
                let state = view
                    .and_then(|v| v.states.get(instance.id.as_str()))
                    .copied()
                    .unwrap_or(InstanceState::Idle);
                let state = if state == InstanceState::Stopped {
                    InstanceState::Idle
                } else {
                    state
                };
                InstanceDetail {
                    id: instance.id.to_string(),
                    name: instance.name.clone(),
                    stack: stack_label(instance.stack).unwrap_or("Unknown").to_owned(),
                    command: std::iter::once(
                        instance.command.executable.to_string_lossy().into_owned(),
                    )
                    .chain(instance.command.args.iter().cloned())
                    .map(|part| {
                        if part.chars().any(char::is_whitespace) || part.contains('"') {
                            format!("\"{}\"", part.replace('"', "\"\"\""))
                        } else {
                            part
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
                    state,
                    metrics: (state == InstanceState::Running)
                        .then(|| view.and_then(|v| v.metrics.get(instance.id.as_str()).copied()))
                        .flatten(),
                    loopback_port: view.and_then(|v| v.ports.get(instance.id.as_str()).copied()),
                    exit_code: view.and_then(|v| v.exits.get(instance.id.as_str()).copied()),
                }
            })
            .collect();
        let status = project_status(view, &project.instances);
        Ok(ProjectDetail {
            id: project.id.to_string(),
            name: project.name,
            path: project.root.to_string_lossy().into_owned(),
            status,
            uptime_seconds: view
                .and_then(|v| v.running_since)
                .map(|started| started.elapsed().as_secs()),
            instances,
        })
    }

    pub fn project_add(&self, draft: &ProjectDraft) -> Result<String, AddProjectError> {
        let mut fields = BTreeMap::new();
        if !draft.folder.is_dir() {
            fields.insert("folder".into(), "Choose an existing project folder.".into());
        }
        if !draft.instances.iter().any(|instance| instance.selected) {
            fields.insert("instances".into(), "Select at least one instance.".into());
        }
        let mut names = BTreeMap::<String, Vec<usize>>::new();
        let mut parsed_commands = vec![None; draft.instances.len()];
        for (index, instance) in draft
            .instances
            .iter()
            .enumerate()
            .filter(|(_, i)| i.selected)
        {
            if instance.name.trim().is_empty() {
                fields.insert(format!("{index}.name"), "Enter an instance name.".into());
            } else {
                names
                    .entry(instance.name.trim().to_lowercase())
                    .or_default()
                    .push(index);
            }
            if instance.working_dir.as_os_str().is_empty() {
                fields.insert(format!("{index}.folder"), "Enter a working folder.".into());
            }
            if instance
                .edited_command
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
                && instance.executable.as_os_str().is_empty()
            {
                fields.insert(format!("{index}.command"), "Enter a command.".into());
            }
            if let Some(command) = &instance.edited_command {
                match split_command(command) {
                    Some(parts) if parts.first().is_some_and(|part| !part.is_empty()) => {
                        parsed_commands[index] = Some(parts);
                    }
                    _ => {
                        fields.insert(format!("{index}.command"), "Enter a valid command.".into());
                    }
                }
            }
        }
        for indexes in names.values().filter(|indexes| indexes.len() > 1) {
            for index in indexes {
                fields.insert(
                    format!("{index}.name"),
                    "Instance names must be unique.".into(),
                );
            }
        }
        if !fields.is_empty() {
            return Err(AddProjectError::invalid(fields));
        }
        let _operation = self.operation_guard().map_err(|_| AddProjectError {
            code: "store_unavailable".into(),
            message: "Projects are temporarily unavailable.".into(),
            fields: BTreeMap::new(),
        })?;
        let mut store = self.store.lock().map_err(|_| AddProjectError {
            code: "store_unavailable".into(),
            message: "Projects are temporarily unavailable.".into(),
            fields: BTreeMap::new(),
        })?;
        let existing = store.list().map_err(|_| AddProjectError {
            code: "store_unavailable".into(),
            message: "Projects are temporarily unavailable.".into(),
            fields: BTreeMap::new(),
        })?;
        let mut id = String::new();
        for _ in 0..100 {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let candidate = format!(
                "app-{}-{stamp}-{}",
                std::process::id(),
                NEXT_PROJECT_ID.fetch_add(1, Ordering::Relaxed)
            );
            if !existing
                .iter()
                .any(|row| row.project.id.as_str() == candidate)
            {
                id = candidate;
                break;
            }
        }
        if id.is_empty() {
            return Err(AddProjectError {
                code: "store_unavailable".into(),
                message: "Projects are temporarily unavailable.".into(),
                fields: BTreeMap::new(),
            });
        }
        let instances = draft
            .instances
            .iter()
            .enumerate()
            .filter(|(_, instance)| instance.selected)
            .enumerate()
            .map(|(n, (index, instance))| {
                let (executable, args) = match &instance.edited_command {
                    Some(_) => {
                        let Some(parts) = parsed_commands[index].as_deref() else {
                            return Err(AddProjectError::invalid(BTreeMap::from([(
                                format!("{index}.command"),
                                "Enter a valid command.".into(),
                            )])));
                        };
                        parts
                            .split_first()
                            .map_or((PathBuf::new(), Vec::new()), |(exe, args)| {
                                (PathBuf::from(exe), args.to_vec())
                            })
                    }
                    None => (instance.executable.clone(), instance.args.clone()),
                };
                let instance_id =
                    InstanceId::new(format!("{id}-{n}")).map_err(|_| AddProjectError {
                        code: "store_unavailable".into(),
                        message: "Projects are temporarily unavailable.".into(),
                        fields: BTreeMap::new(),
                    })?;
                Ok(Instance {
                    id: instance_id,
                    name: instance.name.trim().to_owned(),
                    working_dir: instance.working_dir.clone(),
                    stack: match instance.stack {
                        DraftStack::Unknown => DetectedStack::Unknown,
                        DraftStack::Node => DetectedStack::Node,
                        DraftStack::Vite => DetectedStack::Vite,
                        DraftStack::Expo => DetectedStack::Expo,
                        DraftStack::Cargo => DetectedStack::Cargo,
                    },
                    command: Command { executable, args },
                    flags: Vec::new(),
                    environment: BTreeMap::new(),
                    manual_url: None,
                })
            })
            .collect::<Result<Vec<_>, AddProjectError>>()?;
        let project = Project {
            id: ProjectId::new(id.clone()).map_err(|_| AddProjectError {
                code: "store_unavailable".into(),
                message: "Projects are temporarily unavailable.".into(),
                fields: BTreeMap::new(),
            })?,
            name: draft
                .folder
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Project")
                .to_owned(),
            root: draft.folder.clone(),
            instances,
            last_run: None,
        };
        store.add_metadata(&project).map_err(|_| AddProjectError {
            code: "store_unavailable".into(),
            message: "Projects are temporarily unavailable.".into(),
            fields: BTreeMap::new(),
        })?;
        drop(store);
        self.invalidate();
        Ok(id)
    }

    pub fn subscribe_invalidations(&self) -> Receiver<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        if let Ok(mut listeners) = self.invalidations.lock() {
            listeners.push(tx);
        }
        rx
    }

    pub fn project_run(&self, id: &str) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let project_id =
            ProjectId::new(id.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        let project = self.load_project(&project_id)?;
        if project.instances.is_empty() {
            return Err(CommandError::new("no_instances"));
        }
        let tx = self.worker(id, project)?;
        let (reply, result) = mpsc::channel();
        tx.send(WorkerCommand::Run(reply))
            .map_err(|_| CommandError::new("run_failed"))?;
        let outcome = result.recv().map_err(|_| CommandError::new("run_failed"))?;
        outcome
            .map_err(|locked| CommandError::new(if locked { "vault_locked" } else { "run_failed" }))
    }

    pub fn instance_start(&self, project_id: &str, instance_id: &str) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (project, instance_key) = self.load_saved_instance(project_id, instance_id)?;
        let tx = self.worker(project_id, project)?;
        let (reply, result) = mpsc::channel();
        tx.send(WorkerCommand::Start(instance_key, reply))
            .map_err(|_| CommandError::new("run_failed"))?;
        result
            .recv()
            .map_err(|_| CommandError::new("run_failed"))?
            .map_err(|locked| CommandError::new(if locked { "vault_locked" } else { "run_failed" }))
    }

    pub fn instance_stop(&self, project_id: &str, instance_id: &str) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (project, instance_key) = self.load_saved_instance(project_id, instance_id)?;
        let tx = self.worker(project_id, project)?;
        let (reply, result) = mpsc::channel();
        tx.send(WorkerCommand::StopInstance(instance_key, reply))
            .map_err(|_| CommandError::new("stop_failed"))?;
        result
            .recv()
            .map_err(|_| CommandError::new("stop_failed"))?
            .map_err(|()| CommandError::new("stop_failed"))
    }

    pub fn project_stop(&self, id: &str) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        self.validate_saved(id)?;
        let tx = self.worker_tx(id)?;
        self.set_stopping(id, true)?;
        let (reply, result) = mpsc::channel();
        let outcome = match tx.send(WorkerCommand::Stop(reply)) {
            Ok(()) => match result.recv() {
                Ok(Ok(())) => Ok(()),
                Ok(Err(())) | Err(_) => Err(CommandError::new("stop_failed")),
            },
            Err(_) => Err(CommandError::new("stop_failed")),
        };
        self.set_stopping(id, false)?;
        outcome
    }

    pub fn project_remove(&self, id: &str) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let active = if let Ok(tx) = self.worker_tx(id) {
            let (reply, result) = mpsc::channel();
            tx.send(WorkerCommand::Active(reply))
                .map_err(|_| CommandError::new("store_unavailable"))?;
            result.recv().unwrap_or(true)
        } else {
            false
        };
        if active {
            return Err(CommandError::new("project_active"));
        }
        let project_id =
            ProjectId::new(id.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .remove(&project_id)
            .map_err(CommandError::from)?;
        if let Ok(mut workers) = self.workers.lock()
            && let Some(mut worker) = workers.remove(id)
        {
            drop(worker.tx);
            if let Some(join) = worker.join.take() {
                let _ = join.join();
            }
        }
        if let Ok(mut views) = self.views.lock() {
            views.remove(id);
        }
        self.invalidate();
        Ok(())
    }

    pub fn shutdown(&self) -> Result<(), CommandError> {
        *self
            .shutting_down
            .lock()
            .map_err(|_| CommandError::new("shutdown_failed"))? = true;
        let _operation = self
            .operations
            .lock()
            .map_err(|_| CommandError::new("shutdown_failed"))?;
        let mut workers = self
            .workers
            .lock()
            .map_err(|_| CommandError::new("shutdown_failed"))?;
        let mut replies = Vec::new();
        let mut disconnected = Vec::new();
        for (id, worker) in workers.iter() {
            let (tx, rx) = mpsc::channel();
            if worker.tx.send(WorkerCommand::Shutdown(tx)).is_ok() {
                replies.push((id.clone(), rx));
            } else {
                disconnected.push(id.clone());
            }
        }
        let mut failed = !disconnected.is_empty();
        let mut complete = Vec::new();
        for (id, reply) in replies {
            if reply.recv().map_or(true, |result| result.is_err()) {
                failed = true;
            } else {
                complete.push(id);
            }
        }
        complete.extend(disconnected);
        for id in complete {
            if let Some(mut worker) = workers.remove(&id) {
                drop(worker.tx);
                if let Some(join) = worker.join.take() {
                    failed |= join.join().is_err();
                }
            }
        }
        if failed {
            Err(CommandError::new("shutdown_failed"))
        } else {
            Ok(())
        }
    }

    fn operation_guard(&self) -> Result<std::sync::MutexGuard<'_, ()>, CommandError> {
        let operation = self
            .operations
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        if *self
            .shutting_down
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
        {
            return Err(CommandError::new("shutdown_failed"));
        }
        Ok(operation)
    }

    fn invalidate(&self) {
        if let Ok(mut listeners) = self.invalidations.lock() {
            listeners.retain(|listener| match listener.try_send(()) {
                Ok(()) | Err(mpsc::TrySendError::Full(())) => true,
                Err(mpsc::TrySendError::Disconnected(())) => false,
            });
        }
    }

    fn set_stopping(&self, id: &str, stopping: bool) -> Result<(), CommandError> {
        let mut views = self
            .views
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let changed = if let Some(view) = views.get_mut(id) {
            let changed = view.stopping != stopping;
            view.stopping = stopping;
            changed
        } else if stopping {
            views.insert(
                id.to_owned(),
                WorkerView {
                    states: BTreeMap::new(),
                    metrics: BTreeMap::new(),
                    ports: BTreeMap::new(),
                    exits: BTreeMap::new(),
                    logs: BTreeMap::new(),
                    stopping: true,
                    running_since: None,
                },
            );
            true
        } else {
            false
        };
        drop(views);
        if changed {
            self.invalidate();
        }
        Ok(())
    }

    fn refresh_metrics(&self) {
        let projects = match self.store.lock() {
            Ok(store) => store.list().unwrap_or_default(),
            Err(_) => return,
        };
        let workers = match self.workers.lock() {
            Ok(workers) => workers,
            Err(_) => return,
        };
        for summary in projects {
            if let Some(worker) = workers.get(summary.project.id.as_str()) {
                let (tx, rx) = mpsc::channel();
                if worker.tx.send(WorkerCommand::Metrics(tx)).is_ok()
                    && let Ok(metrics) = rx.recv_timeout(std::time::Duration::from_millis(100))
                    && let Ok(mut views) = self.views.lock()
                    && let Some(view) = views.get_mut(summary.project.id.as_str())
                {
                    view.metrics = metrics;
                }
            }
        }
    }

    fn validate_saved(&self, id: &str) -> Result<(), CommandError> {
        let id = ProjectId::new(id.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        if self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .list()
            .map_err(CommandError::from)?
            .iter()
            .any(|p| p.project.id == id)
        {
            Ok(())
        } else {
            Err(CommandError::new("project_not_found"))
        }
    }

    fn load_saved_instance(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<(Project, InstanceId), CommandError> {
        let project_key = ProjectId::new(project_id.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let project = self.load_project(&project_key)?;
        let instance_key = InstanceId::new(instance_id.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        if !project
            .instances
            .iter()
            .any(|instance| instance.id == instance_key)
        {
            return Err(CommandError::new("instance_not_found"));
        }
        Ok((project, instance_key))
    }

    pub fn instance_logs(
        &self,
        project_id: &str,
        instance_id: &str,
        search: &str,
        errors_only: bool,
    ) -> Result<Vec<InstanceLogLine>, CommandError> {
        self.load_saved_instance(project_id, instance_id)?;
        let views = self
            .views
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let Some(lines) = views
            .get(project_id)
            .and_then(|view| view.logs.get(instance_id))
        else {
            return Ok(Vec::new());
        };
        let needle = (!search.is_empty()).then(|| search.to_lowercase());
        Ok(lines
            .lines
            .iter()
            .chain(lines.stdout_preview.iter())
            .chain(lines.stderr_preview.iter())
            .filter(|line| {
                (!errors_only || line.error_looking)
                    && needle
                        .as_ref()
                        .is_none_or(|needle| line.text.to_lowercase().contains(needle))
            })
            .cloned()
            .collect())
    }

    pub fn clear_instance_logs(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<(), CommandError> {
        self.load_saved_instance(project_id, instance_id)?;
        if let Ok(mut views) = self.views.lock() {
            if let Some(view) = views.get_mut(project_id) {
                view.logs.remove(instance_id);
            }
            Ok(())
        } else {
            Err(CommandError::new("store_unavailable"))
        }
    }

    pub fn instance_log_path(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<Option<PathBuf>, CommandError> {
        let (_, instance) = self.load_saved_instance(project_id, instance_id)?;
        let tx = match self.worker_tx(project_id) {
            Ok(tx) => tx,
            Err(error) if error.code == "project_not_found" => return Ok(None),
            Err(error) => return Err(error),
        };
        let (reply, result) = mpsc::channel();
        tx.send(WorkerCommand::LogPath(instance, reply))
            .map_err(|_| CommandError::new("store_unavailable"))?;
        result
            .recv()
            .map_err(|_| CommandError::new("store_unavailable"))
    }

    fn load_project(&self, id: &ProjectId) -> Result<Project, CommandError> {
        let store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        store
            .list()
            .map_err(CommandError::from)?
            .into_iter()
            .find(|summary| &summary.project.id == id)
            .map(|summary| summary.project)
            .ok_or_else(|| CommandError::new("project_not_found"))
    }

    fn worker_tx(&self, id: &str) -> Result<mpsc::Sender<WorkerCommand>, CommandError> {
        self.workers
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .get(id)
            .map(|worker| worker.tx.clone())
            .ok_or_else(|| CommandError::new("project_not_found"))
    }

    fn worker(
        &self,
        id: &str,
        project: Project,
    ) -> Result<mpsc::Sender<WorkerCommand>, CommandError> {
        let mut workers = self
            .workers
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        if let Some(worker) = workers.get(id) {
            return Ok(worker.tx.clone());
        }
        let (tx, rx) = mpsc::channel();
        let (events_tx, events_rx) = mpsc::channel();
        let mut store = ProjectStore::open(self.store_path.clone());
        let backend = self.backend.clone();
        let logs = self.logs.clone();
        let views = self.views.clone();
        let invalidations = self.invalidations.clone();
        let worker_id = id.to_owned();
        let instances = project
            .instances
            .iter()
            .map(|i| i.id.clone())
            .collect::<Vec<_>>();
        let locked_instances = store
            .list()
            .unwrap_or_default()
            .into_iter()
            .find(|p| p.project.id.as_str() == worker_id)
            .map(|p| {
                p.has_saved_overrides
                    .into_iter()
                    .filter_map(|(id, encrypted)| encrypted.then_some(id))
                    .collect::<std::collections::BTreeSet<_>>()
            })
            .unwrap_or_default();
        let join = thread::spawn(move || {
            let (wake_tx, wake_rx) = mpsc::sync_channel(1);
            let mut session = Session::new(
                project,
                backend.as_ref(),
                logs.as_ref(),
                &mut store,
                events_tx,
            );
            let event_invalidations = invalidations.clone();
            let event_views = views.clone();
            let event_worker_id = worker_id.clone();
            let event_thread = thread::spawn(move || {
                while let Ok(event) = events_rx.recv() {
                    match event.data {
                        SessionEventData::Urls(urls) => {
                            if let Ok(mut all) = event_views.lock()
                                && let Some(view) = all.get_mut(&event_worker_id)
                            {
                                if let Some(port) =
                                    urls.browser.as_deref().and_then(loopback_http_port)
                                {
                                    view.ports.insert(event.instance_id.to_string(), port);
                                } else {
                                    view.ports.remove(event.instance_id.as_str());
                                }
                            }
                            let _ = wake_tx.try_send(());
                        }
                        SessionEventData::Log(log) => {
                            if let Ok(mut all) = event_views.lock()
                                && let Some(view) = all.get_mut(&event_worker_id)
                            {
                                view.logs
                                    .entry(event.instance_id.to_string())
                                    .or_default()
                                    .push(InstanceLogLine {
                                        stream: match log.line.stream {
                                            stackpad_core::model::OutputStream::Stdout => "stdout",
                                            stackpad_core::model::OutputStream::Stderr => "stderr",
                                        }
                                        .to_owned(),
                                        timestamp: epoch_millis(),
                                        error_looking: log.error_looking,
                                        text: log.line.text,
                                    });
                            }
                        }
                        SessionEventData::LogPreview(line) => {
                            if let Ok(mut all) = event_views.lock()
                                && let Some(view) = all.get_mut(&event_worker_id)
                            {
                                view.logs
                                    .entry(event.instance_id.to_string())
                                    .or_default()
                                    .preview(InstanceLogLine {
                                        stream: match line.stream {
                                            stackpad_core::model::OutputStream::Stdout => "stdout",
                                            stackpad_core::model::OutputStream::Stderr => "stderr",
                                        }
                                        .to_owned(),
                                        timestamp: epoch_millis(),
                                        error_looking: false,
                                        text: line.text,
                                    });
                            }
                        }
                        SessionEventData::Status(status) => {
                            if let Ok(mut all) = event_views.lock()
                                && let Some(view) = all.get_mut(&event_worker_id)
                                && status.state() != InstanceState::Running
                            {
                                view.ports.remove(event.instance_id.as_str());
                                if matches!(
                                    status.state(),
                                    InstanceState::Starting
                                        | InstanceState::Exited
                                        | InstanceState::Failed
                                        | InstanceState::Stopped
                                ) && let Some(logs) =
                                    view.logs.get_mut(event.instance_id.as_str())
                                {
                                    logs.stdout_preview = None;
                                    logs.stderr_preview = None;
                                }
                            }
                            let _ = wake_tx.try_send(());
                        }
                        _ => {}
                    }
                }
            });
            loop {
                let command = match rx.recv_timeout(std::time::Duration::from_millis(50)) {
                    Ok(command) => Some(command),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let woken = wake_rx.try_recv().is_ok();
                update_projection(&session, &views, &worker_id, &instances);
                if woken {
                    publish_invalidation(&event_invalidations);
                }
                let Some(command) = command else { continue };
                match command {
                    WorkerCommand::Run(reply) => {
                        if let Ok(mut all) = views.lock()
                            && let Some(view) = all.get_mut(&worker_id)
                        {
                            for id in &instances {
                                if session.status(id).is_none_or(|status| {
                                    !matches!(
                                        status.state(),
                                        InstanceState::Running | InstanceState::Starting
                                    )
                                }) {
                                    view.ports.remove(id.as_str());
                                    view.exits.remove(id.as_str());
                                }
                            }
                        }
                        let result = session.run_all().map_err(|_| {
                            locked_instances.iter().any(|id| {
                                session
                                    .status(id)
                                    .is_some_and(|s| s.state() == InstanceState::Failed)
                            })
                        });
                        update_projection(&session, &views, &worker_id, &instances);
                        let _ = reply.send(result);
                    }
                    WorkerCommand::Start(id, reply) => {
                        let inactive = session.status(&id).is_none_or(|status| {
                            !matches!(
                                status.state(),
                                InstanceState::Running | InstanceState::Starting
                            )
                        });
                        if inactive
                            && let Ok(mut all) = views.lock()
                            && let Some(view) = all.get_mut(&worker_id)
                        {
                            view.ports.remove(id.as_str());
                        }
                        let result = session
                            .start(&id)
                            .map_err(|_| locked_instances.contains(&id));
                        update_projection(&session, &views, &worker_id, &instances);
                        let _ = reply.send(result);
                    }
                    WorkerCommand::StopInstance(id, reply) => {
                        let result = session.stop(&id).map_err(|_| ());
                        update_projection(&session, &views, &worker_id, &instances);
                        let _ = reply.send(result);
                    }
                    WorkerCommand::Stop(reply) => {
                        let result = session.stop_all().map_err(|_| ());
                        update_projection(&session, &views, &worker_id, &instances);
                        let _ = reply.send(result);
                    }
                    WorkerCommand::Shutdown(reply) => {
                        let result = session.stop_all().map_err(|_| ());
                        let _ = reply.send(result);
                        if result.is_ok() {
                            break;
                        }
                    }
                    WorkerCommand::Active(reply) => {
                        let active = instances.iter().any(|id| {
                            session.status(id).is_some_and(|s| {
                                matches!(
                                    s.state(),
                                    InstanceState::Starting | InstanceState::Running
                                )
                            })
                        });
                        let _ = reply.send(active);
                    }
                    WorkerCommand::Metrics(reply) => {
                        let metrics = instances
                            .iter()
                            .filter_map(|id| session.metrics(id).map(|m| (id.to_string(), m)))
                            .collect();
                        let _ = reply.send(metrics);
                    }
                    WorkerCommand::LogPath(id, reply) => {
                        let _ = reply.send(session.log_path(&id).map(Path::to_path_buf));
                    }
                }
            }
            drop(session);
            let _ = event_thread.join();
        });
        workers.insert(
            id.to_owned(),
            Worker {
                tx: tx.clone(),
                join: Some(join),
            },
        );
        Ok(tx)
    }
}

struct NullBackend;

fn publish_invalidation(listeners: &Arc<Mutex<Vec<mpsc::SyncSender<()>>>>) {
    if let Ok(mut listeners) = listeners.lock() {
        listeners.retain(|listener| match listener.try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(())) => true,
            Err(mpsc::TrySendError::Disconnected(())) => false,
        });
    }
}

fn update_projection(
    session: &Session<'_>,
    views: &Arc<Mutex<BTreeMap<String, WorkerView>>>,
    project_id: &str,
    instances: &[stackpad_core::model::InstanceId],
) {
    if let Ok(mut all) = views.lock() {
        let view = all
            .entry(project_id.to_owned())
            .or_insert_with(|| WorkerView {
                states: BTreeMap::new(),
                metrics: BTreeMap::new(),
                stopping: false,
                ports: BTreeMap::new(),
                exits: BTreeMap::new(),
                logs: BTreeMap::new(),
                running_since: None,
            });
        for id in instances {
            if let Some(status) = session.status(id) {
                view.states.insert(id.to_string(), status.state());
                if status.state() != InstanceState::Running {
                    view.metrics.remove(id.as_str());
                    view.ports.remove(id.as_str());
                }
                if let Some(exit) = status.exit() {
                    view.exits.insert(id.to_string(), exit.code);
                } else {
                    view.exits.remove(id.as_str());
                }
            }
        }
        let has_active_instance = view
            .states
            .values()
            .any(|state| matches!(state, InstanceState::Starting | InstanceState::Running));
        if has_active_instance {
            view.running_since.get_or_insert_with(Instant::now);
        } else {
            view.running_since = None;
        }
    }
}

fn loopback_http_port(url: &str) -> Option<u16> {
    let url = url.trim_start_matches(|ch: char| ch.is_ascii_control() || ch.is_whitespace());
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') {
        return None;
    }
    let (host, port) = authority.rsplit_once(':')?;
    if !matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "[::1]"
    ) {
        return None;
    }
    let port = port.parse::<u16>().ok()?;
    (port != 0).then_some(port)
}

impl ProcessBackend for NullBackend {
    fn start(
        &self,
        _: &stackpad_core::model::Instance,
        _: mpsc::Sender<ProcessEvent>,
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
    ) -> Result<ProcessMetrics, stackpad_core::process::ProcessError> {
        Err(stackpad_core::process::ProcessError::RunEnded)
    }
}

fn unix_seconds(time: SystemTime) -> Option<i64> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_secs()).ok(),
        Err(error) => i64::try_from(error.duration().as_secs())
            .ok()
            .map(|seconds| -seconds),
    }
}

fn stack_label(stack: DetectedStack) -> Option<&'static str> {
    match stack {
        DetectedStack::Unknown => None,
        DetectedStack::Node => Some("Node"),
        DetectedStack::Vite => Some("Vite"),
        DetectedStack::Expo => Some("Expo"),
        DetectedStack::Cargo => Some("Cargo"),
    }
}

fn project_status(view: Option<&WorkerView>, instances: &[Instance]) -> ProjectStatus {
    let mut running = false;
    let mut starting = false;
    let mut failed = false;
    for instance in instances {
        match view
            .and_then(|v| v.states.get(instance.id.as_str()))
            .copied()
            .unwrap_or(InstanceState::Idle)
        {
            InstanceState::Running => running = true,
            InstanceState::Starting => starting = true,
            InstanceState::Failed => failed = true,
            _ => {}
        }
    }
    if view.is_some_and(|v| v.stopping) {
        ProjectStatus::Stopping
    } else if running {
        ProjectStatus::Running
    } else if starting {
        ProjectStatus::Starting
    } else if failed {
        ProjectStatus::Failed
    } else {
        ProjectStatus::Stopped
    }
}
