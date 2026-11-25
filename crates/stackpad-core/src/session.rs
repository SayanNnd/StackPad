use crate::{
    classify,
    logstore::{LogStore, LogStoreError},
    model::{
        Instance, InstanceId, InstanceState, InstanceStatus, LogLine, ProcessMetrics, Project,
    },
    process::{ProcessBackend, ProcessEvent, ProcessHandle},
    store::ProjectStore,
    urlscan::InstanceUrls,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::mpsc::{self, Sender},
    thread::{self, JoinHandle},
};

pub struct SessionLogLine {
    pub line: LogLine,
    pub error_looking: bool,
    pub save_error: Option<LogStoreError>,
}
pub struct LogOpenWarning {
    pub error: LogStoreError,
}
pub enum SessionEventData {
    Status(InstanceStatus),
    Log(SessionLogLine),
    Urls(InstanceUrls),
    LogOpenWarning(LogOpenWarning),
}
pub struct SessionEvent {
    pub instance_id: InstanceId,
    pub data: SessionEventData,
}
#[derive(Debug)]
pub enum SessionError {
    Unsupported,
}
basic_error!(SessionError, "session operation unavailable");

fn redact(text: &str, secrets: &[String]) -> String {
    if secrets.iter().any(|secret| "[REDACTED]".contains(secret)) {
        let mut safe = text.to_owned();
        for secret in secrets {
            let mut offset = 0;
            while let Some(found) = safe[offset..].find(secret) {
                let start = offset + found;
                safe.replace_range(start..start + secret.len(), "*");
                offset = start + 1;
                if offset > safe.len() {
                    break;
                }
            }
        }
        return safe;
    }

    let mut ranges = Vec::new();
    for secret in secrets {
        for (start, _) in text.match_indices(secret) {
            ranges.push((start, start + secret.len()));
        }
    }
    ranges.sort_unstable();
    let mut safe = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end) in ranges {
        if start > cursor {
            safe.push_str(&text[cursor..start]);
        }
        if end > cursor {
            safe.push_str("[REDACTED]");
            cursor = end;
        }
    }
    safe.push_str(&text[cursor..]);
    safe
}

struct Run {
    handle: Box<dyn ProcessHandle>,
    drain: JoinHandle<()>,
}

pub struct Session<'a> {
    backend: &'a dyn ProcessBackend,
    _services: (&'a LogStore, &'a mut ProjectStore),
    project: Project,
    events: Sender<SessionEvent>,
    statuses: BTreeMap<InstanceId, InstanceStatus>,
    runs: BTreeMap<InstanceId, Run>,
    log_paths: BTreeMap<InstanceId, PathBuf>,
}

impl<'a> Session<'a> {
    pub fn new(
        project: Project,
        backend: &'a dyn ProcessBackend,
        logs: &'a LogStore,
        store: &'a mut ProjectStore,
        events: Sender<SessionEvent>,
    ) -> Self {
        let statuses = project
            .instances
            .iter()
            .map(|instance| {
                (
                    instance.id.clone(),
                    InstanceStatus::new(InstanceState::Idle),
                )
            })
            .collect();
        Self {
            backend,
            _services: (logs, store),
            project,
            events,
            statuses,
            runs: BTreeMap::new(),
            log_paths: BTreeMap::new(),
        }
    }

    fn emit_status(&self, id: &InstanceId) {
        if let Some(status) = self.statuses.get(id) {
            let _ = self.events.send(SessionEvent {
                instance_id: id.clone(),
                data: SessionEventData::Status(status.snapshot()),
            });
        }
    }

