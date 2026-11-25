use crate::{
    logstore::{LogStore, LogStoreError},
    model::{Instance, InstanceId, InstanceStatus, LogLine, ProcessMetrics, Project},
    process::ProcessBackend,
    store::ProjectStore,
    urlscan::InstanceUrls,
};
use std::{path::Path, sync::mpsc::Sender};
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
macro_rules! unsupported_method {
    ($name:ident($($arg:ident: $type:ty),*)) => {
        pub fn $name(&mut self, $($arg: $type),*) -> Result<(), SessionError> {
            Err(SessionError::Unsupported)
        }
    };
}
pub struct Session<'a> {
    _services: (&'a dyn ProcessBackend, &'a LogStore, &'a mut ProjectStore),
    _project: Project,
    _events: Sender<SessionEvent>,
}
impl<'a> Session<'a> {
    pub fn new(
        project: Project,
        backend: &'a dyn ProcessBackend,
        logs: &'a LogStore,
        store: &'a mut ProjectStore,
        events: Sender<SessionEvent>,
    ) -> Self {
        Self {
            _services: (backend, logs, store),
            _project: project,
            _events: events,
        }
    }
    unsupported_method!(run_all());
    unsupported_method!(stop_all());
    unsupported_method!(start(_id: &InstanceId));
    unsupported_method!(stop(_id: &InstanceId));
    unsupported_method!(restart(_id: &InstanceId));
    unsupported_method!(add_instance(_instance: Instance));
    unsupported_method!(update_instance(_instance: Instance));
    pub fn status(&self, _: &InstanceId) -> Option<&InstanceStatus> {
        None
    }
    pub fn log_path(&self, _: &InstanceId) -> Option<&Path> {
        None
    }
    pub fn metrics(&self, _: &InstanceId) -> Option<ProcessMetrics> {
        None
    }
}
