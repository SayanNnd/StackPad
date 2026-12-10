use crate::{
    GitHubClonePlan, plan_github_clone, valid_github_clone_branch, valid_github_clone_destination,
};
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    time::Duration,
};

use crate::ProjectDraft;

use stackpad_core::{
    model::{Command, DetectedStack, Instance, InstanceId, OutputStream, ProcessExitCause},
    process::{ProcessBackend, ProcessError, ProcessEvent},
};

static NEXT_STAGING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[doc(hidden)]
#[derive(Default)]
pub struct CloneCommitGate {
    state: AtomicU8,
}

impl CloneCommitGate {
    pub fn cancel(&self) -> bool {
        self.state
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub fn claim_commit(&self) -> bool {
        self.state
            .compare_exchange(0, 2, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

trait CloneCancellation {
    fn cancelled(&self) -> bool;
    fn claim(&self) -> bool;
}

impl CloneCancellation for CloneCommitGate {
    fn cancelled(&self) -> bool {
        self.state.load(Ordering::SeqCst) == 1
    }

    fn claim(&self) -> bool {
        self.claim_commit()
    }
}

#[cfg(test)]
impl CloneCancellation for AtomicBool {
    fn cancelled(&self) -> bool {
        self.load(Ordering::SeqCst)
    }

    fn claim(&self) -> bool {
        !self.cancelled()
    }
}

impl<T: CloneCancellation> CloneCancellation for std::sync::Arc<T> {
    fn cancelled(&self) -> bool {
        self.as_ref().cancelled()
    }

    fn claim(&self) -> bool {
        self.as_ref().claim()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubCloneError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddProjectAttempt(u64);

pub fn preview_github_clone(
    input: &str,
    destination_name: &str,
) -> Result<crate::GitHubClonePreview, crate::GitHubClonePlanError> {
    plan_github_clone(input, destination_name).map(|plan| (&plan).into())
}

impl AddProjectAttempt {
    pub fn new(generation: u64) -> Self {
        Self(generation)
    }

    pub fn complete(
        self,
        current: &Self,
        result: Result<Option<ProjectDraft>, GitHubCloneError>,
    ) -> Option<Result<Option<ProjectDraft>, GitHubCloneError>> {
        (self == *current).then_some(result)
    }
}

pub fn add_project_clone(
    plan: &GitHubClonePlan,
    parent: &Path,
    confirmed: bool,
    clone: impl FnOnce(&Path) -> Result<(), GitHubCloneError>,
) -> Result<Option<ProjectDraft>, GitHubCloneError> {
    if confirmed {
        return Ok(None);
    }
    add_project_clone_with_detector(plan, parent, clone, crate::detect_project)
}

#[doc(hidden)]
pub fn add_project_clone_with_detector(
    plan: &GitHubClonePlan,
    parent: &Path,
    clone: impl FnOnce(&Path) -> Result<(), GitHubCloneError>,
    detect: impl FnOnce(&Path) -> Result<ProjectDraft, crate::CommandError>,
) -> Result<Option<ProjectDraft>, GitHubCloneError> {
    let draft = clone_github_repository_staged(
        plan,
        parent,
        &CloneCommitGate::default(),
        |_, _, staging| clone(staging),
        |_| {},
        detect,
    )?;
    Ok(Some(draft))
}

fn rebase_draft(
    mut draft: ProjectDraft,
    staging: &Path,
    destination: &Path,
    plan: &GitHubClonePlan,
) -> Result<ProjectDraft, GitHubCloneError> {
    draft.folder = destination.to_path_buf();
    for instance in &mut draft.instances {
        instance.working_dir = instance
            .working_dir
            .strip_prefix(staging)
            .map_err(|_| GitHubCloneError::new("clone_failed"))
            .map(|relative| destination.join(relative))?;
        if instance.name == staging.file_name().unwrap_or_default().to_string_lossy() {
            instance.name = plan.destination_name.clone();
        }
    }
    Ok(draft)
}

fn clone_github_repository_staged<F, P, D>(
    plan: &GitHubClonePlan,
    parent: &Path,
    cancelled: &dyn CloneCancellation,
    clone: F,
    progress: P,
    detect: D,
) -> Result<ProjectDraft, GitHubCloneError>
where
    F: FnOnce(&str, Option<&str>, &Path) -> Result<(), GitHubCloneError>,
    P: FnOnce(Option<u8>),
    D: FnOnce(&Path) -> Result<ProjectDraft, crate::CommandError>,
{
    validate(plan, parent)?;
    progress(None);
    if cancelled.cancelled() {
        return Err(GitHubCloneError::new("clone_cancelled"));
    }
    let destination = parent.join(&plan.destination_name);
    if destination.exists() {
        return Err(GitHubCloneError::new("clone_destination_conflict"));
    }
    let operation = allocate_staging(parent)?;
    let staging = operation.join("repository");
    let result = (|| {
        let clone_result = clone(&plan.repository, plan.branch.as_deref(), &staging);
        if cancelled.cancelled() {
            if let Err(error) = clone_result
                && error.code == "clone_stop_unconfirmed"
            {
                return Err(error);
            }
            return Err(GitHubCloneError::new("clone_cancelled"));
        }
        clone_result?;
        let draft = detect(&staging).map_err(|_| GitHubCloneError::new("clone_failed"))?;
        let draft = rebase_draft(draft, &staging, &destination, plan)?;
        if !cancelled.claim() {
            return Err(GitHubCloneError::new("clone_cancelled"));
        }
        #[cfg(windows)]
        move_no_replace(&staging, &destination)?;
        #[cfg(not(windows))]
        return Err(GitHubCloneError::new("clone_failed"));
        Ok(draft)
    })();
    if result
        .as_ref()
        .is_err_and(|error| error.code == "clone_stop_unconfirmed")
    {
        return result;
    }
    let _ = fs::remove_dir_all(&operation);
    result
}

pub fn add_project_clone_with_gate(
    plan: &GitHubClonePlan,
    parent: &Path,
    gate: &CloneCommitGate,
    backend: &dyn ProcessBackend,
    path: Option<&std::ffi::OsStr>,
) -> Result<Option<ProjectDraft>, GitHubCloneError> {
    add_project_clone_with_cancellation(plan, parent, gate, backend, path)
}

fn add_project_clone_with_cancellation(
    plan: &GitHubClonePlan,
    parent: &Path,
    cancelled: &dyn CloneCancellation,
    backend: &dyn ProcessBackend,
    path: Option<&std::ffi::OsStr>,
) -> Result<Option<ProjectDraft>, GitHubCloneError> {
    let path = path.and_then(find_installed_git);
    clone_github_repository_staged(
        plan,
        parent,
        cancelled,
        |repository, branch, staging| {
            let git = path
                .as_deref()
                .ok_or_else(|| GitHubCloneError::new("git_missing"))?;
            run_installed_git_clone(backend, git, repository, branch, staging, cancelled)
        },
        |_| {},
        crate::detect_project,
    )
    .map(Some)
}

impl GitHubCloneError {
    fn new(code: &'static str) -> Self {
        Self {
            code: code.to_owned(),
            message: match code {
        "clone_cancelled" => "Clone was cancelled.",
        "clone_stop_unconfirmed" => "Clone cancellation could not be confirmed; partial files were retained for safety.",
                "clone_destination_conflict" => "The destination already exists.",
                "clone_auth_required" => "Authentication is required to access this repository.",
                "clone_repository_unavailable" => "Repository is unavailable or access was denied.",
                "clone_network_unavailable" => "Network unavailable while contacting the repository.",
                "git_missing" => {
                    "Git for Windows is required. Install Git for Windows, then retry."
                }
                "invalid_request" => "Clone request is invalid.",
                _ => "Clone could not be completed.",
            }
            .to_owned(),
        }
    }
}

fn run_installed_git_clone(
    backend: &dyn ProcessBackend,
    git_executable: &Path,
    repository: &str,
    branch: Option<&str>,
    staging: &Path,
    cancelled: &dyn CloneCancellation,
) -> Result<(), GitHubCloneError> {
    if cancelled.cancelled() {
        return Err(GitHubCloneError::new("clone_cancelled"));
    }
    let cwd = git_executable
        .parent()
        .ok_or_else(|| GitHubCloneError::new("git_missing"))?
        .to_path_buf();
    let mut args = Vec::new();
    args.extend(["-c".to_owned(), "core.hooksPath=NUL".to_owned()]);
    args.extend(["-c".to_owned(), "protocol.https.allow=always".to_owned()]);
    args.extend(["-c".to_owned(), "protocol.ssh.allow=always".to_owned()]);
    args.extend(["-c".to_owned(), "protocol.allow=never".to_owned()]);
    args.push("clone".to_owned());
    if let Some(branch) = branch {
        args.extend(["--branch".to_owned(), branch.to_owned()]);
    }
    args.extend([
        "--no-recurse-submodules".to_owned(),
        "--".to_owned(),
        repository.to_owned(),
        staging.to_string_lossy().into_owned(),
    ]);
    let instance = Instance {
        id: InstanceId::new("github-clone".to_owned())
            .map_err(|_| GitHubCloneError::new("clone_failed"))?,
        name: "GitHub clone".to_owned(),
        working_dir: cwd,
        stack: DetectedStack::Node,
        command: Command {
            executable: git_executable.to_path_buf(),
            args,
        },
        flags: Vec::new(),
        environment: [
            ("GIT_LFS_SKIP_SMUDGE".to_owned(), "1".to_owned()),
            ("GIT_ALLOW_PROTOCOL".to_owned(), "https:ssh".to_owned()),
        ]
        .into_iter()
        .collect(),
        manual_url: None,
    };
    let (sender, receiver) = mpsc::channel();
    let mut diagnostic = None;
    let handle = backend
        .start(&instance, sender)
        .map_err(|error| match error {
            ProcessError::Launch(ref source) if source.kind() == std::io::ErrorKind::NotFound => {
                GitHubCloneError::new("git_missing")
            }
            _ => GitHubCloneError::new("clone_failed"),
        })?;
    loop {
        if cancelled.cancelled() {
            return match backend.stop(handle.as_ref()) {
                Ok(()) => Err(GitHubCloneError::new("clone_cancelled")),
                Err(_) => Err(GitHubCloneError::new("clone_stop_unconfirmed")),
            };
        }
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(ProcessEvent::Exited { exit, .. }) => {
                if exit.cause == ProcessExitCause::RequestedStop && cancelled.cancelled() {
                    return Err(GitHubCloneError::new("clone_cancelled"));
                }
                return if exit.code == 0 {
                    Ok(())
                } else {
                    Err(GitHubCloneError::new(diagnostic.unwrap_or("clone_failed")))
                };
            }
            Ok(ProcessEvent::Line { line, .. }) if line.stream == OutputStream::Stderr => {
                let text = line.text.to_ascii_lowercase();
                diagnostic = if text.contains("invalid username or token")
                    || text.contains("authentication failed")
                    || text.contains("could not read username")
                    || text.contains("permission denied (publickey)")
                {
                    Some("clone_auth_required")
                } else if text.contains("repository")
                    && (text.contains("not found") || text.contains("does not exist"))
                {
                    Some("clone_repository_unavailable")
                } else if text.contains("could not resolve host")
                    || text.contains("failed to connect")
                    || text.contains("unable to access") && text.contains("network")
                {
                    Some("clone_network_unavailable")
                } else {
                    diagnostic
                };
            }
            Ok(ProcessEvent::Line { .. } | ProcessEvent::LogPreview { .. }) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return match backend.stop(handle.as_ref()) {
                    Ok(()) => Err(GitHubCloneError::new("clone_failed")),
                    Err(_) => Err(GitHubCloneError::new("clone_stop_unconfirmed")),
                };
            }
        }
    }
}

fn find_installed_git(path: &std::ffi::OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join("git.exe"))
        .find(|candidate| candidate.is_file())
}

fn validate(plan: &GitHubClonePlan, parent: &Path) -> Result<(), GitHubCloneError> {
    let planned = plan_github_clone(&plan.repository, &plan.destination_name)
        .map_err(|_| GitHubCloneError::new("invalid_request"))?;
    if !parent.is_absolute()
        || !valid_github_clone_destination(&plan.destination_name)
        || plan.repository.is_empty()
        || plan.repository.contains('\0')
        || plan
            .branch
            .as_deref()
            .is_some_and(|branch| !valid_github_clone_branch(branch))
    {
        return Err(GitHubCloneError::new("invalid_request"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        if parent
            .as_os_str()
            .encode_wide()
            .chain(plan.destination_name.encode_utf16())
            .any(|unit| unit == 0)
        {
            return Err(GitHubCloneError::new("invalid_request"));
        }
    }
    #[cfg(not(windows))]
    if parent.to_string_lossy().contains('\0') {
        return Err(GitHubCloneError::new("invalid_request"));
    }
    if planned.repository != plan.repository || planned.branch.is_some() {
        return Err(GitHubCloneError::new("invalid_request"));
    }
    Ok(())
}

fn allocate_staging(parent: &Path) -> Result<PathBuf, GitHubCloneError> {
    for _ in 0..32 {
        let id = NEXT_STAGING.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(".stackpad-clone-{}-{id}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(GitHubCloneError::new("clone_failed")),
        }
    }
    Err(GitHubCloneError::new("clone_failed"))
}

#[cfg(windows)]
fn move_no_replace(source: &Path, target: &Path) -> Result<(), GitHubCloneError> {
    use std::os::windows::ffi::OsStrExt;
    let source: Vec<u16> = source.as_os_str().encode_wide().collect();
    let target: Vec<u16> = target.as_os_str().encode_wide().collect();
    if source.contains(&0) || target.contains(&0) {
        return Err(GitHubCloneError::new("invalid_request"));
    }
    let source = source.into_iter().chain(Some(0)).collect::<Vec<_>>();
    let target = target.into_iter().chain(Some(0)).collect::<Vec<_>>();
    // SAFETY: vectors are NUL-terminated, live through the call, and contain no interior NUL.
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileW(source.as_ptr(), target.as_ptr())
    } != 0
    {
        Ok(())
    } else {
        let error = std::io::Error::last_os_error();
        if matches!(error.raw_os_error(), Some(80 | 183)) {
            Err(GitHubCloneError::new("clone_destination_conflict"))
        } else {
            Err(GitHubCloneError::new("clone_failed"))
        }
    }
}

#[cfg(test)]
fn clone_github_repository_with<F, P>(
    plan: &GitHubClonePlan,
    parent: &Path,
    cancelled: &AtomicBool,
    clone: F,
    progress: P,
) -> Result<PathBuf, GitHubCloneError>
where
    F: FnOnce(&str, Option<&str>, &Path) -> Result<(), GitHubCloneError>,
    P: FnOnce(Option<u8>),
{
    clone_github_repository_staged(plan, parent, cancelled, clone, progress, |staging| {
        Ok(ProjectDraft {
            folder: staging.to_path_buf(),
            instances: Vec::new(),
        })
    })
    .map(|draft| draft.folder)
}

#[cfg(test)]
fn clone_github_repository_test<F, P>(
    plan: &GitHubClonePlan,
    parent: &Path,
    cancelled: &AtomicBool,
    clone: F,
    progress: P,
) -> Result<PathBuf, GitHubCloneError>
where
    F: FnOnce(&str, Option<&str>, &Path) -> std::io::Result<()>,
    P: FnOnce(Option<u8>),
{
    clone_github_repository_with(
        plan,
        parent,
        cancelled,
        |repository, branch, staging| {
            clone(repository, branch, staging).map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    GitHubCloneError::new("git_missing")
                } else {
                    GitHubCloneError::new("clone_failed")
                }
            })
        },
        progress,
    )
}

#[cfg(test)]
#[path = "github_clone/lifecycle_tests.rs"]
mod lifecycle_tests;

#[cfg(test)]
#[path = "github_clone/diagnostics_tests.rs"]
mod diagnostics_tests;

#[cfg(all(test, windows))]
#[path = "github_clone/local_git_tests.rs"]
mod local_git_tests;

#[cfg(test)]
mod invocation_tests {
    use super::*;
    use stackpad_core::model::ProcessMetrics;
    use stackpad_core::process::ProcessHandle;
    use std::{
        io,
        sync::{Arc, Mutex, atomic::AtomicUsize, mpsc::Sender},
    };

