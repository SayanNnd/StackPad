use crate::model::{Instance, InstanceId, LogLine, ProcessExit, ProcessMetrics};
use std::sync::mpsc::Sender;

pub trait ProcessHandle: Send + Sync {}

pub trait ProcessBackend: Send + Sync {
    fn start(
        &self,
        instance: &Instance,
        events: Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError>;
    fn stop(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError>;
    fn stop_all(&self) -> Result<(), ProcessError>;
    fn sample_metrics(&self, run: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError>;
}

pub enum ProcessEvent {
    Line {
        instance_id: InstanceId,
        line: LogLine,
    },
    LogPreview {
        instance_id: InstanceId,
        line: LogLine,
    },
    Exited {
        instance_id: InstanceId,
        exit: ProcessExit,
    },
}

#[derive(Debug)]
pub enum ProcessError {
    Launch(std::io::Error),
    Stop(std::io::Error),
    InvalidRunToken,
    RunEnded,
    MetricsUnavailable,
}

basic_display!(
    ProcessError,
    Self::Launch(_) => "process launch failed",
    Self::Stop(_) => "process stop failed",
    Self::InvalidRunToken => "invalid process run token",
    Self::RunEnded => "process run has ended",
    Self::MetricsUnavailable => "process metrics unavailable"
);
io_source!(ProcessError, Self::Launch(source) | Self::Stop(source) => source);

#[cfg(windows)]
mod windows;

#[cfg(windows)]
mod cargo_terminal;

#[cfg(windows)]
pub use cargo_terminal::run_cargo_terminal_helper;

#[cfg(windows)]
pub use windows::{make_windows_backend, make_windows_cargo_terminal_backend};
