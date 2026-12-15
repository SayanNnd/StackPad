use crate::model::{Instance, InstanceId, LogLine, ProcessExit, ProcessMetrics};
use std::sync::mpsc::Sender;

pub trait ProcessHandle: Send + Sync {}

/// Point-in-time observation of whether a PID belongs to a run's process tree.
///
/// A `true` result does not authorize relay I/O or guarantee membership after
/// the observation. If the call overlaps `Stop`, `true` may linearize at its
/// final stop/registry check before stop takes effect. Callers must invalidate
/// or synchronize relay traffic separately.
pub type RunProcessMembership = Box<dyn Fn(u32) -> bool + Send + Sync>;

pub trait ProcessBackend: Send + Sync {
    fn start(
        &self,
        instance: &Instance,
        events: Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError>;
    fn stop(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError>;
    fn stop_all(&self) -> Result<(), ProcessError>;
    fn sample_metrics(&self, run: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError>;
    fn run_process_membership(&self, _run: &dyn ProcessHandle) -> Option<RunProcessMembership> {
        None
    }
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
pub use windows::{
    PrivateWindowsChild, make_windows_backend, make_windows_cargo_terminal_backend,
    start_private_windows_child,
};