    struct FakeBackend {
        captured: Mutex<Option<Instance>>,
        launch_error: bool,
        cancel_on_start: Option<Arc<AtomicBool>>,
        stop_calls: AtomicUsize,
    }

    struct FakeHandle;

    impl ProcessHandle for FakeHandle {}

    impl ProcessBackend for FakeBackend {
        fn start(
            &self,
            instance: &Instance,
            _events: Sender<ProcessEvent>,
        ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
            *self.captured.lock().unwrap() = Some(instance.clone());
            if self.launch_error {
                Err(ProcessError::Launch(io::Error::from(
                    io::ErrorKind::NotFound,
                )))
            } else {
                if let Some(cancelled) = &self.cancel_on_start {
                    cancelled.store(true, Ordering::SeqCst);
                }
                Ok(Box::new(FakeHandle))
            }
        }

        fn stop(&self, _run: &dyn ProcessHandle) -> Result<(), ProcessError> {
            self.stop_calls.fetch_add(1, Ordering::SeqCst);
            Err(ProcessError::RunEnded)
        }

        fn stop_all(&self) -> Result<(), ProcessError> {
            Ok(())
        }

        fn sample_metrics(&self, _run: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
            Err(ProcessError::MetricsUnavailable)
        }
    }

    fn backend(launch_error: bool) -> FakeBackend {
        FakeBackend {
            captured: Mutex::new(None),
            launch_error,
            cancel_on_start: None,
            stop_calls: AtomicUsize::new(0),
        }
    }

