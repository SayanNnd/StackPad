use crate::{
    classify,
    logstore::{LogStore, LogStoreError},
    model::{
        Instance, InstanceId, InstanceState, InstanceStatus, LogLine, ProcessMetrics, Project,
    },
    process::{ProcessBackend, ProcessEvent, ProcessHandle, RunProcessMembership},
    store::ProjectStore,
    urlscan::{InstanceUrls, UrlScanner},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::mpsc::{self, Sender},
    thread::{self, JoinHandle},
    time::SystemTime,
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
    LogPreview(LogLine),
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
    let mut ranges = Vec::new();
    for (start, _) in text.char_indices() {
        for secret in secrets {
            if text[start..].starts_with(secret) {
                ranges.push((start, start + secret.len()));
            }
        }
    }
    ranges.sort_unstable();
    let marker = if secrets.iter().any(|secret| "[REDACTED]".contains(secret)) {
        "*"
    } else {
        "[REDACTED]"
    };
    let mut safe = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut ranges = ranges.into_iter().peekable();
    while let Some((start, mut end)) = ranges.next() {
        while let Some(&(next_start, next_end)) = ranges.peek() {
            if next_start >= end {
                break;
            }
            end = end.max(next_end);
            ranges.next();
        }
        safe.push_str(&text[cursor..start]);
        safe.push_str(marker);
        cursor = end;
    }
    safe.push_str(&text[cursor..]);
    safe
}

fn redact_preview(text: &str, secrets: &[String]) -> String {
    let mut end = text.len();
    for (start, _) in text.char_indices() {
        let suffix = &text[start..];
        if secrets
            .iter()
            .any(|secret| suffix.len() < secret.len() && secret.starts_with(suffix))
        {
            end = end.min(start);
        }
    }
    loop {
        let previous = end;
        for (start, _) in text.char_indices() {
            if start >= end {
                break;
            }
            for secret in secrets {
                if start + secret.len() > end && text[start..].starts_with(secret) {
                    end = end.min(start);
                }
            }
        }
        if end == previous {
            break;
        }
    }
    redact(&text[..end], secrets)
}

struct Run {
    handle: Box<dyn ProcessHandle>,
    drain: JoinHandle<()>,
}

pub struct PreparedLaunch(Instance);

impl PreparedLaunch {
    pub fn new(instance: Instance) -> Self {
        Self(instance)
    }
}

