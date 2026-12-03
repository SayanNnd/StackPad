use std::{
    collections::BTreeMap,
    fmt,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU8, Ordering},
    },
    time::SystemTime,
};
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IdError {
    Empty,
}
basic_error!(IdError, "ID must not be empty");
macro_rules! id_type {
    ($name:ident) => {
        #[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
        pub struct $name(String);
        impl $name {
            pub fn new(value: String) -> Result<Self, IdError> {
                if value.is_empty() {
                    Err(IdError::Empty)
                } else {
                    Ok(Self(value))
                }
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}
id_type!(ProjectId);
id_type!(InstanceId);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DetectedStack {
    Unknown,
    Node,
    Vite,
    Expo,
    Cargo,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Command {
    pub executable: PathBuf,
    pub args: Vec<String>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DetectedInstanceDraft {
    pub name: String,
    pub working_dir: PathBuf,
    pub stack: DetectedStack,
    pub command: Command,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub id: InstanceId,
    pub name: String,
    pub working_dir: PathBuf,
    pub stack: DetectedStack,
    pub command: Command,
    pub flags: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub manual_url: Option<String>,
}
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub root: PathBuf,
    pub instances: Vec<Instance>,
    pub last_run: Option<SystemTime>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstanceState {
    Idle,
    Starting,
    Running,
    Exited,
    Failed,
    Stopped,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LogLine {
    pub stream: OutputStream,
    pub text: String,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessExitCause {
    Unrequested,
    RequestedStop,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProcessExit {
    pub code: u32,
    pub forced: bool,
    pub cause: ProcessExitCause,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessMetrics {
    pub cpu_percent: Option<f64>,
    pub working_set_bytes: u64,
}
pub struct InstanceStatus {
    inner: Arc<InstanceStatusInner>,
}
struct InstanceStatusInner {
    state: AtomicU8,
    exit: OnceLock<ProcessExit>,
}
impl InstanceStatus {
    pub(crate) fn new(state: InstanceState) -> Self {
        Self {
            inner: Arc::new(InstanceStatusInner {
                state: AtomicU8::new(state as u8),
                exit: OnceLock::new(),
            }),
        }
    }
    pub(crate) fn with_exit(state: InstanceState, exit: ProcessExit) -> Self {
        let status = Self::new(state);
        let _ = status.inner.exit.set(exit);
        status
    }
    pub(crate) fn share(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
    pub(crate) fn transition(&self, next: InstanceState, exit: Option<ProcessExit>) -> bool {
        let current = self.state();
        let valid = match current {
            InstanceState::Idle
            | InstanceState::Exited
            | InstanceState::Failed
            | InstanceState::Stopped => next == InstanceState::Starting && exit.is_none(),
            InstanceState::Starting => {
                matches!(next, InstanceState::Running | InstanceState::Failed) && exit.is_none()
            }
            InstanceState::Running => {
                let mapped = exit.as_ref().map(|exit| {
                    if exit.cause == ProcessExitCause::RequestedStop {
                        InstanceState::Stopped
                    } else if exit.code == 0 {
                        InstanceState::Exited
                    } else {
                        InstanceState::Failed
                    }
                });
                mapped == Some(next)
            }
        };
        if !valid {
            return false;
        }
        if let Some(exit) = exit
            && self.inner.exit.set(exit).is_err()
        {
            return false;
        }
        self.inner.state.store(next as u8, Ordering::Release);
        true
    }
    pub(crate) fn snapshot(&self) -> Self {
        match self.exit() {
            Some(exit) => Self::with_exit(self.state(), exit.clone()),
            None => Self::new(self.state()),
        }
    }
    pub fn state(&self) -> InstanceState {
        match self.inner.state.load(Ordering::Acquire) {
            0 => InstanceState::Idle,
            1 => InstanceState::Starting,
            2 => InstanceState::Running,
            3 => InstanceState::Exited,
            4 => InstanceState::Failed,
            _ => InstanceState::Stopped,
        }
    }
    pub fn exit(&self) -> Option<&ProcessExit> {
        self.inner.exit.get()
    }
}

#[cfg(test)]
mod transition_tests {
    use super::*;

    fn exit(code: u32, cause: ProcessExitCause, forced: bool) -> ProcessExit {
        ProcessExit {
            code,
            forced,
            cause,
        }
    }

    #[test]
    fn transition_table_matches_frozen_contract() {
        let states = [
            InstanceState::Idle,
            InstanceState::Starting,
            InstanceState::Running,
            InstanceState::Exited,
            InstanceState::Failed,
            InstanceState::Stopped,
        ];
        let exits = [
            None,
            Some(exit(0, ProcessExitCause::Unrequested, false)),
            Some(exit(7, ProcessExitCause::Unrequested, false)),
            Some(exit(0, ProcessExitCause::RequestedStop, false)),
            Some(exit(7, ProcessExitCause::RequestedStop, true)),
        ];

        for current in states {
            for next in states {
                for candidate in &exits {
                    let expected = match current {
                        InstanceState::Idle
                        | InstanceState::Exited
                        | InstanceState::Failed
                        | InstanceState::Stopped => {
                            next == InstanceState::Starting && candidate.is_none()
                        }
                        InstanceState::Starting => {
                            matches!(next, InstanceState::Running | InstanceState::Failed)
                                && candidate.is_none()
                        }
                        InstanceState::Running => match candidate {
                            Some(exit) if exit.cause == ProcessExitCause::RequestedStop => {
                                next == InstanceState::Stopped
                            }
                            Some(exit) if exit.code == 0 => next == InstanceState::Exited,
                            Some(_) => next == InstanceState::Failed,
                            None => false,
                        },
                    };
                    let status = InstanceStatus::new(current);
                    assert_eq!(
                        status.transition(next, candidate.clone()),
                        expected,
                        "{current:?} -> {next:?} with {candidate:?}"
                    );
                    assert_eq!(status.state(), if expected { next } else { current });
                    assert_eq!(
                        status.exit(),
                        if expected { candidate.as_ref() } else { None }
                    );
                }
            }
        }
    }

    #[test]
    fn rejected_transitions_preserve_existing_exit_and_do_not_consume_empty_exit_slot() {
        let original = exit(19, ProcessExitCause::Unrequested, true);
        let status = InstanceStatus::with_exit(InstanceState::Running, original.clone());
        assert!(!status.transition(InstanceState::Failed, None));
        assert!(!status.transition(
            InstanceState::Stopped,
            Some(exit(0, ProcessExitCause::Unrequested, false)),
        ));
        assert_eq!(status.state(), InstanceState::Running);
        assert_eq!(status.exit(), Some(&original));

        let status = InstanceStatus::new(InstanceState::Starting);
        assert!(!status.transition(
            InstanceState::Running,
            Some(exit(0, ProcessExitCause::Unrequested, false)),
        ));
        assert!(status.transition(InstanceState::Running, None));
        let accepted = exit(0, ProcessExitCause::Unrequested, false);
        assert!(status.transition(InstanceState::Exited, Some(accepted.clone())));
        assert_eq!(status.state(), InstanceState::Exited);
        assert_eq!(status.exit(), Some(&accepted));
    }
}