    fn assert_git_invocation(
        instance: &Instance,
        git_executable: &Path,
        repository: &str,
        branch: &str,
        destination: &Path,
    ) {
        assert_eq!(instance.command.executable, git_executable);
        let clone_index = instance
            .command
            .args
            .iter()
            .position(|arg| arg == "clone")
            .unwrap();
        let (global_options, clone_options) = instance.command.args.split_at(clone_index);
        assert!(
            clone_options
                .windows(2)
                .any(|args| args == ["--branch", branch])
        );
        assert!(clone_options.iter().any(|arg| arg == "--"));
        assert!(clone_options.iter().any(|arg| arg == repository));
        assert!(
            clone_options
                .iter()
                .any(|arg| arg == destination.to_str().unwrap())
        );
        assert!(instance.working_dir.is_absolute());
        assert_ne!(instance.working_dir, destination);
        assert!(
            global_options
                .windows(2)
                .any(|args| args == ["-c", "core.hooksPath=NUL"])
        );
        assert!(
            global_options
                .windows(2)
                .any(|args| args == ["-c", "protocol.https.allow=always"])
        );
        assert!(
            global_options
                .windows(2)
                .any(|args| args == ["-c", "protocol.ssh.allow=always"])
        );
        assert!(
            global_options
                .windows(2)
                .any(|args| args == ["-c", "protocol.allow=never"])
        );
        assert_eq!(
            instance.environment.get("GIT_LFS_SKIP_SMUDGE"),
            Some(&"1".to_owned())
        );
    }

