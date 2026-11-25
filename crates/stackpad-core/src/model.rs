use std::{collections::BTreeMap, fmt, path::PathBuf, time::SystemTime};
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
    state: InstanceState,
    exit: Option<ProcessExit>,
}
impl InstanceStatus {
    pub fn state(&self) -> InstanceState {
        self.state
    }
    pub fn exit(&self) -> Option<&ProcessExit> {
        self.exit.as_ref()
    }
}