impl Drop for PreparedLaunch {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        for value in self.0.environment.values_mut() {
            value.zeroize();
        }
    }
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
    pub fn run_process_membership(&self, id: &InstanceId) -> Option<RunProcessMembership> {
        let run = self.runs.get(id)?;
        self.backend.run_process_membership(run.handle.as_ref())
    }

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

    fn saved_instance(&self, id: &InstanceId) -> Result<Option<Instance>, SessionError> {
        let store = &*self._services.1;
        let summaries = store.list().map_err(|_| SessionError::Unsupported)?;
        let Some(summary) = summaries
            .into_iter()
            .find(|summary| summary.project.id == self.project.id)
        else {
            return Ok(None);
        };
        if !summary
            .project
            .instances
            .iter()
            .any(|instance| &instance.id == id)
        {
            return Err(SessionError::Unsupported);
        }
        if store.is_unlocked() {
            let projects = store
                .list_unlocked()
                .map_err(|_| SessionError::Unsupported)?;
            let project = projects
                .into_iter()
                .find(|project| project.id == self.project.id)
                .ok_or(SessionError::Unsupported)?;
            return project
                .instances
                .into_iter()
                .find(|instance| &instance.id == id)
                .map(Some)
                .ok_or(SessionError::Unsupported);
        }
        if summary.has_saved_overrides.get(id).copied().unwrap_or(true) {
            return Err(SessionError::Unsupported);
        }
        summary
            .project
            .instances
            .into_iter()
            .find(|instance| &instance.id == id)
            .map(Some)
            .ok_or(SessionError::Unsupported)
    }

    pub fn start(&mut self, id: &InstanceId) -> Result<(), SessionError> {
        self.start_resolved(id, None)
    }

    pub fn start_prepared(
        &mut self,
        id: &InstanceId,
        prepared: PreparedLaunch,
    ) -> Result<(), SessionError> {
        if &prepared.0.id != id {
            return Err(SessionError::Unsupported);
        }
        self.start_resolved(id, Some(prepared))
    }

    fn start_resolved(
        &mut self,
        id: &InstanceId,
        prepared: Option<PreparedLaunch>,
    ) -> Result<(), SessionError> {
        let instance = PreparedLaunch(
            self.project
                .instances
                .iter()
                .find(|instance| &instance.id == id)
                .cloned()
                .ok_or(SessionError::Unsupported)?,
        );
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
        let mut instance = match prepared.map_or_else(
            || {
                self.saved_instance(id)
                    .map(|value| value.map(PreparedLaunch))
            },
            |value| Ok(Some(value)),
        ) {
            Ok(Some(resolved)) => resolved,
            Ok(None) => instance,
            Err(error) => {
                if let Some(status) = self.statuses.get(id) {
                    let _ = status.transition(InstanceState::Failed, None);
                }
                self.emit_status(id);
                return Err(error);
            }
        };
        self.log_paths.remove(id);
        let (mut log, open_error) = match self
            ._services
            .0
            .open_named(&self.project.name, &instance.0.name)
        {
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
        let handle = match self.backend.start(&instance.0, sender) {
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
        let started_at = SystemTime::now();
        self.emit_status(id);

        let events = self.events.clone();
        let instance_id = id.clone();
        let status = self.statuses.get(id).map(InstanceStatus::share);
        let secrets = zeroize::Zeroizing::new(
            std::mem::take(&mut instance.0.environment)
                .into_values()
                .filter(|value| !value.is_empty())
                .collect::<Vec<String>>(),
        );
        let manual_url = instance.0.manual_url.clone();
        let drain = thread::spawn(move || {
            let mut log = log.take();
            let mut urls = UrlScanner::new(manual_url);
            while let Ok(event) = receiver.recv() {
                match event {
                    ProcessEvent::LogPreview { mut line, .. } => {
                        line.text = redact_preview(&line.text, &secrets);
                        let _ = events.send(SessionEvent {
                            instance_id: instance_id.clone(),
                            data: SessionEventData::LogPreview(line),
                        });
                    }
                    ProcessEvent::Line { mut line, .. } => {
                        line.text = redact(&line.text, &secrets);
                        let save_error = match log.as_mut().map(|file| file.append(&line)) {
                            Some(Err(error)) => {
                                log = None;
                                Some(error)
                            }
                            Some(Ok(())) | None => None,
                        };
                        let url_event = urls.scan(&line.text).filter(|found| {
                            !found.browser.as_ref().is_some_and(|url| {
                                secrets.iter().any(|secret| url.contains(secret))
                            }) && !found.expo.as_ref().is_some_and(|url| {
                                secrets.iter().any(|secret| url.contains(secret))
                            })
                        });
                        let _ = events.send(SessionEvent {
                            instance_id: instance_id.clone(),
                            data: SessionEventData::Log(SessionLogLine {
                                error_looking: classify::is_error_looking(&line.text),
                                line,
                                save_error,
                            }),
                        });
                        if let Some(found) = url_event {
                            let _ = events.send(SessionEvent {
                                instance_id: instance_id.clone(),
                                data: SessionEventData::Urls(found),
                            });
                        }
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
        // Saving metadata is best effort once the process is live.
        let _ = self
            ._services
            .1
            .record_last_run(&self.project.id, started_at);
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
        let ids: Vec<_> = self.runs.keys().cloned().collect();
        let mut first_error = None;
        for id in ids {
            if let Err(error) = self.stop(&id)
                && first_error.is_none()
            {
                first_error = Some(error);
            }
        }
        first_error.map_or(Ok(()), Err)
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
        self.stop(id)?;
        self.start(id)
    }
    pub fn add_instance(&mut self, instance: Instance) -> Result<(), SessionError> {
        if self.statuses.contains_key(&instance.id) {
            return Err(SessionError::Unsupported);
        }
        let store = &mut *self._services.1;
        let summaries = store.list().map_err(|_| SessionError::Unsupported)?;
        let saved = summaries
            .iter()
            .any(|summary| summary.project.id == self.project.id);
        if saved {
            if store.is_unlocked() {
                let mut projects = store
                    .list_unlocked()
                    .map_err(|_| SessionError::Unsupported)?;
                let project = projects
                    .iter_mut()
                    .find(|project| project.id == self.project.id)
                    .ok_or(SessionError::Unsupported)?;
                project.instances.push(instance.clone());
                store
                    .update(project)
                    .map_err(|_| SessionError::Unsupported)?;
            } else {
                store
                    .add_instance_metadata(&self.project.id, &instance)
                    .map_err(|_| SessionError::Unsupported)?;
            }
        }
        self.insert_instance(instance)
    }

    pub fn insert_instance(&mut self, instance: Instance) -> Result<(), SessionError> {
        if self.statuses.contains_key(&instance.id) {
            return Err(SessionError::Unsupported);
        }
        self.project.instances.push(instance.clone());
        self.statuses
            .insert(instance.id, InstanceStatus::new(InstanceState::Idle));
        Ok(())
    }
    pub fn update_instance(&mut self, instance: Instance) -> Result<(), SessionError> {
        if !self.statuses.contains_key(&instance.id) {
            return Err(SessionError::Unsupported);
        }
        let store = &mut *self._services.1;
        let summaries = store.list().map_err(|_| SessionError::Unsupported)?;
        let saved = summaries
            .iter()
            .any(|summary| summary.project.id == self.project.id);
        if saved {
            let mut projects = if store.is_unlocked() {
                store
                    .list_unlocked()
                    .map_err(|_| SessionError::Unsupported)?
            } else {
                if !instance.environment.is_empty() {
                    return Err(SessionError::Unsupported);
                }
                summaries
                    .into_iter()
                    .map(|summary| summary.project)
                    .collect()
            };
            let project = projects
                .iter_mut()
                .find(|project| project.id == self.project.id)
                .ok_or(SessionError::Unsupported)?;
            let target = project
                .instances
                .iter_mut()
                .find(|current| current.id == instance.id)
                .ok_or(SessionError::Unsupported)?;
            *target = instance.clone();
            if store.is_unlocked() {
                store
                    .update(project)
                    .map_err(|_| SessionError::Unsupported)?;
            } else {
                store
                    .update_metadata(project)
                    .map_err(|_| SessionError::Unsupported)?;
            }
        }
        if let Some(target) = self
            .project
            .instances
            .iter_mut()
            .find(|current| current.id == instance.id)
        {
            *target = instance;
        } else {
            return Err(SessionError::Unsupported);
        }
        Ok(())
    }
    pub fn status(&self, id: &InstanceId) -> Option<&InstanceStatus> {
        self.statuses.get(id)
    }
    pub fn log_path(&self, id: &InstanceId) -> Option<&Path> {
        self.log_paths.get(id).map(PathBuf::as_path)
    }
    pub fn metrics(&self, id: &InstanceId) -> Option<ProcessMetrics> {
        if self.statuses.get(id)?.state() != InstanceState::Running {
            return None;
        }
        let run = self.runs.get(id)?;
        self.backend.sample_metrics(run.handle.as_ref()).ok()
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let _ = self.stop_runs();
    }
}