    #[test]
    fn clone_worker_receives_repository_branch_and_staging_as_separate_data() {
        let parent = std::env::temp_dir().join(format!(
            "stackpad-clone-invocation-{}-{}",
            std::process::id(),
            NEXT_STAGING.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&parent).unwrap();
        let plan = plan_github_clone(
            "https://github.com/acme/widget/tree/feature%2Ffast",
            "widget",
        )
        .unwrap();
        let observed = std::cell::RefCell::new(None);

        let result = clone_github_repository_test(
            &plan,
            &parent,
            &AtomicBool::new(false),
            |repository, branch, staging| {
                *observed.borrow_mut() = Some((
                    repository.to_owned(),
                    branch.map(str::to_owned),
                    staging.to_owned(),
                ));
                std::fs::create_dir(staging)
            },
            |_| {},
        );

        #[cfg(windows)]
        assert_eq!(result.unwrap(), parent.join("widget"));
        #[cfg(not(windows))]
        assert!(result.is_err());
        let (repository, branch, staging) = observed.into_inner().unwrap();
        assert_eq!(repository, "https://github.com/acme/widget.git");
        assert_eq!(branch.as_deref(), Some("feature/fast"));
        assert!(staging.starts_with(&parent));
        let _ = std::fs::remove_dir_all(parent);
    }

    #[test]
    fn installed_git_clone_passes_repository_branch_destination_and_safe_options() {
        let backend = backend(false);
        let git_executable = std::env::temp_dir().join("Git").join("cmd").join("git.exe");
        let staging = std::env::temp_dir().join("clone staging/widget");
        let cancelled = AtomicBool::new(false);

        let _ = run_installed_git_clone(
            &backend,
            &git_executable,
            "https://github.com/acme/widget.git",
            Some("feature/fast"),
            &staging,
            &cancelled,
        );

        let captured = backend.captured.lock().unwrap();
        assert_git_invocation(
            captured.as_ref().unwrap(),
            &git_executable,
            "https://github.com/acme/widget.git",
            "feature/fast",
            &staging,
        );
    }

    #[test]
    fn missing_git_returns_install_guidance_without_echoing_command_or_input() {
        let backend = backend(true);
        let staging = Path::new("C:/clone staging/private-repo");
        let repository = "https://github.com/private/secret-repo.git";
        let cancelled = AtomicBool::new(false);

        let error = run_installed_git_clone(
            &backend,
            &std::env::temp_dir().join("Git").join("cmd").join("git.exe"),
            repository,
            None,
            staging,
            &cancelled,
        )
        .unwrap_err();

        let captured = backend.captured.lock().unwrap();
        let instance = captured.as_ref().unwrap();
        assert!(instance.command.executable.is_absolute());
        assert!(instance.command.args.iter().any(|arg| arg == repository));
        assert!(
            instance
                .command
                .args
                .iter()
                .any(|arg| arg == staging.to_str().unwrap())
        );
        assert_eq!(
            instance.environment.get("GIT_LFS_SKIP_SMUDGE"),
            Some(&"1".to_owned())
        );
        assert!(
            error.message.to_lowercase().contains("install")
                && error.message.to_lowercase().contains("git"),
            "expected Git installation guidance: {}",
            error.message
        );
        assert!(!error.message.contains(repository));
        assert!(!error.message.contains("clone"));
        assert!(!error.message.contains(staging.to_str().unwrap()));
    }

    #[test]
    fn installed_git_lookup_ignores_git_cmd_and_prefers_absolute_executable() {
        let scratch = std::env::temp_dir().join(format!(
            "stackpad-git-path-{}-{}",
            std::process::id(),
            NEXT_STAGING.fetch_add(1, Ordering::Relaxed)
        ));
        let relative = Path::new("relative-entry");
        let absolute = scratch.join("absolute-entry");
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::create_dir_all(absolute.join("cmd")).unwrap();
        std::fs::write(absolute.join("cmd/git.cmd"), "").unwrap();
        std::fs::write(absolute.join("git.exe"), "").unwrap();
        let path = std::env::join_paths([relative, absolute.as_path()]).unwrap();
        assert_eq!(
            find_installed_git(path.as_os_str()),
            Some(absolute.join("git.exe"))
        );
        let _ = std::fs::remove_dir_all(scratch);
    }

    #[test]
    fn failed_owned_stop_returns_typed_unconfirmed_error_once() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let backend = FakeBackend {
            captured: Mutex::new(None),
            launch_error: false,
            cancel_on_start: Some(cancelled.clone()),
            stop_calls: AtomicUsize::new(0),
        };
        let git_executable = std::env::temp_dir().join("git.exe");
        let error = run_installed_git_clone(
            &backend,
            &git_executable,
            "https://github.com/acme/widget.git",
            None,
            Path::new("C:/destination"),
            &cancelled,
        )
        .unwrap_err();
        assert_eq!(error.code, "clone_stop_unconfirmed");
        assert_eq!(backend.stop_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn disconnected_events_attempt_owned_stop_once_and_report_unconfirmed_stop() {
        struct DisconnectBackend {
            stop_calls: AtomicUsize,
        }

        impl ProcessBackend for DisconnectBackend {
            fn start(
                &self,
                _instance: &Instance,
                events: Sender<ProcessEvent>,
            ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
                drop(events);
                Ok(Box::new(FakeHandle))
            }

            fn stop(&self, _run: &dyn ProcessHandle) -> Result<(), ProcessError> {
                self.stop_calls.fetch_add(1, Ordering::SeqCst);
                Err(ProcessError::RunEnded)
            }

            fn stop_all(&self) -> Result<(), ProcessError> {
                Ok(())
            }

            fn sample_metrics(
                &self,
                _run: &dyn ProcessHandle,
            ) -> Result<ProcessMetrics, ProcessError> {
                Err(ProcessError::MetricsUnavailable)
            }
        }

        let backend = DisconnectBackend {
            stop_calls: AtomicUsize::new(0),
        };
        let error = run_installed_git_clone(
            &backend,
            &std::env::temp_dir().join("git.exe"),
            "https://github.com/acme/widget.git",
            None,
            Path::new("C:/destination"),
            &AtomicBool::new(false),
        )
        .unwrap_err();

        assert_eq!(error.code, "clone_stop_unconfirmed");
        assert_eq!(backend.stop_calls.load(Ordering::SeqCst), 1);
    }
}