    pub fn start(&mut self, id: &InstanceId) -> Result<(), SessionError> {
        let instance = self
            .project
            .instances
            .iter()
            .find(|instance| &instance.id == id)
            .ok_or(SessionError::Unsupported)?;
        let Some(status) = self.statuses.get(id) else {
            return Err(SessionError::Unsupported);
        };
        if matches!(
            status.state(),
            InstanceState::Exited | InstanceState::Failed | InstanceState::Stopped
        ) && let Some(run) = self.runs.remove(id)
        {
            drop(run.handle);
            let _ = run.drain.join();
        }
        let Some(status) = self.statuses.get(id) else {
            return Err(SessionError::Unsupported);
        };
        if self.runs.contains_key(id)
            || !matches!(
                status.state(),
                InstanceState::Idle
                    | InstanceState::Exited
                    | InstanceState::Failed
                    | InstanceState::Stopped
            )
        {
            return Err(SessionError::Unsupported);
        }
        let starting = InstanceStatus::new(status.state());
        if !starting.transition(InstanceState::Starting, None) {
            return Err(SessionError::Unsupported);
        }
        self.statuses.insert(id.clone(), starting);
        self.emit_status(id);
        self.log_paths.remove(id);
        let (mut log, open_error) = match self._services.0.open(&self.project.id, id) {
            Ok(log) => {
                self.log_paths.insert(id.clone(), log.path().to_path_buf());
                (Some(log), None)
            }
            Err(error) => (None, Some(error)),
        };
        if let Some(error) = open_error {
            let _ = self.events.send(SessionEvent {
                instance_id: id.clone(),
                data: SessionEventData::LogOpenWarning(LogOpenWarning { error }),
            });
        }
        let (sender, receiver) = mpsc::channel();
        let handle = match self.backend.start(instance, sender) {
            Ok(handle) => handle,
            Err(_) => {
                if let Some(status) = self.statuses.get(id) {
                    let _ = status.transition(InstanceState::Failed, None);
                }
                self.emit_status(id);
                return Err(SessionError::Unsupported);
            }
        };
        let Some(status) = self.statuses.get(id) else {
            drop(handle);
            return Err(SessionError::Unsupported);
        };
        if !status.transition(InstanceState::Running, None) {
            drop(handle);
            return Err(SessionError::Unsupported);
        }
        self.emit_status(id);

        let events = self.events.clone();
        let instance_id = id.clone();
        let status = self.statuses.get(id).map(InstanceStatus::share);
        let secrets: Vec<String> = instance
            .environment
            .values()
            .filter(|value| !value.is_empty())
            .cloned()
            .collect();
        let drain = thread::spawn(move || {
            let mut log = log.take();
            while let Ok(event) = receiver.recv() {
                match event {
                    ProcessEvent::Line { mut line, .. } => {
                        line.text = redact(&line.text, &secrets);
                        let save_error = match log.as_mut().map(|file| file.append(&line)) {
                            Some(Err(error)) => {
                                log = None;
                                Some(error)
                            }
                            Some(Ok(())) | None => None,
                        };
                        let _ = events.send(SessionEvent {
                            instance_id: instance_id.clone(),
                            data: SessionEventData::Log(SessionLogLine {
                                error_looking: classify::is_error_looking(&line.text),
                                line,
                                save_error,
                            }),
                        });
                    }
                    ProcessEvent::Exited { exit, .. } => {
                        let state = if exit.cause == crate::model::ProcessExitCause::RequestedStop {
                            InstanceState::Stopped
                        } else if exit.code == 0 {
                            InstanceState::Exited
                        } else {
                            InstanceState::Failed
                        };
                        if let Some(status) = &status {
                            let _ = status.transition(state, Some(exit.clone()));
                        }
                        let _ = events.send(SessionEvent {
                            instance_id: instance_id.clone(),
                            data: SessionEventData::Status(InstanceStatus::with_exit(state, exit)),
                        });
                    }
                }
            }
        });
        self.runs.insert(id.clone(), Run { handle, drain });
        Ok(())
    }

    pub fn stop(&mut self, id: &InstanceId) -> Result<(), SessionError> {
        let Some(status) = self.statuses.get(id) else {
            return Err(SessionError::Unsupported);
        };
        if !self
            .project
            .instances
            .iter()
            .any(|instance| &instance.id == id)
        {
            return Err(SessionError::Unsupported);
        }
        if matches!(
            status.state(),
            InstanceState::Exited | InstanceState::Failed | InstanceState::Stopped
        ) {
            return Ok(());
        }
        let Some(run) = self.runs.get(id) else {
            return Ok(());
        };
        self.backend
            .stop(run.handle.as_ref())
            .map_err(|_| SessionError::Unsupported)?;
        let run = self.runs.remove(id);
        if let Some(run) = run {
            drop(run.handle);
            let _ = run.drain.join();
        }
        Ok(())
    }

    pub fn run_all(&mut self) -> Result<(), SessionError> {
        let ids: Vec<_> = self
            .project
            .instances
            .iter()
            .filter_map(|instance| {
                self.statuses
                    .get(&instance.id)
                    .filter(|status| {
                        !matches!(
                            status.state(),
                            InstanceState::Starting | InstanceState::Running
                        )
                    })
                    .map(|_| instance.id.clone())
            })
            .collect();
        let mut first_error = None;
        for id in ids {
            if let Err(error) = self.start(&id)
                && first_error.is_none()
            {
                first_error = Some(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    pub fn stop_all(&mut self) -> Result<(), SessionError> {
        Err(SessionError::Unsupported)
    }

    fn stop_runs(&mut self) -> Result<(), SessionError> {
        let runs = std::mem::take(&mut self.runs);
        let mut failed = false;
        for (_, run) in runs {
            if self.backend.stop(run.handle.as_ref()).is_err() {
                failed = true;
            }
            drop(run.handle);
            let _ = run.drain.join();
        }
        if failed {
            Err(SessionError::Unsupported)
        } else {
            Ok(())
        }
    }

    pub fn restart(&mut self, id: &InstanceId) -> Result<(), SessionError> {
        let _ = id;
        Err(SessionError::Unsupported)
    }
    pub fn add_instance(&mut self, _: Instance) -> Result<(), SessionError> {
        Err(SessionError::Unsupported)
    }
    pub fn update_instance(&mut self, _: Instance) -> Result<(), SessionError> {
        Err(SessionError::Unsupported)
    }
    pub fn status(&self, id: &InstanceId) -> Option<&InstanceStatus> {
        self.statuses.get(id)
    }
    pub fn log_path(&self, id: &InstanceId) -> Option<&Path> {
        self.log_paths.get(id).map(PathBuf::as_path)
    }
    pub fn metrics(&self, id: &InstanceId) -> Option<ProcessMetrics> {
        let _ = id;
        None
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let _ = self.stop_runs();
    }
}
