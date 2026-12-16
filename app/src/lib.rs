use serde::{Deserialize, Serialize};
use stackpad_core::{
    detect::{DetectError, Detector},
    logstore::LogStore,
    model::{
        Command, DetectedStack, Instance, InstanceId, InstanceState, ProcessMetrics, Project,
        ProjectId,
    },
    process::{ProcessBackend, ProcessEvent},
    session::{PreparedLaunch, Session, SessionEventData},
    store::{
        EnvironmentChange, EnvironmentPlaintext, EnvironmentProfileDeletion, ProjectStore,
        StoreError,
    },
    urlscan::UrlScanner,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::Write,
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

mod github_clone;
mod sharing;
#[cfg(all(test, windows))]
#[path = "../../tests/helpers/testhelper_path.rs"]
mod testhelper_path;
#[doc(hidden)]
pub use github_clone::CloneCommitGate;
pub use github_clone::{
    AddProjectAttempt, GitHubCloneError, add_project_clone, add_project_clone_with_detector,
    add_project_clone_with_gate, preview_github_clone,
};
use sharing::{
    PendingShare, Share, SharePoll, ShareReply, ShareTarget, TunnelBackend, TunnelFailure,
};
pub use sharing::{ShareSnapshot, ShareView};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubClonePlan {
    pub repository: String,
    pub branch: Option<String>,
    pub destination_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubClonePreview {
    pub repository: String,
    pub branch: Option<String>,
    pub destination_name: String,
}

impl From<&GitHubClonePlan> for GitHubClonePreview {
    fn from(plan: &GitHubClonePlan) -> Self {
        Self {
            repository: plan.repository.clone(),
            branch: plan.branch.clone(),
            destination_name: plan.destination_name.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubClonePlanError {
    InvalidUrl,
    InvalidBranch,
    InvalidDestination,
}

pub fn plan_github_clone(
    input: &str,
    destination_name: &str,
) -> Result<GitHubClonePlan, GitHubClonePlanError> {
    fn segment(value: &str) -> bool {
        !value.is_empty()
            && value != "."
            && value != ".."
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
    }
    fn decode_branch(value: &str) -> Option<String> {
        let bytes = value.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
                decoded.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            } else {
                decoded.push(bytes[i]);
                i += 1;
            }
        }
        let value = String::from_utf8(decoded).ok()?;
        valid_github_clone_branch(&value).then_some(value)
    }
    let (repo_path, branch) = if let Some(rest) = input.strip_prefix("https://github.com/") {
        if rest.contains(['?', '#', '@', ':', '\\']) {
            return Err(GitHubClonePlanError::InvalidUrl);
        }
        if let Some((repo, tail)) = rest.split_once("/tree/") {
            if tail.contains('/') {
                return Err(GitHubClonePlanError::InvalidUrl);
            }
            let branch = decode_branch(tail).ok_or(GitHubClonePlanError::InvalidBranch)?;
            (repo, Some(branch))
        } else {
            (rest, None)
        }
    } else if let Some(rest) = input.strip_prefix("ssh://git@github.com/") {
        (rest, None)
    } else if let Some(rest) = input.strip_prefix("git@github.com:") {
        (rest, None)
    } else {
        return Err(GitHubClonePlanError::InvalidUrl);
    };
    let path = repo_path.strip_suffix(".git").unwrap_or(repo_path);
    let mut parts = path.split('/');
    let owner = parts.next().ok_or(GitHubClonePlanError::InvalidUrl)?;
    let repo = parts.next().ok_or(GitHubClonePlanError::InvalidUrl)?;
    if parts.next().is_some() || !segment(owner) || !segment(repo) {
        return Err(GitHubClonePlanError::InvalidUrl);
    }
    if !valid_github_clone_destination(destination_name) {
        return Err(GitHubClonePlanError::InvalidDestination);
    }
    let repository = if input.starts_with("https://") {
        format!("https://github.com/{owner}/{repo}.git")
    } else {
        format!("git@github.com:{owner}/{repo}.git")
    };
    Ok(GitHubClonePlan {
        repository,
        branch,
        destination_name: destination_name.to_owned(),
    })
}

pub(crate) fn valid_github_clone_branch(value: &str) -> bool {
    fn segment(value: &str) -> bool {
        !value.is_empty()
            && value != "."
            && value != ".."
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
    }
    !value.is_empty()
        && !value.starts_with('-')
        && !value.contains('\\')
        && value.split('/').all(segment)
        && !value.split('/').any(|part| part.starts_with('.'))
        && !value.starts_with('/')
        && !value.ends_with('/')
        && !value.contains("//")
        && !value.contains("..")
        && !value.contains("@{")
        && !value.ends_with('.')
        && !value.ends_with(".lock")
        && !value.contains([' ', '~', '^', ':', '?', '*', '['])
}

pub(crate) fn valid_github_clone_destination(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end();
    let upper = base.to_ascii_uppercase();
    let device = upper.replace('¹', "1").replace('²', "2").replace('³', "3");
    !name.is_empty()
        && !name.ends_with([' ', '.'])
        && name
            .bytes()
            .all(|b| b >= 32 && !b"<>:\"/\\|?*".contains(&b))
        && !matches!(
            device.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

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
    pub working_dir: PathBuf,
    pub stack: String,
    pub command: String,
    #[serde(serialize_with = "serialize_instance_state")]
    pub state: InstanceState,
    #[serde(serialize_with = "serialize_optional_metrics")]
    pub metrics: Option<ProcessMetrics>,
    pub loopback_port: Option<u16>,
    pub exit_code: Option<u32>,
    pub can_open_browser: bool,
    pub environment_available: bool,
    pub expo_url: Option<String>,
    pub expo_qr: Option<ExpoQr>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentExampleEntry {
    pub key: String,
    pub placeholder: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentExample {
    pub exists: bool,
    pub has_env: bool,
    pub git_tracking: &'static str,
    pub entries: Vec<EnvironmentExampleEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentFilePreview {
    pub path: PathBuf,
    pub exists: bool,
    pub revision: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EnvironmentGitTracking {
    Tracked,
    Untracked,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentProfileEditor {
    pub keys: Vec<String>,
    pub working_dir: PathBuf,
    pub revision: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentProfileImportPreview {
    pub exists: bool,
    pub keys: Vec<String>,
    pub revision: String,
    pub git_tracking: EnvironmentGitTracking,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentProfileImport {
    pub keys: Vec<String>,
    pub expected_revision: String,
    pub consent: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentMigrationSources {
    pub encrypted_default: bool,
    pub legacy_overrides: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnvironmentFileIntent {
    Create,
    Edit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnvironmentMigrationSource {
    EncryptedDefault,
    LegacyOverrides,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EnvironmentFileChange {
    Set { key: String, value: String },
    Remove { key: String },
}

const ENV_FILE_LIMIT: u64 = 1024 * 1024;

fn valid_environment_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn environment_revision(
    state: &std::hash::RandomState,
    path: &Path,
    contents: Option<&[u8]>,
) -> String {
    use std::hash::{BuildHasher, Hash, Hasher};
    let mut state = state.build_hasher();
    path.hash(&mut state);
    contents.hash(&mut state);
    format!("{:016x}", state.finish())
}

fn read_environment_file_contents(
    file: std::fs::File,
) -> Result<EnvironmentPlaintext<Vec<u8>>, CommandError> {
    use std::io::Read;

    let unavailable = || CommandError::new("environment_file_unavailable");
    let metadata = file.metadata().map_err(|_| unavailable())?;
    if !metadata.is_file() || metadata.len() > ENV_FILE_LIMIT {
        return Err(unavailable());
    }
    // Leave room for the limit check without reallocating a buffer containing secrets.
    let mut contents = EnvironmentPlaintext::new(Vec::with_capacity(ENV_FILE_LIMIT as usize + 1));
    file.take(ENV_FILE_LIMIT + 1)
        .read_to_end(&mut contents)
        .map_err(|_| unavailable())?;
    if contents.len() as u64 > ENV_FILE_LIMIT {
        return Err(unavailable());
    }
    Ok(contents)
}

fn inspect_environment_file(
    path: &Path,
) -> Result<Option<EnvironmentPlaintext<Vec<u8>>>, CommandError> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() && metadata.len() <= ENV_FILE_LIMIT => {
            let mut options = std::fs::OpenOptions::new();
            options.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
                options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            let file = options
                .open(path)
                .map_err(|_| CommandError::new("environment_file_unavailable"))?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                let metadata = file
                    .metadata()
                    .map_err(|_| CommandError::new("environment_file_unavailable"))?;
                // Check the opened leaf in case it was swapped after symlink_metadata.
                if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Err(CommandError::new("environment_file_unavailable"));
                }
            }
            read_environment_file_contents(file).map(Some)
        }
        Ok(_) => Err(CommandError::new("environment_file_unavailable")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(CommandError::new("environment_file_unavailable")),
    }
}

fn publish_environment_file(
    path: &Path,
    contents: &[u8],
    create: bool,
    expected_revision: &str,
    revision_key: &std::hash::RandomState,
) -> Result<(), CommandError> {
    use std::fs::OpenOptions;

    let mut temp = None;
    for _ in 0..100 {
        let id = SETTINGS_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let candidate =
            path.with_file_name(format!(".stackpad-env-{}-{id}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                #[cfg(windows)]
                if !create && let Err(error) = copy_environment_dacl(path, &candidate) {
                    drop(file);
                    let _ = std::fs::remove_file(&candidate);
                    return Err(error);
                }
                if file
                    .write_all(contents)
                    .and_then(|_| file.sync_all())
                    .is_err()
                {
                    drop(file);
                    let _ = std::fs::remove_file(candidate);
                    return Err(CommandError::new("environment_file_unavailable"));
                }
                temp = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(CommandError::new("environment_file_unavailable")),
        }
    }
    let temp = temp.ok_or_else(|| CommandError::new("environment_file_unavailable"))?;
    let result = if create {
        std::fs::hard_link(&temp, path).map(|()| {
            let _ = std::fs::remove_file(&temp);
        })
    } else {
        let current = inspect_environment_file(path);
        match current {
            Ok(Some(current))
                if environment_revision(revision_key, path, Some(&current))
                    == expected_revision =>
            {
                std::fs::rename(&temp, path)
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&temp);
                return Err(CommandError::new("environment_file_stale"));
            }
            Err(error) => {
                let _ = std::fs::remove_file(&temp);
                return Err(error);
            }
        }
    };
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err(CommandError::new("environment_file_unavailable"));
    }
    Ok(())
}

#[cfg(windows)]
fn copy_environment_dacl(source: &Path, destination: &Path) -> Result<(), CommandError> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt};
    use windows_sys::Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError},
        Security::{
            DACL_SECURITY_INFORMATION, GetFileSecurityW, GetSecurityDescriptorControl,
            OBJECT_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
            SECURITY_DESCRIPTOR_CONTROL, SetFileSecurityW, UNPROTECTED_DACL_SECURITY_INFORMATION,
        },
    };

    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut required = 0u32;
    // SAFETY: source is NUL-terminated; the null descriptor and zero size request the required buffer length.
    unsafe {
        if GetFileSecurityW(
            source.as_ptr(),
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut required,
        ) != 0
            || GetLastError() != ERROR_INSUFFICIENT_BUFFER
            || required == 0
        {
            return Err(CommandError::new("environment_file_unavailable"));
        }
    }
    let words = (required as usize).div_ceil(std::mem::size_of::<u64>());
    let mut descriptor = vec![0u64; words];
    // SAFETY: descriptor has the required aligned writable size returned by GetFileSecurityW.
    unsafe {
        if GetFileSecurityW(
            source.as_ptr(),
            DACL_SECURITY_INFORMATION,
            descriptor.as_mut_ptr().cast::<c_void>(),
            (descriptor.len() * std::mem::size_of::<u64>()) as u32,
            &mut required,
        ) == 0
        {
            return Err(CommandError::new("environment_file_unavailable"));
        }
    }
    let mut control: SECURITY_DESCRIPTOR_CONTROL = 0;
    let mut revision = 0u32;
    // SAFETY: descriptor contains the valid self-relative descriptor returned above.
    unsafe {
        if GetSecurityDescriptorControl(descriptor.as_mut_ptr().cast(), &mut control, &mut revision)
            == 0
        {
            return Err(CommandError::new("environment_file_unavailable"));
        }
    }
    let protection = if control & windows_sys::Win32::Security::SE_DACL_PROTECTED != 0 {
        PROTECTED_DACL_SECURITY_INFORMATION
    } else {
        UNPROTECTED_DACL_SECURITY_INFORMATION
    };
    let information: OBJECT_SECURITY_INFORMATION = DACL_SECURITY_INFORMATION | protection;
    // SAFETY: both paths are NUL-terminated and descriptor remains valid for the call.
    unsafe {
        if SetFileSecurityW(
            destination.as_ptr(),
            information,
            descriptor.as_mut_ptr().cast(),
        ) == 0
        {
            return Err(CommandError::new("environment_file_unavailable"));
        }
    }
    Ok(())
}

fn merge_environment_file(
    original: &[u8],
    changes: &[EnvironmentFileChange],
) -> Result<Vec<u8>, CommandError> {
    let text = std::str::from_utf8(original).map_err(|_| CommandError::new("invalid_request"))?;
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
    if original.is_empty()
        && !changes
            .iter()
            .any(|change| matches!(change, EnvironmentFileChange::Set { .. }))
    {
        return Err(CommandError::new("invalid_request"));
    }
    let mut edits = BTreeMap::<String, Option<String>>::new();
    for change in changes {
        let (key, value) = match change {
            EnvironmentFileChange::Set { key, value } => (key, Some(value)),
            EnvironmentFileChange::Remove { key } => (key, None),
        };
        if !valid_environment_key(key)
            || edits.contains_key(key)
            || value.is_some_and(|value| {
                value.trim().is_empty()
                    || value
                        .chars()
                        .any(|character| matches!(character, '\n' | '\r' | '\0'))
            })
        {
            return Err(CommandError::new("invalid_request"));
        }
        edits.insert(key.clone(), value.cloned());
    }
    for (key, value) in &edits {
        let mut found = false;
        for line in &mut lines {
            if let Some((prefix, suffix)) = environment_assignment(line, key) {
                if !found {
                    *line = match value {
                        Some(value) => {
                            format!("{prefix}{}{suffix}", serialize_environment_value(value))
                        }
                        None => String::new(),
                    };
                    found = true;
                } else {
                    *line = String::new();
                }
            }
        }
        if !found && let Some(value) = value {
            if !lines.is_empty() && !lines.last().is_some_and(|line| line.ends_with('\n')) {
                lines.push(newline.to_owned());
            }
            lines.push(format!("{key}={value}{newline}"));
        }
    }
    Ok(lines.concat().into_bytes())
}

fn merge_migrated_environment_file(
    original: &[u8],
    values: &[(String, String)],
) -> Result<Vec<u8>, CommandError> {
    let text = std::str::from_utf8(original).map_err(|_| CommandError::new("invalid_request"))?;
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
    let mut existing = BTreeSet::new();
    for line in &lines {
        let body = line
            .trim_start()
            .strip_prefix("export ")
            .unwrap_or(line.trim_start());
        if let Some((key, _)) = body.split_once('=') {
            let key = key.trim();
            if valid_environment_key(key) {
                existing.insert(key.to_ascii_lowercase());
            }
        }
    }
    for (key, value) in values {
        if !valid_environment_key(key) || value.contains(['\n', '\r', '\0']) {
            return Err(CommandError::new("environment_migration_invalid"));
        }
        if existing.insert(key.to_ascii_lowercase()) {
            if !lines.is_empty() && !lines.last().is_some_and(|line| line.ends_with('\n')) {
                lines.push(newline.to_owned());
            }
            lines.push(format!(
                "{key}={}{newline}",
                serialize_environment_value(value)
            ));
        }
    }
    Ok(lines.concat().into_bytes())
}

fn environment_assignment<'a>(line: &'a str, key: &str) -> Option<(&'a str, &'a str)> {
    let ending_len = if line.ends_with("\r\n") {
        2
    } else if line.ends_with('\n') {
        1
    } else {
        0
    };
    let body = &line[..line.len() - ending_len];
    let start = body
        .find(|character: char| !character.is_whitespace())
        .unwrap_or(body.len());
    let mut assignment_start = start;
    if body[assignment_start..].starts_with("export ") {
        assignment_start += "export ".len();
    }
    let equals = body[assignment_start..].find('=')? + assignment_start;
    if body[assignment_start..equals].trim() != key {
        return None;
    }
    let value_start = equals + 1;
    let raw = &body[value_start..];
    let value = raw.trim_start();
    let leading_space = raw.len() - value.len();
    let raw = &raw[leading_space..];
    let value_end = if raw.starts_with('"') {
        quoted_environment_end(raw, '"').unwrap_or(raw.len())
    } else if raw.starts_with('\'') {
        quoted_environment_end(raw, '\'').unwrap_or(raw.len())
    } else {
        let end = raw
            .find('#')
            .filter(|index| *index > 0 && raw[..*index].ends_with(char::is_whitespace))
            .unwrap_or(raw.len());
        raw[..end].trim_end().len()
    };
    let prefix = &line[..value_start + leading_space];
    let suffix_start = value_start + leading_space + value_end;
    Some((prefix, &line[suffix_start..]))
}

fn quoted_environment_end(value: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (index, character) in value.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if character == '\\' && quote == '"' {
            escaped = true;
        } else if character == quote {
            return Some(index + character.len_utf8());
        }
    }
    None
}

fn serialize_environment_value(value: &str) -> String {
    if value.chars().any(|character| {
        character.is_whitespace() || matches!(character, '#' | '$' | '\\' | '"' | '\'')
    }) {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_owned()
    }
}

fn selected_environment_path(folder: &Path) -> Result<PathBuf, CommandError> {
    let env = folder.join(".env");
    match std::fs::symlink_metadata(&env) {
        Ok(metadata) if metadata.file_type().is_file() => return Ok(env),
        Ok(_) => return Err(CommandError::new("environment_file_unavailable")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(CommandError::new("environment_file_unavailable")),
    }
    let local = folder.join(".env.local");
    match std::fs::symlink_metadata(&local) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(local),
        Ok(_) => Err(CommandError::new("environment_file_unavailable")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(env),
        Err(_) => Err(CommandError::new("environment_file_unavailable")),
    }
}

fn environment_file_available(folder: &Path) -> bool {
    selected_environment_path(folder).is_ok_and(|path| environment_path_available(&path))
}

fn environment_path_available(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}

fn git_tracks_environment_file(folder: &Path, path: &Path) -> &'static str {
    use std::process::Command;

    let mut git = Command::new("git");
    git.args([
        "--no-pager",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=NUL",
        "ls-files",
        "-z",
        "--",
    ])
    .current_dir(folder)
    .stdin(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
    git.arg(path.file_name().unwrap_or_default());
    for variable in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_SYSTEM",
        "GIT_EXEC_PATH",
        "GIT_CEILING_DIRECTORIES",
        "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    ] {
        git.env_remove(variable);
    }
    git.env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_OPTIONAL_LOCKS", "0");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        git.creation_flags(0x08000000);
    }
    let filename = path.file_name().unwrap_or_default().to_string_lossy();
    match git.output() {
        Ok(output) if output.status.success() => {
            if output
                .stdout
                .split(|byte| *byte == 0)
                .any(|tracked| tracked == filename.as_bytes())
            {
                "tracked"
            } else {
                "untracked"
            }
        }
        _ => "unknown",
    }
}

fn read_environment_example(folder: &Path) -> Result<EnvironmentExample, CommandError> {
    let environment_path = selected_environment_path(folder).ok();
    let has_env = environment_path
        .as_deref()
        .is_some_and(environment_path_available);
    let git_tracking = environment_path
        .as_deref()
        .map_or("unknown", |path| git_tracks_environment_file(folder, path));
    let example_path = folder.join(".env.example");
    let metadata = match std::fs::symlink_metadata(&example_path) {
        Ok(metadata) if metadata.file_type().is_file() => metadata,
        Ok(_) => return Err(CommandError::new("environment_example_unavailable")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(EnvironmentExample {
                exists: false,
                has_env,
                git_tracking,
                entries: Vec::new(),
            });
        }
        Err(_) => return Err(CommandError::new("environment_example_unavailable")),
    };
    if metadata.len() > 1024 * 1024 {
        return Err(CommandError::new("environment_example_unavailable"));
    }
    let contents = match std::fs::read_to_string(example_path) {
        Ok(contents) => contents,
        Err(_) => return Err(CommandError::new("environment_example_unavailable")),
    };
    let mut entries = Vec::new();
    for line in contents.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty()
            || key
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || c == '_'))
        {
            continue;
        }
        let placeholder = value
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .to_owned();
        if !entries
            .iter()
            .any(|entry: &EnvironmentExampleEntry| entry.key == key)
        {
            entries.push(EnvironmentExampleEntry {
                key: key.to_owned(),
                placeholder,
            });
        }
    }
    Ok(EnvironmentExample {
        exists: true,
        has_env,
        git_tracking,
        entries,
    })
}

fn canonical_draft_folder(root: &Path, working_dir: &Path) -> Result<PathBuf, CommandError> {
    let root = comparable_path(
        root.canonicalize()
            .map_err(|_| CommandError::new("environment_example_unavailable"))?,
    );
    if !root.is_dir() {
        return Err(CommandError::new("environment_example_unavailable"));
    }
    let folder = if working_dir.is_absolute() {
        working_dir.to_path_buf()
    } else {
        root.join(working_dir)
    };
    let folder = comparable_path(
        folder
            .canonicalize()
            .map_err(|_| CommandError::new("environment_example_unavailable"))?,
    );
    if !folder.is_dir() || !folder.starts_with(&root) {
        return Err(CommandError::new("environment_example_unavailable"));
    }
    Ok(folder)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpoQr {
    pub size: usize,
    pub modules: Vec<bool>,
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

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSettings {
    pub command: SettingsCommand,
    pub working_directory: PathBuf,
    pub flags: Vec<String>,
    pub manual_url: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsCommand {
    pub executable: PathBuf,
    pub args: Vec<String>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InstanceSettingsSaveResult {
    SavedOnly,
    Restarted,
    SavedButRuntimeError { stage: String, message: String },
}

impl From<StoreError> for CommandError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => Self::new("project_not_found"),
            StoreError::VaultLocked => Self::new("vault_locked"),
            StoreError::VaultAuthenticationFailed => Self::new("vault_authentication_failed"),
            StoreError::InvalidProject => Self::new("invalid_request"),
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
                "dependency_manager_conflict" => {
                    "Package manager and lockfiles disagree. Resolve the project metadata before installing."
                }
                "dependency_setup_stale" => {
                    "Project dependency metadata changed. Preview setup again before installing."
                }
                "dependency_setup_busy" => "A dependency setup is already running.",
                "invalid_settings" => "Review the instance settings.",
                "instance_settings_stale" => {
                    "Instance settings changed. Reopen the project to reload them before saving again."
                }
                "environment_example_unavailable" => "Example variables are unavailable.",
                "project_active" => "Stop the project before removing it.",
                "action_in_progress" => "Another project action is in progress.",
                "no_instances" => "Project has no runnable instances.",
                "vault_locked" => "Unlock saved project settings before running this project.",
                "environment_profile_in_use" => {
                    "Change the launch profile on instances that use this profile before deleting it."
                }
                "environment_profile_not_found" => "The environment profile was not found.",
                "environment_profile_stale" => {
                    "The profile or working folder changed. Reload the editor before deleting."
                }
                "run_failed" => "The project could not be started.",
                "stop_failed" => "The project could not be stopped. Retry the operation.",
                "share_consent_required" => "Confirm that anyone with the link can access the build.",
                "share_not_running" => "Start the instance before sharing its build.",
                "share_origin_unavailable" => "No eligible local HTTP origin was detected.",
                "share_unavailable" => "Sharing is unavailable.",
                "shutdown_failed" => "Some projects could not be stopped. Retry shutdown.",
                "browser_unavailable" => "No usable browser URL is available.",
                "browser_open_failed" => "Could not open the browser.",
                "static_preview_unavailable" => "Choose a standalone folder containing index.html.",
                _ => "Projects are temporarily unavailable.",
            }
            .to_owned(),
        }
    }
}

fn settings_from(instance: &Instance) -> InstanceSettings {
    InstanceSettings {
        command: SettingsCommand {
            executable: instance.command.executable.clone(),
            args: instance.command.args.clone(),
        },
        working_directory: instance.working_dir.clone(),
        flags: instance.flags.clone(),
        manual_url: instance.manual_url.clone(),
    }
}

fn apply_settings(instance: &mut Instance, settings: &InstanceSettings) {
    instance.command = Command {
        executable: settings.command.executable.clone(),
        args: settings.command.args.clone(),
    };
    instance.working_dir = settings.working_directory.clone();
    instance.flags = settings.flags.clone();
    instance.manual_url = settings.manual_url.clone();
}

fn validate_settings(
    previous: &InstanceSettings,
    settings: &InstanceSettings,
) -> Result<(), CommandError> {
    let executable = settings.command.executable.to_string_lossy();
    let working_directory = settings.working_directory.to_string_lossy();
    let fields = std::iter::once(executable.as_ref())
        .chain(settings.command.args.iter().map(String::as_str))
        .chain(settings.flags.iter().map(String::as_str))
        .chain(std::iter::once(working_directory.as_ref()))
        .chain(settings.manual_url.iter().map(String::as_str));
    if (previous.command.executable != settings.command.executable
        && (settings.command.executable.as_os_str().is_empty()
            || settings
                .command
                .executable
                .to_string_lossy()
                .trim()
                .is_empty()))
        || fields.into_iter().any(|value| value.contains('\0'))
        || settings.manual_url != previous.manual_url
            && settings.manual_url.as_deref().is_some_and(|value| {
                tauri::Url::parse(value).map_or(true, |url| {
                    !matches!(url.scheme(), "http" | "https" | "exp")
                        || url.host_str().is_none_or(str::is_empty)
                })
            })
    {
        return Err(CommandError::new("invalid_settings"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDraft {
    pub folder: PathBuf,
    pub instances: Vec<InstanceDraft>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencySetupStep {
    pub working_dir: PathBuf,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub may_create_lockfile: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencySetupOutcome {
    pub step: DependencySetupStep,
    pub succeeded: bool,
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

pub fn open_local_html_preview(
    folder: &Path,
    open: impl FnOnce(&Path) -> Result<(), CommandError>,
) -> Result<(), CommandError> {
    let entry = Detector
        .static_entry(folder)
        .map_err(|_| CommandError::new("static_preview_unavailable"))?
        .ok_or_else(|| CommandError::new("static_preview_unavailable"))?;
    open(&entry)
}

pub fn detect_dropped_project(paths: &[PathBuf]) -> Result<ProjectDraft, CommandError> {
    if paths.len() != 1 || !paths[0].is_dir() {
        return Err(CommandError {
            code: "invalid_request".to_owned(),
            message: "Drop exactly one project folder.".to_owned(),
        });
    }
    detect_project(&paths[0])
}

enum WorkerCommand {
    Run(mpsc::Sender<Result<(), bool>>),
    AddInstance(InstanceId, mpsc::Sender<Result<(), ()>>),
    Start(InstanceId, mpsc::Sender<Result<(), bool>>),
    RestartInstance(InstanceId, mpsc::Sender<Result<(), bool>>),
    StopInstance(InstanceId, mpsc::Sender<Result<(), ()>>),
    StartShare(InstanceId, ShareTarget, ShareReply),
    StopShare(InstanceId, ShareReply),
    StopShareGuarded(InstanceId, u64, ShareReply),
    CommitReadyShares(Vec<(InstanceId, u64)>),
    UpdateSettings(InstanceId, mpsc::Sender<InstanceSettingsSaveResult>),
    Stop(mpsc::Sender<Result<(), ()>>),
    Shutdown(mpsc::Sender<Result<(), ()>>),
    Active(mpsc::Sender<bool>),
    Metrics(mpsc::Sender<BTreeMap<String, ProcessMetrics>>),
    LogPath(InstanceId, mpsc::Sender<Option<PathBuf>>),
    InstanceActive(InstanceId, mpsc::Sender<bool>),
}

struct Worker {
    tx: Arc<mpsc::Sender<WorkerCommand>>,
    join: Option<thread::JoinHandle<()>>,
}

#[derive(Clone)]
struct DependencySetupApproval {
    draft_key: String,
    steps: Vec<DependencySetupStep>,
    inputs: Vec<(PathBuf, Option<u64>)>,
    created_locks: BTreeMap<DependencySetupStep, BTreeMap<PathBuf, u64>>,
}

#[derive(Default)]
struct DependencySetupState {
    previews: BTreeMap<String, DependencySetupApproval>,
    current_preview: BTreeMap<String, String>,
    succeeded: BTreeMap<String, BTreeSet<DependencySetupStep>>,
    active: Option<Arc<dyn stackpad_core::process::ProcessHandle>>,
    busy: bool,
    cancelled: bool,
}

struct WorkerView {
    states: BTreeMap<String, InstanceState>,
    metrics: BTreeMap<String, ProcessMetrics>,
    ports: BTreeMap<String, u16>,
    exits: BTreeMap<String, u32>,
    logs: BTreeMap<String, InstanceLogBuffer>,
    browser_runs: BTreeMap<String, BrowserRun>,
    stopping: bool,
    running_since: Option<Instant>,
}

#[derive(Default)]
struct BrowserRun {
    requested: u64,
    observed: u64,
    share_run_id: Option<u64>,
    active: bool,
    scanner: Option<UrlScanner>,
    discovered_expo: Option<String>,
    discovery_ports: BTreeSet<u16>,
    discovery_token: Option<Arc<()>>,
    share_blocked_run: Option<u64>,
    share: Option<(ShareTarget, ShareSnapshot)>,
}

impl WorkerView {
    fn share_target(&self, id: &InstanceId) -> Result<ShareTarget, CommandError> {
        let run = self
            .browser_runs
            .get(id.as_str())
            .filter(|run| {
                !self.stopping
                    && self.states.get(id.as_str()) == Some(&InstanceState::Running)
                    && run.active
                    && run.requested == run.observed
                    && run.share_run_id.is_some()
                    && run.share_blocked_run != Some(run.observed)
            })
            .ok_or_else(|| CommandError::new("share_not_running"))?;
        let origin = run
            .scanner
            .as_ref()
            .and_then(|scanner| scanner.current().browser.as_deref())
            .and_then(|url| sharing::local_origin(url).ok())
            .ok_or_else(|| CommandError::new("share_origin_unavailable"))?;
        Ok(ShareTarget {
            run: run
                .share_run_id
                .ok_or_else(|| CommandError::new("share_not_running"))?,
            origin,
        })
    }
}

static NEXT_SHARE_RUN_ID: AtomicU64 = AtomicU64::new(1);

fn next_share_run_id() -> Option<u64> {
    let mut current = NEXT_SHARE_RUN_ID.load(Ordering::Relaxed);
    loop {
        let next = current.checked_add(1)?;
        match NEXT_SHARE_RUN_ID.compare_exchange_weak(
            current,
            next,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => return Some(current),
            Err(actual) => current = actual,
        }
    }
}

fn browser_url<'a>(instance: &'a Instance, view: Option<&'a WorkerView>) -> Option<&'a str> {
    if instance.stack == DetectedStack::Expo && expo_url(instance, view).is_some() {
        return None;
    }
    let detected = || {
        let run = view?.browser_runs.get(instance.id.as_str())?;
        (run.active && run.requested == run.observed)
            .then(|| run.scanner.as_ref()?.current().browser.as_deref())
            .flatten()
    };
    instance
        .manual_url
        .as_deref()
        .filter(|url| valid_browser_url(url))
        .or_else(|| detected().filter(|url| valid_browser_url(url)))
}

fn valid_browser_url(value: &str) -> bool {
    if value
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return false;
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.ends_with(':') {
        return false;
    }
    tauri::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn display_log_text(line: &str) -> String {
    let mut chars = line.chars().peekable();
    let mut output = String::with_capacity(line.len());
    while let Some(ch) = chars.next() {
        if ch != '\x1b' {
            output.push(ch);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                while let Some(next) = chars.next() {
                    if next == '\x07' {
                        break;
                    }
                    if next == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => output.push(ch),
        }
    }
    output
}

fn expo_url<'a>(instance: &'a Instance, view: Option<&'a WorkerView>) -> Option<&'a str> {
    if instance.stack != DetectedStack::Expo {
        return None;
    }
    let detected = || {
        let run = view?.browser_runs.get(instance.id.as_str())?;
        (run.active && run.requested == run.observed)
            .then(|| {
                run.scanner
                    .as_ref()?
                    .current()
                    .expo
                    .as_deref()
                    .filter(|url| valid_expo_url(url))
                    .or(run.discovered_expo.as_deref())
            })
            .flatten()
    };
    instance
        .manual_url
        .as_deref()
        .filter(|url| valid_expo_url(url))
        .or_else(|| detected().filter(|url| valid_expo_url(url)))
}

fn valid_expo_url(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    scheme.eq_ignore_ascii_case("exp") && valid_browser_url(&format!("http://{rest}"))
}

fn expo_readiness_port(line: &str) -> Option<u16> {
    let line = line.trim();
    let address = line
        .strip_prefix("Waiting on http://localhost:")
        .or_else(|| line.strip_prefix("Waiting on http://127.0.0.1:"))?;
    let port = address.strip_suffix('/').unwrap_or(address);
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    port.parse::<u16>().ok().filter(|port| *port != 0)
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

fn read_launch_env(path: &Path) -> BTreeMap<String, String> {
    let Ok(file) = std::fs::File::open(path) else {
        return BTreeMap::new();
    };
    let Ok(bytes) = read_environment_file_contents(file) else {
        return BTreeMap::new();
    };
    parse_launch_environment(&bytes)
        .into_iter()
        .map(|(key, mut value)| (key.to_owned(), std::mem::take(&mut *value)))
        .collect()
}

fn parse_launch_environment(bytes: &[u8]) -> BTreeMap<&str, EnvironmentPlaintext<String>> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return BTreeMap::new();
    };
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !valid_environment_key(key) {
            continue;
        }
        let Some(value) = parse_environment_value(value.trim()) else {
            continue;
        };
        let normalized_key = if cfg!(windows) {
            key.to_ascii_uppercase()
        } else {
            key.to_owned()
        };
        values.insert(normalized_key, (key, EnvironmentPlaintext::new(value)));
    }
    values.into_values().collect()
}

fn parse_profile_import(bytes: &[u8]) -> BTreeMap<&str, EnvironmentPlaintext<String>> {
    let mut values = parse_launch_environment(bytes);
    values.retain(|_, value| !value.contains('\0'));
    values
}

fn parse_environment_value(value: &str) -> Option<String> {
    if let Some(quote @ ('"' | '\'')) = value.chars().next() {
        let end = quoted_environment_end(value, quote)?;
        let remainder = value[end..].trim();
        if !remainder.is_empty() && !remainder.starts_with('#') {
            return None;
        }
        let inner = &value[quote.len_utf8()..end - quote.len_utf8()];
        if quote == '"' {
            let mut decoded = String::with_capacity(inner.len());
            let mut chars = inner.chars();
            while let Some(character) = chars.next() {
                if character == '\\' {
                    match chars.next() {
                        Some(escaped @ ('\\' | '"')) => decoded.push(escaped),
                        Some(other) => {
                            decoded.push('\\');
                            decoded.push(other);
                        }
                        None => decoded.push('\\'),
                    }
                } else {
                    decoded.push(character);
                }
            }
            Some(decoded)
        } else {
            Some(inner.to_owned())
        }
    } else {
        Some(
            value
                .split_once('#')
                .filter(|(before, _)| before.ends_with(char::is_whitespace))
                .map_or(value, |(before, _)| before)
                .trim_end()
                .to_owned(),
        )
    }
}

fn env_key_eq(left: &str, right: &str) -> bool {
    #[cfg(windows)]
    {
        left.eq_ignore_ascii_case(right)
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn prepare_launches(
    store: &Mutex<ProjectStore>,
    project: &ProjectId,
    targets: &[InstanceId],
    root: &Path,
    selections: &BTreeMap<String, Option<String>>,
) -> Result<Vec<PreparedLaunch>, bool> {
    let store = store.lock().map_err(|_| false)?;
    targets
        .iter()
        .map(|id| {
            let mut instance = selections
                .get(id.as_str())
                .map_or_else(
                    || {
                        store.resolve_launch_instance_with_profile(
                            project,
                            id,
                            Some(Some("Default")),
                        )
                    },
                    |profile| {
                        store.resolve_launch_instance_with_profile(
                            project,
                            id,
                            Some(profile.as_deref()),
                        )
                    },
                )
                .map_err(|error| matches!(error, StoreError::VaultLocked))?;
            let env_folder = root.join(&instance.working_dir);
            let file_values = selected_environment_path(&env_folder)
                .map(|path| read_launch_env(&path))
                .unwrap_or_default();
            for (key, value) in file_values {
                if !instance
                    .environment
                    .keys()
                    .any(|existing| env_key_eq(existing, &key))
                {
                    instance.environment.insert(key, value);
                }
            }
            Ok(PreparedLaunch::new(instance))
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct VaultState {
    pub configured: bool,
    pub unlocked: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub default_add_project_folder: Option<PathBuf>,
}

fn app_settings_path(store_path: &Path) -> PathBuf {
    store_path.with_extension("settings.json")
}

fn load_app_settings(store_path: &Path) -> Result<AppSettings, CommandError> {
    match std::fs::read(app_settings_path(store_path)) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|_| CommandError::new("settings_corrupt"))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(AppSettings::default()),
        Err(_) => Err(CommandError::new("settings_unavailable")),
    }
}

fn save_app_settings(store_path: &Path, settings: &AppSettings) -> Result<(), CommandError> {
    let path = app_settings_path(store_path);
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|_| CommandError::new("store_unavailable"))?;
    let bytes =
        serde_json::to_vec(settings).map_err(|_| CommandError::new("settings_unavailable"))?;
    let (temp, mut file) = (0..100)
        .find_map(|_| {
            let temp = parent.join(format!(
                ".stackpad-settings-{}-{}.tmp",
                std::process::id(),
                SETTINGS_TEMP_ID.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
            {
                Ok(file) => Some(Ok((temp, file))),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(_) => Some(Err(CommandError::new("settings_unavailable"))),
            }
        })
        .unwrap_or_else(|| Err(CommandError::new("settings_unavailable")))?;
    use std::io::Write;
    let result = file.write_all(&bytes).and_then(|_| file.sync_all());
    drop(file);
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err(CommandError::new("settings_unavailable"));
    }
    if std::fs::rename(&temp, &path).is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err(CommandError::new("settings_unavailable"));
    }
    Ok(())
}

fn read_package(folder: &Path) -> Option<serde_json::Value> {
    let bytes = std::fs::read(folder.join("package.json")).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn comparable_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(path) = path
            .to_str()
            .and_then(|value| value.strip_prefix(r"\\?\UNC\"))
        {
            return PathBuf::from(format!(r"\\{path}"));
        }
        if let Some(path) = path.to_str().and_then(|value| value.strip_prefix(r"\\?\")) {
            return PathBuf::from(path);
        }
    }
    path
}

fn dependencies_installed(folder: &Path) -> bool {
    let node_modules = folder.join("node_modules");
    node_modules.is_dir()
        || [".pnp.cjs", ".pnp.js"]
            .iter()
            .any(|marker| folder.join(marker).is_file())
}

fn package_needs_install(package: &serde_json::Value) -> bool {
    [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ]
    .iter()
    .any(|key| {
        package
            .get(key)
            .and_then(serde_json::Value::as_object)
            .is_some_and(|map| !map.is_empty())
    })
}

fn package_manager(folder: &Path, package: &serde_json::Value) -> Result<&'static str, ()> {
    let declared_value = package
        .get("packageManager")
        .and_then(serde_json::Value::as_str);
    let declared =
        declared_value.and_then(|value| match value.split('@').next().unwrap_or_default() {
            "npm" => Some("npm"),
            "pnpm" => Some("pnpm"),
            "yarn" => Some("yarn"),
            "bun" => Some("bun"),
            _ => None,
        });
    if declared_value.is_some() && declared.is_none() {
        return Err(());
    }
    let locks = [
        ("npm-shrinkwrap.json", "npm"),
        ("package-lock.json", "npm"),
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("bun.lockb", "bun"),
        ("bun.lock", "bun"),
    ];
    let present: Vec<_> = locks
        .iter()
        .filter_map(|(lock, manager)| folder.join(lock).is_file().then_some(*manager))
        .collect();
    let workspace_pnpm = folder.join("pnpm-workspace.yaml").is_file();
    if workspace_pnpm && declared.is_some_and(|manager| manager != "pnpm") {
        return Err(());
    }
    let manager = declared
        .or_else(|| present.first().copied())
        .or_else(|| workspace_pnpm.then_some("pnpm"))
        .unwrap_or("npm");
    if present.iter().any(|lock_manager| *lock_manager != manager) {
        return Err(());
    }
    Ok(manager)
}

fn workspace_root(project_root: &Path, folder: &Path) -> Option<PathBuf> {
    let mut current = folder.parent();
    while let Some(parent) = current {
        if !parent.starts_with(project_root) {
            break;
        }
        if let Some(package) = read_package(parent) {
            let mut patterns = Vec::new();
            if let Some(workspaces) = package.get("workspaces") {
                let items = workspaces.as_array().or_else(|| {
                    workspaces
                        .get("packages")
                        .and_then(serde_json::Value::as_array)
                });
                if let Some(items) = items {
                    patterns.extend(items.iter().filter_map(serde_json::Value::as_str));
                }
            }
            if workspace_matches(&patterns, parent, folder) {
                return Some(parent.to_path_buf());
            }
        }
        if let Ok(contents) = std::fs::read_to_string(parent.join("pnpm-workspace.yaml")) {
            let patterns: Vec<_> = contents
                .lines()
                .filter_map(pnpm_workspace_pattern)
                .collect();
            if workspace_matches(&patterns, parent, folder) {
                return Some(parent.to_path_buf());
            }
        }
        if parent == project_root {
            break;
        }
        current = parent.parent();
    }
    None
}

fn workspace_match(pattern: &str, root: &Path, folder: &Path) -> bool {
    let Ok(relative) = folder.strip_prefix(root) else {
        return false;
    };
    let path = relative.to_string_lossy().replace('\\', "/");
    let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
    let path_parts: Vec<_> = path.split('/').collect();
    fn matches(pattern: &[&str], path: &[&str]) -> bool {
        match pattern.split_first() {
            None => path.is_empty(),
            Some((&"**", rest)) => {
                matches(rest, path) || (!path.is_empty() && matches(pattern, &path[1..]))
            }
            Some((part, rest)) => {
                !path.is_empty() && (*part == "*" || *part == path[0]) && matches(rest, &path[1..])
            }
        }
    }
    if let Some((prefix, alternatives)) = pattern.split_once('{')
        && let Some((alternatives, suffix)) = alternatives.split_once('}')
    {
        return alternatives.split(',').any(|alternative| {
            workspace_match(&format!("{prefix}{alternative}{suffix}"), root, folder)
        });
    }
    let pattern_parts: Vec<_> = pattern.split('/').collect();
    matches(&pattern_parts, &path_parts)
}

fn workspace_matches(patterns: &[&str], root: &Path, folder: &Path) -> bool {
    patterns
        .iter()
        .filter(|pattern| !pattern.starts_with('!'))
        .any(|pattern| workspace_match(pattern, root, folder))
        && !patterns
            .iter()
            .filter_map(|pattern| pattern.strip_prefix('!'))
            .any(|pattern| workspace_match(pattern, root, folder))
}

fn pnpm_workspace_pattern(line: &str) -> Option<&str> {
    let line = line.trim().strip_prefix("- ")?.trim();
    let mut quote = None;
    let mut comment = line.len();
    for (index, character) in line.char_indices() {
        match (quote, character) {
            (Some(active), character) if active == character => quote = None,
            (None, '\'' | '"') => quote = Some(character),
            (None, '#') if index == 0 || line[..index].ends_with(char::is_whitespace) => {
                comment = index;
                break;
            }
            _ => {}
        }
    }
    let value = line[..comment].trim().trim_matches(['\'', '"']);
    (!value.is_empty()).then_some(value)
}

fn dependency_setup_steps(
    draft: &ProjectDraft,
    skip_installed: bool,
) -> Result<Vec<DependencySetupStep>, CommandError> {
    let root = comparable_path(
        draft
            .folder
            .canonicalize()
            .map_err(|_| CommandError::new("invalid_request"))?,
    );
    if !root.is_dir() {
        return Err(CommandError::new("invalid_request"));
    }
    let mut steps = Vec::new();
    let mut planned = BTreeSet::new();
    for instance in &draft.instances {
        if !instance.selected
            || !matches!(
                instance.stack,
                DraftStack::Node | DraftStack::Vite | DraftStack::Expo
            )
        {
            continue;
        }
        let Ok(folder) = instance.working_dir.canonicalize().map(comparable_path) else {
            continue;
        };
        if !folder.starts_with(&root) || !folder.is_dir() {
            continue;
        }
        let Some(package) = read_package(&folder) else {
            continue;
        };
        let install_root = workspace_root(&root, &folder).unwrap_or_else(|| folder.clone());
        let install_package = read_package(&install_root).unwrap_or_else(|| package.clone());
        if !package_needs_install(&package) && !package_needs_install(&install_package) {
            continue;
        }
        if skip_installed
            && (dependencies_installed(&folder) || dependencies_installed(&install_root))
        {
            continue;
        }
        if !planned.insert(install_root.clone()) {
            continue;
        }
        let manager = package_manager(&install_root, &install_package)
            .map_err(|_| CommandError::new("dependency_manager_conflict"))?;
        let (executable, args, may_create_lockfile) = match manager {
            "npm"
                if install_root.join("npm-shrinkwrap.json").is_file()
                    || install_root.join("package-lock.json").is_file() =>
            {
                ("npm", vec!["ci"], false)
            }
            "pnpm" if install_root.join("pnpm-lock.yaml").is_file() => {
                ("pnpm", vec!["install", "--frozen-lockfile"], false)
            }
            "yarn" if install_root.join("yarn.lock").is_file() => {
                let berry = std::fs::read_to_string(install_root.join("yarn.lock"))
                    .is_ok_and(|contents| contents.contains("\n__metadata:"));
                (
                    "yarn",
                    if berry {
                        vec!["install", "--immutable"]
                    } else {
                        vec!["install", "--frozen-lockfile"]
                    },
                    false,
                )
            }
            "bun"
                if install_root.join("bun.lockb").is_file()
                    || install_root.join("bun.lock").is_file() =>
            {
                ("bun", vec!["install", "--frozen-lockfile"], false)
            }
            manager => (manager, vec!["install"], true),
        };
        steps.push(DependencySetupStep {
            working_dir: install_root,
            executable: PathBuf::from(executable),
            args: args.into_iter().map(str::to_owned).collect(),
            may_create_lockfile,
        });
    }
    Ok(steps)
}

fn dependency_setup_draft_key(draft: &ProjectDraft) -> Result<String, CommandError> {
    serde_json::to_string(draft).map_err(|_| CommandError::new("invalid_request"))
}

fn dependency_setup_key(
    draft: &ProjectDraft,
    inputs: &[(PathBuf, Option<u64>)],
) -> Result<String, CommandError> {
    serde_json::to_string(&(draft, inputs)).map_err(|_| CommandError::new("invalid_request"))
}

fn dependency_setup_inputs(
    draft: &ProjectDraft,
) -> Result<Vec<(PathBuf, Option<u64>)>, CommandError> {
    use std::hash::{Hash, Hasher};
    let root = comparable_path(
        draft
            .folder
            .canonicalize()
            .map_err(|_| CommandError::new("invalid_request"))?,
    );
    let mut directories = BTreeSet::from([root.clone()]);
    for instance in draft.instances.iter().filter(|instance| instance.selected) {
        let Ok(folder) = instance.working_dir.canonicalize().map(comparable_path) else {
            continue;
        };
        if !folder.starts_with(&root) {
            continue;
        }
        let mut current = Some(folder.as_path());
        while let Some(directory) = current {
            if !directory.starts_with(&root) {
                break;
            }
            directories.insert(directory.to_path_buf());
            if directory == root {
                break;
            }
            current = directory.parent();
        }
    }
    let names = [
        "package.json",
        "npm-shrinkwrap.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "pnpm-workspace.yaml",
        "yarn.lock",
        "bun.lockb",
        "bun.lock",
    ];
    let mut inputs = Vec::new();
    for directory in directories {
        for name in names {
            let path = directory.join(name);
            let signature = match std::fs::read(&path) {
                Ok(bytes) => {
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    bytes.hash(&mut hasher);
                    Some(hasher.finish())
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return Err(CommandError::new("dependency_setup_stale")),
            };
            inputs.push((path, signature));
        }
    }
    Ok(inputs)
}

fn approved_inputs_match(
    approval: &DependencySetupApproval,
    current: &[(PathBuf, Option<u64>)],
) -> bool {
    if approval.inputs.len() != current.len() {
        return false;
    }
    approval.inputs.iter().all(|(path, baseline)| {
        let Some((_, observed)) = current.iter().find(|(candidate, _)| candidate == path) else {
            return false;
        };
        let generated = approval.created_locks.iter().any(|(step, locks)| {
            baseline.is_none()
                && expected_regular_lock_names(step).iter().any(|name| {
                    step.working_dir.join(name) == *path
                        && locks
                            .get(path)
                            .is_some_and(|signature| observed == &Some(*signature))
                })
        });
        observed == baseline || generated
    })
}

fn expected_regular_lock_names(step: &DependencySetupStep) -> &'static [&'static str] {
    if !step.may_create_lockfile {
        return &[];
    }
    match step.executable.to_str() {
        Some("npm") => &["package-lock.json"],
        Some("pnpm") => &["pnpm-lock.yaml"],
        Some("yarn") => &["yarn.lock"],
        Some("bun") => &["bun.lock", "bun.lockb"],
        _ => &[],
    }
}

static SETTINGS_TEMP_ID: AtomicU64 = AtomicU64::new(0);

type LaunchProfileSelections = BTreeMap<(String, String), Option<String>>;

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
enum ShareWorkerObservation {
    LiveProjected,
    StopDispatched,
}

pub struct AppState {
    store: Arc<Mutex<ProjectStore>>,
    store_path: PathBuf,
    logs: Arc<LogStore>,
    backend: Arc<dyn ProcessBackend>,
    tunnel_backend: Option<Arc<dyn TunnelBackend>>,
    #[cfg(test)]
    share_worker_observer: Option<mpsc::Sender<ShareWorkerObservation>>,
    workers: Mutex<BTreeMap<String, Worker>>,
    views: Arc<Mutex<BTreeMap<String, WorkerView>>>,
    operations: Mutex<()>,
    shutting_down: Arc<Mutex<bool>>,
    dependency_setup: Mutex<DependencySetupState>,
    launch_profiles: Arc<Mutex<LaunchProfileSelections>>,
    invalidations: Arc<Mutex<Vec<mpsc::SyncSender<()>>>>,
    expo_discovery: Option<Arc<dyn Fn(u16) -> Option<String> + Send + Sync>>,
    environment_revision_key: std::hash::RandomState,
}

impl AppState {
    pub fn process_backend(&self) -> Arc<dyn ProcessBackend> {
        self.backend.clone()
    }

    pub fn open(path: PathBuf) -> Self {
        Self::with_backend(
            path.clone(),
            path.with_extension("logs"),
            Arc::new(NullBackend),
        )
    }

    pub fn dependency_setup_preview(
        &self,
        draft: &ProjectDraft,
    ) -> Result<Vec<DependencySetupStep>, CommandError> {
        let steps = dependency_setup_steps(draft, true)?;
        let draft_key = dependency_setup_draft_key(draft)?;
        let inputs = dependency_setup_inputs(draft)?;
        let key = dependency_setup_key(draft, &inputs)?;
        let approval = DependencySetupApproval {
            draft_key: draft_key.clone(),
            steps: steps.clone(),
            inputs,
            created_locks: BTreeMap::new(),
        };
        let mut state = self
            .dependency_setup
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let stale_keys: Vec<_> = state
            .previews
            .iter()
            .filter(|(existing, value)| value.draft_key == draft_key && **existing != key)
            .map(|(existing, _)| existing.clone())
            .collect();
        for stale in stale_keys {
            state.previews.remove(&stale);
            state.succeeded.remove(&stale);
            state.current_preview.retain(|_, key| key != &stale);
        }
        state.current_preview.insert(draft_key, key.clone());
        state.previews.insert(key.clone(), approval);
        while state.previews.len() > 8 {
            if let Some(oldest) = state.previews.keys().next().cloned() {
                state.previews.remove(&oldest);
                state.succeeded.remove(&oldest);
                state.current_preview.retain(|_, key| key != &oldest);
            }
        }
        Ok(steps)
    }

    pub fn dependency_setup_install(
        &self,
        draft: &ProjectDraft,
        approved_steps: &[DependencySetupStep],
    ) -> Result<Vec<DependencySetupOutcome>, CommandError> {
        let draft_key = dependency_setup_draft_key(draft)?;
        let operation = self.operation_guard()?;
        let fresh_steps = dependency_setup_steps(draft, false)?;
        let current_inputs = dependency_setup_inputs(draft)?;
        let approval = {
            let mut state = self
                .dependency_setup
                .lock()
                .map_err(|_| CommandError::new("store_unavailable"))?;
            if state.busy {
                return Err(CommandError::new("dependency_setup_busy"));
            }
            let key = state
                .current_preview
                .get(&draft_key)
                .ok_or_else(|| CommandError::new("dependency_setup_stale"))?
                .clone();
            let approval = state
                .previews
                .get(&key)
                .ok_or_else(|| CommandError::new("dependency_setup_stale"))?;
            let succeeded = state.succeeded.get(&key);
            if approved_steps.is_empty()
                || approved_steps.iter().collect::<BTreeSet<_>>().len() != approved_steps.len()
                || approved_steps
                    .iter()
                    .any(|step| !approval.steps.contains(step))
                || !approved_inputs_match(approval, &current_inputs)
                || approved_steps.iter().any(|step| {
                    !succeeded.is_some_and(|steps| steps.contains(step))
                        && !fresh_steps.contains(step)
                })
                || approval.draft_key != draft_key
            {
                return Err(CommandError::new("dependency_setup_stale"));
            }
            let approval = approval.clone();
            state.busy = true;
            state.cancelled = false;
            (key, approval)
        };
        drop(operation);

        let (key, mut approval) = approval;
        let result = self.run_dependency_setup(&key, draft, approved_steps, &mut approval);
        if let Ok(mut state) = self.dependency_setup.lock() {
            state.active = None;
            state.busy = false;
            if result.is_err() {
                state.cancelled = false;
            }
        }
        result
    }

    fn run_dependency_setup(
        &self,
        key: &str,
        draft: &ProjectDraft,
        steps: &[DependencySetupStep],
        approval: &mut DependencySetupApproval,
    ) -> Result<Vec<DependencySetupOutcome>, CommandError> {
        let mut outcomes = Vec::new();
        for step in steps {
            if self
                .dependency_setup
                .lock()
                .map_err(|_| CommandError::new("store_unavailable"))?
                .cancelled
            {
                return Err(CommandError::new("shutdown_failed"));
            }
            let already_succeeded = self
                .dependency_setup
                .lock()
                .map_err(|_| CommandError::new("store_unavailable"))?
                .succeeded
                .get(key)
                .is_some_and(|succeeded| succeeded.contains(step));
            if already_succeeded {
                outcomes.push(DependencySetupOutcome {
                    step: step.clone(),
                    succeeded: true,
                });
                continue;
            }

            let _operation = self.operation_guard()?;
            if !approved_inputs_match(approval, &dependency_setup_inputs(draft)?) {
                return Err(CommandError::new("dependency_setup_stale"));
            }
            let id = InstanceId::new(format!(
                "dependency-setup-{}",
                NEXT_PROJECT_ID.fetch_add(1, Ordering::Relaxed)
            ))
            .map_err(|_| CommandError::new("store_unavailable"))?;
            let instance = Instance {
                id: id.clone(),
                name: "Dependency setup".into(),
                working_dir: step.working_dir.clone(),
                stack: DetectedStack::Node,
                command: Command {
                    executable: step.executable.clone(),
                    args: step.args.clone(),
                },
                flags: Vec::new(),
                environment: BTreeMap::new(),
                manual_url: None,
            };
            let (events_tx, events_rx) = mpsc::channel();
            let handle = match self.backend.start(&instance, events_tx) {
                Ok(handle) => Arc::<dyn stackpad_core::process::ProcessHandle>::from(handle),
                Err(_) => {
                    outcomes.push(DependencySetupOutcome {
                        step: step.clone(),
                        succeeded: false,
                    });
                    continue;
                }
            };
            self.dependency_setup
                .lock()
                .map_err(|_| CommandError::new("store_unavailable"))?
                .active = Some(handle.clone());
            drop(_operation);

            let succeeded = loop {
                match events_rx.recv() {
                    Ok(ProcessEvent::Exited { instance_id, exit }) if instance_id == id => {
                        break exit.code == 0
                            && !exit.forced
                            && exit.cause == stackpad_core::model::ProcessExitCause::Unrequested;
                    }
                    Ok(ProcessEvent::Exited { .. })
                    | Ok(ProcessEvent::Line { .. })
                    | Ok(ProcessEvent::LogPreview { .. }) => {}
                    Err(_) => break false,
                }
            };
            let current_inputs = dependency_setup_inputs(draft)?;
            for name in expected_regular_lock_names(step) {
                let path = step.working_dir.join(name);
                if approval
                    .inputs
                    .iter()
                    .any(|(input, signature)| input == &path && signature.is_none())
                    && let Some((_, Some(signature))) =
                        current_inputs.iter().find(|(input, _)| input == &path)
                {
                    approval
                        .created_locks
                        .entry(step.clone())
                        .or_default()
                        .insert(path, *signature);
                }
            }
            if let Ok(mut state) = self.dependency_setup.lock() {
                state.active = None;
                state.previews.insert(key.to_owned(), approval.clone());
                if succeeded {
                    state
                        .succeeded
                        .entry(key.to_owned())
                        .or_default()
                        .insert(step.clone());
                }
            }
            outcomes.push(DependencySetupOutcome {
                step: step.clone(),
                succeeded,
            });
        }
        Ok(outcomes)
    }

    pub fn with_backend(path: PathBuf, logs: PathBuf, backend: Arc<dyn ProcessBackend>) -> Self {
        Self {
            store: Arc::new(Mutex::new(ProjectStore::open(path.clone()))),
            store_path: path,
            logs: Arc::new(LogStore::new(logs)),
            backend,
            tunnel_backend: None,
            workers: Mutex::new(BTreeMap::new()),
            views: Arc::new(Mutex::new(BTreeMap::new())),
            operations: Mutex::new(()),
            shutting_down: Arc::new(Mutex::new(false)),
            dependency_setup: Mutex::new(DependencySetupState::default()),
            launch_profiles: Arc::new(Mutex::new(BTreeMap::new())),
            invalidations: Arc::new(Mutex::new(Vec::new())),
            expo_discovery: None,
            #[cfg(test)]
            share_worker_observer: None,
            environment_revision_key: std::hash::RandomState::new(),
        }
    }

    pub fn app_settings_get(&self) -> Result<AppSettings, CommandError> {
        let mut settings = load_app_settings(&self.store_path)?;
        if settings
            .default_add_project_folder
            .as_ref()
            .is_some_and(|path| !path.is_dir())
        {
            settings.default_add_project_folder = None;
        }
        Ok(settings)
    }

    pub fn app_settings_set_default_add_project_folder(
        &self,
        folder: Option<PathBuf>,
    ) -> Result<(), CommandError> {
        if folder.as_ref().is_some_and(|path| !path.is_dir()) {
            return Err(CommandError {
                code: "invalid_request".into(),
                message: "Choose an existing folder.".into(),
            });
        }
        let settings = AppSettings {
            default_add_project_folder: folder,
        };
        save_app_settings(&self.store_path, &settings)
    }

    pub fn open_logs_folder(
        &self,
        open: impl FnOnce(&Path) -> Result<(), CommandError>,
    ) -> Result<(), CommandError> {
        std::fs::create_dir_all(self.logs.directory())
            .map_err(|_| CommandError::new("store_unavailable"))?;
        open(self.logs.directory())
    }

    pub fn with_expo_discovery(
        mut self,
        discover: impl Fn(u16) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.expo_discovery = Some(Arc::new(discover));
        self
    }

    #[cfg(windows)]
    pub fn with_bundled_tunnel(
        mut self,
        resource_root: PathBuf,
        workspace_parent: PathBuf,
    ) -> Self {
        self.tunnel_backend = Some(Arc::new(sharing::bundled_tunnel(
            resource_root,
            workspace_parent,
        )));
        self
    }

    pub fn vault_get_state(&self) -> Result<VaultState, CommandError> {
        let _operation = self.operation_guard()?;
        let store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        Ok(VaultState {
            configured: store.vault_configured().map_err(CommandError::from)?,
            unlocked: store.is_unlocked(),
        })
    }

    pub fn vault_unlock(&self, passphrase: String) -> Result<VaultState, CommandError> {
        let _operation = self.operation_guard()?;
        let mut store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        store
            .unlock_for_desktop(passphrase)
            .map_err(CommandError::from)?;
        Ok(VaultState {
            configured: true,
            unlocked: true,
        })
    }

    pub fn vault_lock(&self) -> Result<VaultState, CommandError> {
        let _operation = self.operation_guard()?;
        let mut store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        store.lock();
        Ok(VaultState {
            configured: store.vault_configured().map_err(CommandError::from)?,
            unlocked: false,
        })
    }

    pub fn instance_environment_list(
        &self,
        project: &str,
        instance: &str,
    ) -> Result<Vec<String>, CommandError> {
        let _operation = self.operation_guard()?;
        let project =
            ProjectId::new(project.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        let instance = InstanceId::new(instance.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .environment_names(&project, &instance)
            .map_err(CommandError::from)
    }

    pub fn instance_environment_reveal(
        &self,
        project: &str,
        instance: &str,
        key: &str,
    ) -> Result<String, CommandError> {
        let _operation = self.operation_guard()?;
        let project =
            ProjectId::new(project.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        let instance = InstanceId::new(instance.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .environment_value(&project, &instance, key)
            .map_err(CommandError::from)?
            .ok_or_else(|| CommandError::new("invalid_request"))
    }

    pub fn instance_environment_save(
        &self,
        project: &str,
        instance: &str,
        changes: &[EnvironmentChange],
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let project =
            ProjectId::new(project.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        let instance = InstanceId::new(instance.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .update_environment(&project, &instance, changes)
            .map_err(CommandError::from)
    }

    fn profile_folder(
        &self,
        project: &str,
        instance: &str,
    ) -> Result<(ProjectId, PathBuf), CommandError> {
        let (saved, instance_id) = self.load_saved_instance(project, instance)?;
        let folder = saved
            .instances
            .iter()
            .find(|item| item.id == instance_id)
            .map(|item| item.working_dir.clone())
            .ok_or_else(|| CommandError::new("instance_not_found"))?;
        Ok((saved.id, folder))
    }

    pub fn environment_migration_sources(
        &self,
        project: &str,
        instance: &str,
    ) -> Result<EnvironmentMigrationSources, CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        let instance = InstanceId::new(instance.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let (encrypted_default, legacy_overrides) = store
            .environment_migration_sources(&project, &instance, &folder)
            .map_err(CommandError::from)?;
        Ok(EnvironmentMigrationSources {
            encrypted_default,
            legacy_overrides,
        })
    }

    pub fn environment_profile_create(
        &self,
        project: &str,
        instance: &str,
        name: &str,
    ) -> Result<(), CommandError> {
        self.environment_profile_create_with_entries(project, instance, name, &[], None)
    }

    pub fn environment_profile_delete(
        &self,
        project: &str,
        instance: &str,
        name: &str,
        expected_working_dir: &Path,
        expected_revision: &str,
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (saved, instance) = self.load_saved_instance(project, instance)?;
        let mut store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let selections = self
            .launch_profiles
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let launch_selections: Vec<_> = selections
            .iter()
            .filter(|((project_id, _), profile)| {
                project_id == project && profile.as_deref() == Some(name)
            })
            .map(|((_, id), _)| {
                InstanceId::new(id.clone()).map_err(|_| CommandError::new("invalid_request"))
            })
            .collect::<Result<_, _>>()?;
        match store
            .delete_environment_profile(
                &saved.id,
                &instance,
                name,
                expected_working_dir,
                expected_revision,
                &launch_selections,
            )
            .map_err(|error| match error {
                StoreError::NotFound => CommandError::new("environment_profile_not_found"),
                error => CommandError::from(error),
            })? {
            EnvironmentProfileDeletion::Deleted => Ok(()),
            EnvironmentProfileDeletion::InUse => {
                Err(CommandError::new("environment_profile_in_use"))
            }
            EnvironmentProfileDeletion::Stale => {
                Err(CommandError::new("environment_profile_stale"))
            }
        }
    }

    pub fn environment_profile_import_preview(
        &self,
        project: &str,
        instance: &str,
    ) -> Result<EnvironmentProfileImportPreview, CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        let folder = self.load_project(&project)?.root.join(folder);
        let path = selected_environment_path(&folder)?;
        let contents = inspect_environment_file(&path)?;
        let contents = contents.as_deref().map(Vec::as_slice);
        let keys = parse_profile_import(contents.unwrap_or_default())
            .into_keys()
            .map(str::to_owned)
            .collect();
        let git_tracking = match git_tracks_environment_file(&folder, &path) {
            "tracked" => EnvironmentGitTracking::Tracked,
            "untracked" => EnvironmentGitTracking::Untracked,
            _ => EnvironmentGitTracking::Unknown,
        };
        Ok(EnvironmentProfileImportPreview {
            exists: contents.is_some(),
            keys,
            revision: environment_revision(&self.environment_revision_key, &path, contents),
            git_tracking,
        })
    }

    pub fn environment_profile_create_with_entries(
        &self,
        project: &str,
        instance: &str,
        name: &str,
        entries: &[EnvironmentChange],
        import: Option<EnvironmentProfileImport>,
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        let mut imported = Vec::new();
        if let Some(import) = import {
            if !import.consent || import.keys.is_empty() {
                return Err(CommandError::new("invalid_request"));
            }
            let path = selected_environment_path(&self.load_project(&project)?.root.join(&folder))?;
            let contents = inspect_environment_file(&path)?
                .ok_or_else(|| CommandError::new("environment_file_stale"))?;
            if environment_revision(&self.environment_revision_key, &path, Some(&contents))
                != import.expected_revision
            {
                return Err(CommandError::new("environment_file_stale"));
            }
            let mut values = parse_profile_import(&contents);
            for key in import.keys {
                let mut value = values
                    .remove(key.as_str())
                    .ok_or_else(|| CommandError::new("invalid_request"))?;
                imported.push(EnvironmentChange::Set {
                    key,
                    value: std::mem::take(&mut *value),
                });
            }
        }
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .create_environment_profile_with_entries(
                &project,
                &folder,
                name,
                entries.iter().chain(&imported),
            )
            .map_err(CommandError::from)
    }

    pub fn instance_environment_legacy_migrate(
        &self,
        project: &str,
        instance: &str,
        name: &str,
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        let instance = InstanceId::new(instance.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .migrate_legacy_environment_to_profile(&project, &instance, &folder, name)
            .map_err(CommandError::from)
    }

    pub fn environment_profile_names(
        &self,
        project: &str,
        instance: &str,
    ) -> Result<Vec<String>, CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .environment_profile_names(&project, &folder)
            .map_err(CommandError::from)
    }

    pub fn environment_profile_editor(
        &self,
        project: &str,
        instance: &str,
        name: &str,
    ) -> Result<EnvironmentProfileEditor, CommandError> {
        let _operation = self.operation_guard()?;
        let project =
            ProjectId::new(project.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        let instance = InstanceId::new(instance.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let editor = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .environment_profile_editor(&project, &instance, name)
            .map_err(|error| match error {
                StoreError::NotFound => CommandError::new("environment_profile_not_found"),
                error => CommandError::from(error),
            })?;
        Ok(EnvironmentProfileEditor {
            keys: editor.keys,
            working_dir: editor.working_dir,
            revision: editor.revision,
        })
    }

    pub fn environment_profile_keys(
        &self,
        project: &str,
        instance: &str,
        name: &str,
    ) -> Result<Vec<String>, CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .environment_profile_keys(&project, &folder, name)
            .map_err(CommandError::from)
    }

    pub fn environment_profile_reveal(
        &self,
        project: &str,
        instance: &str,
        name: &str,
        key: &str,
    ) -> Result<String, CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .environment_profile_value(&project, &folder, name, key)
            .map_err(CommandError::from)?
            .ok_or_else(|| CommandError::new("invalid_request"))
    }

    pub fn environment_profile_save(
        &self,
        project: &str,
        instance: &str,
        name: &str,
        changes: &[EnvironmentChange],
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .update_environment_profile(&project, &folder, name, changes)
            .map_err(CommandError::from)
    }

    pub fn default_environment_keys(
        &self,
        project: &str,
        instance: &str,
    ) -> Result<Vec<String>, CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        let root = self.load_project(&project)?.root;
        Ok(selected_environment_path(&root.join(folder))
            .ok()
            .map(|path| read_launch_env(&path).into_keys().collect())
            .unwrap_or_default())
    }

    pub fn environment_file_preview(
        &self,
        project: &str,
        instance: &str,
    ) -> Result<EnvironmentFilePreview, CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        let path = selected_environment_path(&self.load_project(&project)?.root.join(folder))?;
        let contents = inspect_environment_file(&path)?;
        Ok(EnvironmentFilePreview {
            path: path.clone(),
            exists: contents.is_some(),
            revision: environment_revision(
                &self.environment_revision_key,
                &path,
                contents.as_deref().map(Vec::as_slice),
            ),
        })
    }

    pub fn environment_file_save(
        &self,
        project: &str,
        instance: &str,
        intent: EnvironmentFileIntent,
        expected_revision: &str,
        changes: &[EnvironmentFileChange],
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        let path = selected_environment_path(&self.load_project(&project)?.root.join(folder))?;
        let original = inspect_environment_file(&path)?;
        let original = original.as_deref().map(Vec::as_slice);
        if environment_revision(&self.environment_revision_key, &path, original)
            != expected_revision
            || matches!(intent, EnvironmentFileIntent::Create) && original.is_some()
            || matches!(intent, EnvironmentFileIntent::Edit) && original.is_none()
        {
            return Err(CommandError::new("environment_file_stale"));
        }
        let contents = match (intent, original) {
            (EnvironmentFileIntent::Create, None) => merge_environment_file(&[], changes)?,
            (EnvironmentFileIntent::Edit, Some(original)) => {
                merge_environment_file(original, changes)?
            }
            _ => return Err(CommandError::new("environment_file_stale")),
        };
        if contents.len() as u64 > ENV_FILE_LIMIT {
            return Err(CommandError::new("invalid_request"));
        }
        publish_environment_file(
            &path,
            &contents,
            matches!(intent, EnvironmentFileIntent::Create),
            expected_revision,
            &self.environment_revision_key,
        )
    }

    pub fn environment_file_migrate(
        &self,
        project: &str,
        instance: &str,
        source: EnvironmentMigrationSource,
        expected_revision: &str,
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (project_id, folder) = self.profile_folder(project, instance)?;
        let folder_path = self.load_project(&project_id)?.root.join(folder.clone());
        let path = selected_environment_path(&folder_path)?;
        let original = inspect_environment_file(&path)?;
        let original = original.as_deref().map(Vec::as_slice);
        if environment_revision(&self.environment_revision_key, &path, original)
            != expected_revision
        {
            return Err(CommandError::new("environment_file_stale"));
        }

        let instance_id = InstanceId::new(instance.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let mut store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let values = match source {
            EnvironmentMigrationSource::EncryptedDefault => {
                let keys = store
                    .environment_profile_keys(&project_id, &folder, "Default")
                    .map_err(CommandError::from)?;
                keys.into_iter()
                    .map(|key| {
                        store
                            .environment_profile_value(&project_id, &folder, "Default", &key)
                            .map_err(CommandError::from)?
                            .map(|value| (key, value))
                            .ok_or_else(|| CommandError::new("invalid_request"))
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
            EnvironmentMigrationSource::LegacyOverrides => {
                let keys = store
                    .environment_names(&project_id, &instance_id)
                    .map_err(CommandError::from)?;
                keys.into_iter()
                    .map(|key| {
                        store
                            .environment_value(&project_id, &instance_id, &key)
                            .map_err(CommandError::from)?
                            .map(|value| (key, value))
                            .ok_or_else(|| CommandError::new("invalid_request"))
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        let existing = original.unwrap_or_default();
        let merged = merge_migrated_environment_file(existing, &values)?;
        if merged.len() as u64 > ENV_FILE_LIMIT {
            return Err(CommandError::new("invalid_request"));
        }
        if merged != existing {
            publish_environment_file(
                &path,
                &merged,
                original.is_none(),
                expected_revision,
                &self.environment_revision_key,
            )?;
        }

        let removals: Vec<_> = values
            .iter()
            .map(|(key, _)| EnvironmentChange::Remove { key: key.clone() })
            .collect();
        let clear_result = match source {
            EnvironmentMigrationSource::EncryptedDefault => {
                store.update_environment_profile(&project_id, &folder, "Default", &removals)
            }
            EnvironmentMigrationSource::LegacyOverrides => {
                store.update_environment(&project_id, &instance_id, &removals)
            }
        };
        clear_result.map_err(|_| CommandError::new("environment_migration_partial"))?;
        Ok(())
    }

    pub fn default_environment_reveal(
        &self,
        project: &str,
        instance: &str,
        key: &str,
    ) -> Result<String, CommandError> {
        let _operation = self.operation_guard()?;
        let (project, folder) = self.profile_folder(project, instance)?;
        let root = self.load_project(&project)?.root;
        selected_environment_path(&root.join(folder))
            .ok()
            .and_then(|path| {
                read_launch_env(&path)
                    .into_iter()
                    .find(|(existing, _)| env_key_eq(existing, key))
                    .map(|(_, value)| value)
            })
            .ok_or_else(|| CommandError::new("invalid_request"))
    }

    pub fn instance_environment_profile(
        &self,
        project: &str,
        instance: &str,
    ) -> Result<Option<String>, CommandError> {
        let _operation = self.operation_guard()?;
        let project =
            ProjectId::new(project.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        let instance = InstanceId::new(instance.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        self.load_saved_instance(project.as_str(), instance.as_str())?;
        let key = (project.to_string(), instance.to_string());
        let mut selections = self
            .launch_profiles
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        Ok(selections
            .entry(key)
            .or_insert_with(|| Some("Default".to_owned()))
            .clone())
    }

    pub fn instance_environment_profile_select(
        &self,
        project: &str,
        instance: &str,
        profile: Option<&str>,
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let project =
            ProjectId::new(project.to_owned()).map_err(|_| CommandError::new("invalid_request"))?;
        let instance = InstanceId::new(instance.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let (_, folder) = self.profile_folder(project.as_str(), instance.as_str())?;
        let store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        if let Some(name) = profile
            && !name.eq_ignore_ascii_case("Default")
            && !store
                .environment_profile_names(&project, &folder)
                .map_err(CommandError::from)?
                .iter()
                .any(|item| item == name)
        {
            return Err(CommandError::new("invalid_request"));
        }
        drop(store);
        self.launch_profiles
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
            .insert(
                (project.to_string(), instance.to_string()),
                profile.map(str::to_owned),
            );
        self.invalidate();
        Ok(())
    }

    pub fn instance_settings_get(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<InstanceSettings, CommandError> {
        let (_, id) = self.load_saved_instance(project_id, instance_id)?;
        let project_id = ProjectId::new(project_id.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let project = self.load_project(&project_id)?;
        let instance = project
            .instances
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| CommandError::new("project_not_found"))?;
        Ok(settings_from(instance))
    }

    pub fn instance_settings_save(
        &self,
        project_id: &str,
        instance_id: &str,
        settings: InstanceSettings,
    ) -> Result<InstanceSettingsSaveResult, CommandError> {
        self.save_instance_settings(project_id, instance_id, settings, None)
    }

    fn save_instance_settings(
        &self,
        project_id: &str,
        instance_id: &str,
        settings: InstanceSettings,
        expected_settings: Option<InstanceSettings>,
    ) -> Result<InstanceSettingsSaveResult, CommandError> {
        let _operation = self.operation_guard()?;
        let project_id = ProjectId::new(project_id.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let instance_id = InstanceId::new(instance_id.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let mut store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let summary = store
            .list()
            .map_err(CommandError::from)?
            .into_iter()
            .find(|item| item.project.id == project_id)
            .ok_or_else(|| CommandError::new("project_not_found"))?;
        let instance = summary
            .project
            .instances
            .iter()
            .find(|item| item.id == instance_id)
            .ok_or_else(|| CommandError::new("project_not_found"))?;
        let previous = settings_from(instance);
        if expected_settings.is_some_and(|expected| expected != previous) {
            return Err(CommandError::new("instance_settings_stale"));
        }
        if previous == settings {
            return Ok(InstanceSettingsSaveResult::SavedOnly);
        }
        validate_settings(&previous, &settings)?;
        if previous.working_directory != settings.working_directory
            && (!settings.working_directory.is_absolute() || !settings.working_directory.is_dir())
        {
            return Err(CommandError::new("invalid_settings"));
        }
        let mut updated = instance.clone();
        apply_settings(&mut updated, &settings);
        let folder_changed = previous.working_directory != settings.working_directory;
        if !store
            .update_instance_metadata_if_current(&project_id, instance, &updated)
            .map_err(CommandError::from)?
        {
            return Err(CommandError::new("instance_settings_stale"));
        }
        drop(store);
        if folder_changed && let Ok(mut profiles) = self.launch_profiles.lock() {
            profiles.remove(&(project_id.to_string(), instance_id.to_string()));
        }
        self.invalidate();
        let Ok(tx) = self.worker_tx(project_id.as_str()) else {
            return Ok(InstanceSettingsSaveResult::SavedOnly);
        };
        let (reply, result) = mpsc::channel();
        if tx
            .send(WorkerCommand::UpdateSettings(instance_id, reply))
            .is_err()
        {
            return Ok(InstanceSettingsSaveResult::SavedButRuntimeError {
                stage: "worker".into(),
                message: "Settings saved, but runtime state could not be updated.".into(),
            });
        }
        let outcome =
            result
                .recv()
                .unwrap_or_else(|_| InstanceSettingsSaveResult::SavedButRuntimeError {
                    stage: "worker".into(),
                    message: "Settings saved, but runtime state could not be updated.".into(),
                });
        self.invalidate();
        Ok(outcome)
    }

    pub fn instance_settings_save_with_baseline(
        &self,
        project_id: &str,
        instance_id: &str,
        settings: InstanceSettings,
        expected_settings: InstanceSettings,
    ) -> Result<InstanceSettingsSaveResult, CommandError> {
        self.save_instance_settings(project_id, instance_id, settings, Some(expected_settings))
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
        let store = self
            .store
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let migration_sources = project
            .instances
            .iter()
            .map(|instance| {
                store
                    .environment_migration_sources(&project.id, &instance.id, &instance.working_dir)
                    .map(|sources| (instance.id.clone(), sources.0 || sources.1))
                    .map_err(CommandError::from)
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        drop(store);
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
                let expo_url = expo_url(instance, view);
                let expo_qr = expo_url.and_then(|url| {
                    qrcode::QrCode::new(url.as_bytes()).ok().map(|code| ExpoQr {
                        size: code.width(),
                        modules: code
                            .to_colors()
                            .into_iter()
                            .map(|color| color == qrcode::Color::Dark)
                            .collect(),
                    })
                });
                let working_dir = project.root.join(&instance.working_dir);
                let environment_available = working_dir.is_dir()
                    && (environment_file_available(&working_dir)
                        || working_dir.join(".env.example").is_file())
                    || migration_sources
                        .get(&instance.id)
                        .copied()
                        .unwrap_or(false);
                InstanceDetail {
                    id: instance.id.to_string(),
                    name: instance.name.clone(),
                    working_dir: instance.working_dir.clone(),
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
                    can_open_browser: browser_url(instance, view).is_some(),
                    environment_available,
                    expo_url: expo_url.map(str::to_owned),
                    expo_qr,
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

    pub fn environment_example(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<Vec<EnvironmentExampleEntry>, CommandError> {
        let id = ProjectId::new(project_id.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let project = self.load_project(&id)?;
        let instance = project
            .instances
            .iter()
            .find(|item| item.id.as_str() == instance_id)
            .ok_or_else(|| CommandError::new("instance_not_found"))?;
        Ok(read_environment_example(&project.root.join(&instance.working_dir))?.entries)
    }

    pub fn environment_example_info(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<EnvironmentExample, CommandError> {
        let id = ProjectId::new(project_id.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let project = self.load_project(&id)?;
        let instance = project
            .instances
            .iter()
            .find(|item| item.id.as_str() == instance_id)
            .ok_or_else(|| CommandError::new("instance_not_found"))?;
        read_environment_example(&project.root.join(&instance.working_dir))
    }

    pub fn draft_environment_example(
        &self,
        folder: &Path,
    ) -> Result<Vec<EnvironmentExampleEntry>, CommandError> {
        Ok(read_environment_example(folder)?.entries)
    }

    pub fn draft_environment_example_at(
        &self,
        root: &Path,
        working_dir: &Path,
    ) -> Result<EnvironmentExample, CommandError> {
        let folder = canonical_draft_folder(root, working_dir)?;
        read_environment_example(&folder)
    }

    pub fn draft_environment_file_preview(
        &self,
        root: &Path,
        working_dir: &Path,
    ) -> Result<EnvironmentFilePreview, CommandError> {
        let _operation = self.operation_guard()?;
        let folder = canonical_draft_folder(root, working_dir)?;
        let path = selected_environment_path(&folder)?;
        let contents = inspect_environment_file(&path)?;
        Ok(EnvironmentFilePreview {
            path: path.clone(),
            exists: contents.is_some(),
            revision: environment_revision(
                &self.environment_revision_key,
                &path,
                contents.as_deref().map(Vec::as_slice),
            ),
        })
    }

    pub fn draft_environment_file_save(
        &self,
        root: &Path,
        working_dir: &Path,
        intent: EnvironmentFileIntent,
        expected_revision: &str,
        changes: &[EnvironmentFileChange],
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let folder = canonical_draft_folder(root, working_dir)?;
        let path = selected_environment_path(&folder)?;
        let original = inspect_environment_file(&path)?;
        let original = original.as_deref().map(Vec::as_slice);
        if environment_revision(&self.environment_revision_key, &path, original)
            != expected_revision
            || matches!(intent, EnvironmentFileIntent::Create) && original.is_some()
            || matches!(intent, EnvironmentFileIntent::Edit) && original.is_none()
        {
            return Err(CommandError::new("environment_file_stale"));
        }
        let contents = match (intent, original) {
            (EnvironmentFileIntent::Create, None) => merge_environment_file(&[], changes)?,
            (EnvironmentFileIntent::Edit, Some(original)) => {
                merge_environment_file(original, changes)?
            }
            _ => return Err(CommandError::new("environment_file_stale")),
        };
        if contents.len() as u64 > ENV_FILE_LIMIT {
            return Err(CommandError::new("invalid_request"));
        }
        publish_environment_file(
            &path,
            &contents,
            matches!(intent, EnvironmentFileIntent::Create),
            expected_revision,
            &self.environment_revision_key,
        )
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

    pub fn project_instance_add(
        &self,
        project_id: &str,
        draft: &InstanceDraft,
    ) -> Result<InstanceId, AddProjectError> {
        let unavailable = || AddProjectError {
            code: "store_unavailable".into(),
            message: "Projects are temporarily unavailable.".into(),
            fields: BTreeMap::new(),
        };
        let mut fields = BTreeMap::new();
        if !draft.selected {
            fields.insert("instances".into(), "Select an instance.".into());
        }
        if draft.name.trim().is_empty() {
            fields.insert("name".into(), "Enter an instance name.".into());
        }
        if draft.working_dir.as_os_str().is_empty() {
            fields.insert("folder".into(), "Enter a working folder.".into());
        }
        let command = match &draft.edited_command {
            Some(value) => split_command(value)
                .filter(|parts| parts.first().is_some_and(|part| !part.is_empty()))
                .map(|parts| (PathBuf::from(&parts[0]), parts[1..].to_vec())),
            None if !draft.executable.as_os_str().is_empty() => {
                Some((draft.executable.clone(), draft.args.clone()))
            }
            None => None,
        };
        if command.is_none() {
            fields.insert("command".into(), "Enter a valid command.".into());
        }
        if !fields.is_empty() {
            return Err(AddProjectError::invalid(fields));
        }
        let _operation = self.operation_guard().map_err(|_| unavailable())?;
        let project_id = ProjectId::new(project_id.to_owned()).map_err(|_| unavailable())?;
        let mut store = self.store.lock().map_err(|_| unavailable())?;
        let project = store
            .list()
            .map_err(|_| unavailable())?
            .into_iter()
            .find(|row| row.project.id == project_id)
            .ok_or_else(unavailable)?
            .project;
        if project
            .instances
            .iter()
            .any(|i| i.name.trim().eq_ignore_ascii_case(draft.name.trim()))
        {
            return Err(AddProjectError::invalid(BTreeMap::from([(
                "name".into(),
                "Instance names must be unique.".into(),
            )])));
        }
        let id = loop {
            let candidate = format!(
                "instance-{}-{}",
                std::process::id(),
                NEXT_PROJECT_ID.fetch_add(1, Ordering::Relaxed)
            );
            if !project.instances.iter().any(|i| i.id.as_str() == candidate) {
                break InstanceId::new(candidate).map_err(|_| unavailable())?;
            }
        };
        let (executable, args) = command.ok_or_else(unavailable)?;
        let instance = Instance {
            id: id.clone(),
            name: draft.name.trim().to_owned(),
            working_dir: draft.working_dir.clone(),
            stack: match draft.stack {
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
        };
        store
            .add_instance_metadata(&project_id, &instance)
            .map_err(|_| unavailable())?;
        drop(store);
        self.invalidate();
        let sync_error = || AddProjectError {
            code: "runtime_sync_failed".into(),
            message: "Instance saved, but runtime synchronization failed. Reload the project."
                .into(),
            fields: BTreeMap::new(),
        };
        let worker = self
            .workers
            .lock()
            .map_err(|_| sync_error())?
            .get(project_id.as_str())
            .map(|w| w.tx.clone());
        if let Some(worker) = worker {
            let (reply, result) = mpsc::channel();
            worker
                .send(WorkerCommand::AddInstance(id.clone(), reply))
                .map_err(|_| sync_error())?;
            result
                .recv()
                .map_err(|_| sync_error())?
                .map_err(|_| sync_error())?;
        }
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

    pub fn instance_restart(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (project, instance_key) = self.load_saved_instance(project_id, instance_id)?;
        let tx = self.worker(project_id, project)?;
        let (reply, result) = mpsc::channel();
        tx.send(WorkerCommand::RestartInstance(instance_key, reply))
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

    pub fn share_start(
        &self,
        project_id: &str,
        instance_id: &str,
        consent: bool,
    ) -> Result<ShareSnapshot, CommandError> {
        self.share_start_for_view(project_id, instance_id, consent, None)
    }

    fn share_start_for_view(
        &self,
        project_id: &str,
        instance_id: &str,
        consent: bool,
        expected_guard: Option<&str>,
    ) -> Result<ShareSnapshot, CommandError> {
        let (_, instance) = self.load_saved_instance(project_id, instance_id)?;
        if !consent {
            return Err(CommandError::new("share_consent_required"));
        }
        let (target, _) = self.inspect_share(project_id, &instance)?;
        if expected_guard.is_some_and(|guard| guard != target.start_guard()) {
            return Err(CommandError::new("share_origin_unavailable"));
        }
        let operation = self.operation_guard().map_err(|error| {
            if error.code == "shutdown_failed" {
                CommandError::new("share_not_running")
            } else {
                error
            }
        })?;
        let (reply, result) = mpsc::channel();
        self.worker_tx(project_id)?
            .send(WorkerCommand::StartShare(instance, target, reply))
            .map_err(|_| CommandError::new("share_unavailable"))?;
        drop(operation);
        result
            .recv()
            .map_err(|_| CommandError::new("share_unavailable"))?
    }

    pub fn share_start_guarded(
        &self,
        project_id: &str,
        instance_id: &str,
        consent: bool,
        start_guard: &str,
    ) -> Result<ShareSnapshot, CommandError> {
        self.share_start_for_view(project_id, instance_id, consent, Some(start_guard))
    }

    pub fn share_status(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<ShareSnapshot, CommandError> {
        let (_, instance) = self.load_saved_instance(project_id, instance_id)?;
        match self.inspect_share(project_id, &instance) {
            Ok((_, snapshot)) => Ok(snapshot),
            Err(error)
                if matches!(
                    error.code.as_str(),
                    "share_not_running" | "share_origin_unavailable"
                ) =>
            {
                Ok(ShareSnapshot::Off { origin: None })
            }
            Err(error) => Err(error),
        }
    }

    pub fn share_status_for_view(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<ShareView, CommandError> {
        let (_, instance) = self.load_saved_instance(project_id, instance_id)?;
        let (target, snapshot) = match self.inspect_share(project_id, &instance) {
            Ok(result) => result,
            Err(error)
                if matches!(
                    error.code.as_str(),
                    "share_not_running" | "share_origin_unavailable"
                ) =>
            {
                return Ok(ShareView {
                    snapshot: ShareSnapshot::Off { origin: None },
                    start_guard: None,
                });
            }
            Err(error) => return Err(error),
        };
        Ok(ShareView {
            snapshot,
            start_guard: Some(target.start_guard()),
        })
    }

    pub fn share_stop(
        &self,
        project_id: &str,
        instance_id: &str,
    ) -> Result<ShareSnapshot, CommandError> {
        self.share_stop_expected(project_id, instance_id, None)
    }

    fn share_stop_expected(
        &self,
        project_id: &str,
        instance_id: &str,
        expected_generation: Option<u64>,
    ) -> Result<ShareSnapshot, CommandError> {
        let (_, instance) = self.load_saved_instance(project_id, instance_id)?;
        // Shutdown can hold the operations lock while waiting for provider cleanup.
        if *self
            .shutting_down
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?
        {
            return Err(CommandError::new("share_unavailable"));
        }
        let operation = self.operation_guard().map_err(|error| {
            if error.code == "shutdown_failed" {
                CommandError::new("share_unavailable")
            } else {
                error
            }
        })?;
        let tx = match self.worker_tx(project_id) {
            Ok(tx) => tx,
            Err(error) if error.code == "project_not_found" => {
                return Ok(ShareSnapshot::Off { origin: None });
            }
            Err(error) => return Err(error),
        };
        let (reply, result) = mpsc::channel();
        let command = match expected_generation {
            Some(generation) => WorkerCommand::StopShareGuarded(instance, generation, reply),
            None => WorkerCommand::StopShare(instance, reply),
        };
        tx.send(command)
            .map_err(|_| CommandError::new("share_unavailable"))?;
        drop(operation);
        result
            .recv()
            .map_err(|_| CommandError::new("share_unavailable"))?
    }

    pub fn share_stop_guarded(
        &self,
        project_id: &str,
        instance_id: &str,
        expected_generation: u64,
    ) -> Result<ShareSnapshot, CommandError> {
        self.share_stop_expected(project_id, instance_id, Some(expected_generation))
    }

    fn inspect_share(
        &self,
        project_id: &str,
        instance: &InstanceId,
    ) -> Result<(ShareTarget, ShareSnapshot), CommandError> {
        let shutting_down = self
            .shutting_down
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        if *shutting_down {
            return Err(CommandError::new("share_not_running"));
        }
        let views = self
            .views
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        let view = views
            .get(project_id)
            .ok_or_else(|| CommandError::new("share_not_running"))?;
        let target = view.share_target(instance)?;
        let snapshot = view
            .browser_runs
            .get(instance.as_str())
            .and_then(|run| run.share.as_ref())
            .filter(|(current, _)| *current == target)
            .map(|(_, snapshot)| snapshot.clone())
            .unwrap_or_else(|| ShareSnapshot::Off {
                origin: Some(target.origin_url()),
            });
        Ok((target, snapshot))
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
        self.cancel_dependency_setup()?;
        let _operation = self
            .operations
            .lock()
            .map_err(|_| CommandError::new("shutdown_failed"))?;
        self.cancel_dependency_setup()?;
        self.shutdown_locked()
    }

    pub fn shutdown_if_idle(&self) -> Result<bool, CommandError> {
        let _operation = self
            .operations
            .lock()
            .map_err(|_| CommandError::new("shutdown_failed"))?;
        {
            let workers = self
                .workers
                .lock()
                .map_err(|_| CommandError::new("shutdown_failed"))?;
            for worker in workers.values() {
                let (reply, result) = mpsc::channel();
                worker
                    .tx
                    .send(WorkerCommand::Active(reply))
                    .map_err(|_| CommandError::new("shutdown_failed"))?;
                if result
                    .recv()
                    .map_err(|_| CommandError::new("shutdown_failed"))?
                {
                    return Ok(false);
                }
            }
        }
        if self
            .dependency_setup
            .lock()
            .map_err(|_| CommandError::new("shutdown_failed"))?
            .busy
        {
            return Ok(false);
        }
        *self
            .shutting_down
            .lock()
            .map_err(|_| CommandError::new("shutdown_failed"))? = true;
        self.shutdown_locked()?;
        Ok(true)
    }

    fn shutdown_locked(&self) -> Result<(), CommandError> {
        self.cancel_dependency_setup()?;
        self.store
            .lock()
            .map_err(|_| CommandError::new("shutdown_failed"))?
            .lock();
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

    fn cancel_dependency_setup(&self) -> Result<(), CommandError> {
        let active = {
            let mut state = self
                .dependency_setup
                .lock()
                .map_err(|_| CommandError::new("shutdown_failed"))?;
            state.cancelled = true;
            state.active.take()
        };
        if let Some(handle) = active
            && self.backend.stop(handle.as_ref()).is_err()
        {
            if let Ok(mut state) = self.dependency_setup.lock() {
                state.active = Some(handle);
            }
            return Err(CommandError::new("shutdown_failed"));
        }
        Ok(())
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
                    browser_runs: BTreeMap::new(),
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
        let instance_key = InstanceId::new(instance_id.to_owned())
            .map_err(|_| CommandError::new("invalid_request"))?;
        let project = self.load_project(&project_key)?;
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

    pub fn instance_open_browser(
        &self,
        project_id: &str,
        instance_id: &str,
        open: impl FnOnce(&str) -> Result<(), ()>,
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let (project, id) = self.load_saved_instance(project_id, instance_id)?;
        let instance = project
            .instances
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| CommandError::new("instance_not_found"))?;
        if instance
            .manual_url
            .as_deref()
            .is_none_or(|url| !valid_browser_url(url))
            && let Ok(tx) = self.worker_tx(project_id)
        {
            let (reply, result) = mpsc::channel();
            tx.send(WorkerCommand::InstanceActive(id, reply))
                .map_err(|_| CommandError::new("browser_unavailable"))?;
            if !result.recv().unwrap_or(false) {
                return Err(CommandError::new("browser_unavailable"));
            }
        }
        let url = {
            let views = self
                .views
                .lock()
                .map_err(|_| CommandError::new("store_unavailable"))?;
            browser_url(instance, views.get(project_id))
                .ok_or_else(|| CommandError::new("browser_unavailable"))?
                .to_owned()
        };
        open(&url).map_err(|_| CommandError::new("browser_open_failed"))
    }

    pub fn project_open_browser(
        &self,
        project_id: &str,
        mut open: impl FnMut(&str) -> Result<(), ()>,
    ) -> Result<(), CommandError> {
        let _operation = self.operation_guard()?;
        let id = ProjectId::new(project_id.to_owned())
            .map_err(|_| CommandError::new("project_not_found"))?;
        let project = self.load_project(&id)?;
        let tx = self.worker_tx(project_id)?;
        let mut failed = false;
        for instance in &project.instances {
            let (reply, result) = mpsc::channel();
            tx.send(WorkerCommand::InstanceActive(instance.id.clone(), reply))
                .map_err(|_| CommandError::new("browser_unavailable"))?;
            if !result.recv().unwrap_or(false) {
                continue;
            }
            let url = {
                let views = self
                    .views
                    .lock()
                    .map_err(|_| CommandError::new("store_unavailable"))?;
                let view = views.get(project_id);
                if !view.is_some_and(|view| {
                    view.states.get(instance.id.as_str()) == Some(&InstanceState::Running)
                }) || expo_url(instance, view)
                    .is_some_and(|url| qrcode::QrCode::new(url.as_bytes()).is_ok())
                {
                    None
                } else {
                    browser_url(instance, view).map(str::to_owned)
                }
            };
            if let Some(url) = url
                && open(&url).is_err()
            {
                failed = true;
            }
        }
        if failed {
            Err(CommandError::new("browser_open_failed"))
        } else {
            Ok(())
        }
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

    fn worker_tx(&self, id: &str) -> Result<Arc<mpsc::Sender<WorkerCommand>>, CommandError> {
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
    ) -> Result<Arc<mpsc::Sender<WorkerCommand>>, CommandError> {
        let mut workers = self
            .workers
            .lock()
            .map_err(|_| CommandError::new("store_unavailable"))?;
        if let Some(worker) = workers.get(id) {
            return Ok(worker.tx.clone());
        }
        let (tx, rx) = mpsc::channel();
        let tx = Arc::new(tx);
        let worker_tx = Arc::downgrade(&tx);
        let (events_tx, events_rx) = mpsc::channel();
        let mut store = ProjectStore::open(self.store_path.clone());
        let backend = self.backend.clone();
        let tunnel_backend = self.tunnel_backend.clone();
        #[cfg(test)]
        let share_worker_observer = self.share_worker_observer.clone();
        let shutting_down = self.shutting_down.clone();
        let logs = self.logs.clone();
        let views = self.views.clone();
        let invalidations = self.invalidations.clone();
        let shared_store = self.store.clone();
        let launch_profiles = self.launch_profiles.clone();
        let event_store = self.store.clone();
        let expo_discovery = self.expo_discovery.clone();
        let shared_project_id = project.id.clone();
        let project_root = project.root.clone();
        let worker_id = id.to_owned();
        let mut instances = project
            .instances
            .iter()
            .map(|i| i.id.clone())
            .collect::<Vec<_>>();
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
            let discovery_invalidations = invalidations.clone();
            let event_views = views.clone();
            let event_worker_id = worker_id.clone();
            let event_project_id = shared_project_id.clone();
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
                            let port = if matches!(
                                log.line.stream,
                                stackpad_core::model::OutputStream::Stdout
                            ) {
                                expo_readiness_port(&display_log_text(&log.line.text))
                            } else {
                                None
                            };
                            let eligible = port.is_some()
                                && expo_discovery.is_some()
                                && event_store
                                    .lock()
                                    .ok()
                                    .and_then(|store| store.list().ok())
                                    .and_then(|projects| {
                                        projects
                                            .into_iter()
                                            .find(|p| p.project.id == event_project_id)
                                    })
                                    .and_then(|p| {
                                        p.project
                                            .instances
                                            .into_iter()
                                            .find(|i| i.id == event.instance_id)
                                    })
                                    .is_some_and(|i| {
                                        i.stack == DetectedStack::Expo && i.manual_url.is_none()
                                    });
                            let mut request = None;
                            if let Ok(mut all) = event_views.lock()
                                && let Some(view) = all.get_mut(&event_worker_id)
                            {
                                if let Some(run) =
                                    view.browser_runs.get_mut(event.instance_id.as_str())
                                    && run.active
                                    && run.requested == run.observed
                                    && let Some(scanner) = run.scanner.as_mut()
                                {
                                    let previous = scanner.current().browser.clone();
                                    let previous_expo = scanner.current().expo.clone();
                                    scanner.scan(&log.line.text);
                                    if previous != scanner.current().browser
                                        || previous_expo != scanner.current().expo
                                    {
                                        let _ = wake_tx.try_send(());
                                    }
                                    if eligible
                                        && scanner
                                            .current()
                                            .expo
                                            .as_deref()
                                            .filter(|url| valid_expo_url(url))
                                            .is_none()
                                        && run.discovered_expo.is_none()
                                        && let Some(port) = port
                                        && run.discovery_ports.len() < 4
                                        && run.discovery_ports.insert(port)
                                    {
                                        request = run
                                            .discovery_token
                                            .clone()
                                            .map(|token| (port, run.observed, token));
                                    }
                                }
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
                                        text: display_log_text(&log.line.text),
                                    });
                            }
                            if let Some((port, generation, token)) = request
                                && let Some(discover) = expo_discovery.clone()
                            {
                                let views = event_views.clone();
                                let worker_id = event_worker_id.clone();
                                let instance_id = event.instance_id.to_string();
                                let invalidations = discovery_invalidations.clone();
                                thread::spawn(move || {
                                    let result = discover(port)
                                        .filter(|url| url.len() <= 2048 && valid_expo_url(url));
                                    if let Some(url) = result
                                        && let Ok(mut all) = views.lock()
                                        && let Some(run) =
                                            all.get_mut(&worker_id).and_then(|view| {
                                                view.browser_runs.get_mut(&instance_id)
                                            })
                                        && run.active
                                        && run.requested == generation
                                        && run.observed == generation
                                        && run
                                            .discovery_token
                                            .as_ref()
                                            .is_some_and(|current| Arc::ptr_eq(current, &token))
                                        && run
                                            .scanner
                                            .as_ref()
                                            .and_then(|scanner| scanner.current().expo.as_deref())
                                            .filter(|url| valid_expo_url(url))
                                            .is_none()
                                    {
                                        run.discovered_expo = Some(url);
                                        drop(all);
                                        publish_invalidation(&invalidations);
                                    }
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
                                        text: display_log_text(&line.text),
                                    });
                            }
                        }
                        SessionEventData::Status(status) => {
                            if let Ok(mut all) = event_views.lock()
                                && let Some(view) = all.get_mut(&event_worker_id)
                            {
                                let run = view
                                    .browser_runs
                                    .entry(event.instance_id.to_string())
                                    .or_default();
                                match status.state() {
                                    InstanceState::Starting => {
                                        run.observed += 1;
                                        run.share_run_id = next_share_run_id();
                                        run.active = run.observed == run.requested;
                                        run.scanner = run.active.then(|| UrlScanner::new(None));
                                        run.share = None;
                                        run.discovered_expo = None;
                                        run.discovery_ports.clear();
                                        run.discovery_token = Some(Arc::new(()));
                                    }
                                    InstanceState::Exited
                                    | InstanceState::Failed
                                    | InstanceState::Stopped => {
                                        run.active = false;
                                        run.share_run_id = None;
                                        run.scanner = None;
                                        run.share = None;
                                        run.discovered_expo = None;
                                        run.discovery_ports.clear();
                                        run.discovery_token = None;
                                    }
                                    _ => {}
                                }
                                if status.state() != InstanceState::Running {
                                    view.ports.remove(event.instance_id.as_str());
                                }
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
            let mut shares: BTreeMap<InstanceId, Share> = BTreeMap::new();
            let mut pending_shares: BTreeMap<InstanceId, PendingShare> = BTreeMap::new();
            let poll_interval = std::time::Duration::from_millis(50);
            let mut next_share_poll = Instant::now();
            let share_target = |session: &Session<'_>, id: &InstanceId| {
                let shutting_down = shutting_down
                    .lock()
                    .map_err(|_| CommandError::new("store_unavailable"))?;
                if *shutting_down
                    || session.status(id).map(|status| status.state())
                        != Some(InstanceState::Running)
                {
                    return Err(CommandError::new("share_not_running"));
                }
                let all = views
                    .lock()
                    .map_err(|_| CommandError::new("store_unavailable"))?;
                all.get(&worker_id)
                    .ok_or_else(|| CommandError::new("share_not_running"))?
                    .share_target(id)
            };
            let project_share =
                |session: &Session<'_>,
                 id: &InstanceId,
                 share: Option<(ShareTarget, ShareSnapshot)>| {
                    // Shutdown and share publication are ordered by this lock.
                    let shutdown = shutting_down
                        .lock()
                        .map_err(|_| CommandError::new("store_unavailable"))?;
                    if *shutdown && share.is_some() {
                        return Err(CommandError::new("share_not_running"));
                    }
                    let mut all = views
                        .lock()
                        .map_err(|_| CommandError::new("store_unavailable"))?;
                    let view = all
                        .get_mut(&worker_id)
                        .ok_or_else(|| CommandError::new("share_not_running"))?;
                    if let Some((target, _)) = &share
                        && view.share_target(id)? != *target
                    {
                        return Err(CommandError::new("share_origin_unavailable"));
                    }
                    let run = view
                        .browser_runs
                        .get_mut(id.as_str())
                        .ok_or_else(|| CommandError::new("share_not_running"))?;
                    let projection = share;
                    if projection.is_some()
                        && session.status(id).map(|status| status.state())
                            != Some(InstanceState::Running)
                    {
                        return Err(CommandError::new("share_not_running"));
                    }
                    let changed = run.share != projection;
                    if changed {
                        run.share = projection;
                        #[cfg(test)]
                        if let Some(observer) = &share_worker_observer
                            && matches!(run.share, Some((_, ShareSnapshot::Live { .. })))
                        {
                            let _ = observer.send(ShareWorkerObservation::LiveProjected);
                        }
                    }
                    drop(all);
                    drop(shutdown);
                    if changed {
                        publish_invalidation(&invalidations);
                    }
                    Ok(())
                };
            let block_share =
                |id: &InstanceId,
                 shares: &mut BTreeMap<InstanceId, Share>,
                 pending: &mut BTreeMap<InstanceId, PendingShare>| {
                    let blocked_run = if let Ok(mut all) = views.lock()
                        && let Some(run) = all
                            .get_mut(&worker_id)
                            .and_then(|view| view.browser_runs.get_mut(id.as_str()))
                    {
                        let newly_blocked = run.active
                            && run.observed == run.requested
                            && run.share_blocked_run != Some(run.requested);
                        run.share_blocked_run = Some(run.requested);
                        run.share = None;
                        newly_blocked.then_some(run.requested)
                    } else {
                        None
                    };
                    if let Some(launch) = pending.get_mut(id) {
                        launch.cancel("share_not_running");
                    }
                    publish_invalidation(&invalidations);
                    shares.remove(id);
                    blocked_run
                };
            let reap_cancelled_share =
                |id: &InstanceId, pending: &mut BTreeMap<InstanceId, PendingShare>| {
                    if let Some(mut launch) = pending.remove(id) {
                        launch.reap();
                    }
                };
            let discard_previous_share =
                |id: &InstanceId,
                 shares: &mut BTreeMap<InstanceId, Share>,
                 pending: &mut BTreeMap<InstanceId, PendingShare>| {
                    if shares.contains_key(id) || pending.contains_key(id) {
                        block_share(id, shares, pending);
                        reap_cancelled_share(id, pending);
                    }
                };
            let stop_for_restart =
                |session: &mut Session<'_>,
                 id: &InstanceId,
                 shares: &mut BTreeMap<InstanceId, Share>,
                 pending: &mut BTreeMap<InstanceId, PendingShare>| {
                    let blocked_run = block_share(id, shares, pending);
                    let active = session.status(id).is_some_and(|status| {
                        matches!(
                            status.state(),
                            InstanceState::Running | InstanceState::Starting
                        )
                    });
                    let result = if active { session.stop(id) } else { Ok(()) };
                    // The replacement cannot start until the cancelled launch drops its tunnel.
                    if result.is_ok() {
                        reap_cancelled_share(id, pending);
                    }
                    if result.is_err()
                        && let Some(blocked_run) = blocked_run
                        && let Ok(mut all) = views.lock()
                        && let Some(run) = all
                            .get_mut(&worker_id)
                            .and_then(|view| view.browser_runs.get_mut(id.as_str()))
                        && run.active
                        && run.requested == blocked_run
                        && run.observed == blocked_run
                        && run.share_blocked_run == Some(blocked_run)
                        && session.status(id).map(|status| status.state())
                            == Some(InstanceState::Running)
                    {
                        run.share_blocked_run = None;
                        drop(all);
                        publish_invalidation(&invalidations);
                    }
                    result
                };
            let mut refresh_shares =
                |session: &Session<'_>,
                 shares: &mut BTreeMap<InstanceId, Share>,
                 pending: &mut BTreeMap<InstanceId, PendingShare>| {
                    if Instant::now() >= next_share_poll {
                        let mut ready = Vec::new();
                        shares.retain(|id, share| {
                            if share_target(session, id).ok() == Some(share.target) {
                                let current = match share.poll() {
                                    SharePoll::Failed => project_share(
                                        session,
                                        id,
                                        Some((share.target, share.snapshot.clone())),
                                    )
                                    .is_ok(),
                                    SharePoll::Ready(generation) => {
                                        ready.push((id.clone(), generation));
                                        share_target(session, id).ok() == Some(share.target)
                                    }
                                    SharePoll::Unchanged => {
                                        share_target(session, id).ok() == Some(share.target)
                                    }
                                };
                                if current {
                                    return true;
                                }
                            }
                            let _ = project_share(session, id, None);
                            false
                        });
                        // Give commands queued during polling their FIFO turn before publishing.
                        if !ready.is_empty()
                            && let Some(tx) = worker_tx.upgrade()
                        {
                            let _ = tx.send(WorkerCommand::CommitReadyShares(ready));
                        }
                        next_share_poll = Instant::now() + poll_interval;
                    }
                    pending.retain(|id, launch| {
                        if share_target(session, id).ok() != Some(launch.target) {
                            launch.cancel("share_not_running");
                        }
                        if !launch.is_finished() {
                            return true;
                        }
                        if let Some((share, replies)) = launch.reap() {
                            let outcome = match project_share(
                                session,
                                id,
                                Some((share.target, share.snapshot.clone())),
                            ) {
                                Ok(()) => {
                                    let snapshot = share.snapshot.clone();
                                    shares.insert(id.clone(), share);
                                    Ok(snapshot)
                                }
                                Err(error) => {
                                    drop(share);
                                    Err(error)
                                }
                            };
                            for reply in replies {
                                let _ = reply.send(outcome.clone());
                            }
                        } else {
                            let _ = project_share(session, id, None);
                        }
                        false
                    });
                };
            let cancel_pending = |pending: &mut BTreeMap<InstanceId, PendingShare>| {
                for launch in pending.values_mut() {
                    launch.cancel("share_not_running");
                }
            };
            let reap_pending = |pending: &mut BTreeMap<InstanceId, PendingShare>| {
                for (_, mut launch) in std::mem::take(pending) {
                    launch.reap();
                }
            };
            let stop_snapshot = |session: &Session<'_>, id: &InstanceId| {
                let origin = match share_target(session, id) {
                    Ok(target) => Some(target.origin_url()),
                    Err(error)
                        if matches!(
                            error.code.as_str(),
                            "share_not_running" | "share_origin_unavailable"
                        ) =>
                    {
                        None
                    }
                    Err(error) => return Err(error),
                };
                Ok(ShareSnapshot::Off { origin })
            };
            let stop_share = |session: &Session<'_>,
                              shares: &mut BTreeMap<InstanceId, Share>,
                              pending_shares: &mut BTreeMap<InstanceId, PendingShare>,
                              id: InstanceId,
                              expected_generation: Option<u64>,
                              reply: ShareReply| {
                #[cfg(test)]
                if let Some(observer) = &share_worker_observer {
                    let _ = observer.send(ShareWorkerObservation::StopDispatched);
                }
                let current_generation = pending_shares
                    .get(&id)
                    .map(|launch| launch.generation)
                    .or_else(|| shares.get(&id).map(|share| share.generation));
                if let (Some(expected), Some(current)) = (expected_generation, current_generation)
                    && expected != current
                {
                    let _ = reply.send(Err(CommandError::new("share_unavailable")));
                    return;
                }
                let outcome = (|| {
                    if expected_generation.is_some() && current_generation.is_none() {
                        return stop_snapshot(session, &id);
                    }
                    let share = shares.remove(&id);
                    if share.is_some() || pending_shares.contains_key(&id) {
                        project_share(session, &id, None)?;
                    }
                    drop(share);
                    stop_snapshot(session, &id)
                })();
                if let Some(launch) = pending_shares.get_mut(&id) {
                    launch.stop(reply, outcome);
                } else {
                    let _ = reply.send(outcome);
                }
            };
            loop {
                let command = match rx.recv_timeout(poll_interval) {
                    Ok(command) => Some(command),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let woken = wake_rx.try_recv().is_ok();
                update_projection(&session, &views, &worker_id, &instances);
                if woken {
                    publish_invalidation(&event_invalidations);
                }
                let Some(command) = command else {
                    refresh_shares(&session, &mut shares, &mut pending_shares);
                    continue;
                };
                match command {
                    WorkerCommand::StartShare(id, target, reply) => {
                        let outcome = (|| {
                            if share_target(&session, &id)? != target {
                                return Err(CommandError::new("share_origin_unavailable"));
                            }
                            if let Some(launch) = pending_shares.get_mut(&id) {
                                return if launch.add_start(target, &reply) {
                                    Ok(None)
                                } else {
                                    Err(CommandError::new("share_unavailable"))
                                };
                            }
                            if let Some(share) = shares.get(&id)
                                && share.active()
                            {
                                if share.target != target {
                                    return Err(CommandError::new("share_unavailable"));
                                }
                                project_share(
                                    &session,
                                    &id,
                                    Some((share.target, share.snapshot.clone())),
                                )?;
                                return Ok(Some(share.snapshot.clone()));
                            }
                            let backend = tunnel_backend
                                .clone()
                                .ok_or_else(|| CommandError::new("share_unavailable"))?;
                            let belongs = session.run_process_membership(&id).ok_or_else(|| {
                                CommandError::new(TunnelFailure::SetupUnavailable.code())
                            })?;
                            if share_target(&session, &id)? != target {
                                return Err(CommandError::new("share_origin_unavailable"));
                            }
                            let share = Share::new(target)?;
                            let generation = share.generation;
                            project_share(
                                &session,
                                &id,
                                Some((
                                    target,
                                    ShareSnapshot::Starting {
                                        origin: target.origin_url(),
                                        generation,
                                    },
                                )),
                            )?;
                            let launch = match PendingShare::spawn(share, backend, belongs, &reply)
                            {
                                Ok(launch) => launch,
                                Err(error) => {
                                    let _ = project_share(&session, &id, None);
                                    return Err(error);
                                }
                            };
                            pending_shares.insert(id, launch);
                            Ok(None)
                        })();
                        if let Some(outcome) = outcome.transpose() {
                            let _ = reply.send(outcome);
                        }
                    }
                    WorkerCommand::StopShare(id, reply) => {
                        stop_share(&session, &mut shares, &mut pending_shares, id, None, reply)
                    }
                    WorkerCommand::StopShareGuarded(id, generation, reply) => stop_share(
                        &session,
                        &mut shares,
                        &mut pending_shares,
                        id,
                        Some(generation),
                        reply,
                    ),
                    WorkerCommand::CommitReadyShares(ready) => {
                        for (id, generation) in ready {
                            if let Some(share) = shares.get_mut(&id)
                                && share.commit_ready(generation)
                                && project_share(
                                    &session,
                                    &id,
                                    Some((share.target, share.snapshot.clone())),
                                )
                                .is_err()
                            {
                                let _ = project_share(&session, &id, None);
                                shares.remove(&id);
                            }
                        }
                    }
                    WorkerCommand::AddInstance(id, reply) => {
                        let instance = shared_store
                            .lock()
                            .ok()
                            .and_then(|store| store.list().ok())
                            .and_then(|projects| {
                                projects
                                    .into_iter()
                                    .find(|p| p.project.id == shared_project_id)
                            })
                            .and_then(|p| p.project.instances.into_iter().find(|i| i.id == id));
                        let result = instance
                            .ok_or(())
                            .and_then(|instance| session.insert_instance(instance).map_err(|_| ()));
                        if result.is_ok() {
                            instances.push(id);
                            update_projection(&session, &views, &worker_id, &instances);
                        }
                        let _ = reply.send(result);
                    }
                    WorkerCommand::Run(reply) => {
                        let targets: Vec<_> = instances
                            .iter()
                            .filter(|id| {
                                session.status(id).is_none_or(|s| {
                                    !matches!(
                                        s.state(),
                                        InstanceState::Running | InstanceState::Starting
                                    )
                                })
                            })
                            .cloned()
                            .collect();
                        let selections = launch_profiles
                            .lock()
                            .map(|profiles| {
                                profiles
                                    .iter()
                                    .filter(|((project, _), _)| {
                                        project == shared_project_id.as_str()
                                    })
                                    .map(|((_, instance), profile)| {
                                        (instance.clone(), profile.clone())
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let prepared = match prepare_launches(
                            &shared_store,
                            &shared_project_id,
                            &targets,
                            &project_root,
                            &selections,
                        ) {
                            Ok(prepared) => prepared,
                            Err(locked) => {
                                let _ = reply.send(Err(locked));
                                continue;
                            }
                        };
                        for id in &targets {
                            discard_previous_share(id, &mut shares, &mut pending_shares);
                        }
                        if let Ok(mut all) = views.lock()
                            && let Some(view) = all.get_mut(&worker_id)
                        {
                            for id in &targets {
                                view.ports.remove(id.as_str());
                                view.exits.remove(id.as_str());
                                let run = view.browser_runs.entry(id.to_string()).or_default();
                                run.requested += 1;
                                run.active = false;
                                run.scanner = None;
                            }
                        }
                        let mut result = Ok(());
                        for (id, launch) in targets.iter().zip(prepared) {
                            if session.start_prepared(id, launch).is_err() {
                                result = Err(false);
                            }
                        }
                        update_projection(&session, &views, &worker_id, &instances);
                        let _ = reply.send(result);
                    }
                    WorkerCommand::Start(id, reply) => {
                        let selections = launch_profiles
                            .lock()
                            .map(|profiles| {
                                profiles
                                    .iter()
                                    .filter(|((project, _), _)| {
                                        project == shared_project_id.as_str()
                                    })
                                    .map(|((_, instance), profile)| {
                                        (instance.clone(), profile.clone())
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let mut prepared = match prepare_launches(
                            &shared_store,
                            &shared_project_id,
                            std::slice::from_ref(&id),
                            &project_root,
                            &selections,
                        ) {
                            Ok(prepared) => prepared,
                            Err(locked) => {
                                let _ = reply.send(Err(locked));
                                continue;
                            }
                        };
                        let inactive = session.status(&id).is_none_or(|status| {
                            !matches!(
                                status.state(),
                                InstanceState::Running | InstanceState::Starting
                            )
                        });
                        let result = if inactive {
                            discard_previous_share(&id, &mut shares, &mut pending_shares);
                            if let Ok(mut all) = views.lock()
                                && let Some(view) = all.get_mut(&worker_id)
                            {
                                view.ports.remove(id.as_str());
                                let run = view.browser_runs.entry(id.to_string()).or_default();
                                run.requested += 1;
                                run.active = false;
                                run.scanner = None;
                            }
                            prepared.pop().ok_or(false).and_then(|launch| {
                                session.start_prepared(&id, launch).map_err(|_| false)
                            })
                        } else {
                            // A concurrent exit must not turn an active Start into an unfenced launch.
                            Err(false)
                        };
                        update_projection(&session, &views, &worker_id, &instances);
                        let _ = reply.send(result);
                    }
                    WorkerCommand::RestartInstance(id, reply) => {
                        let selections = launch_profiles
                            .lock()
                            .map(|profiles| {
                                profiles
                                    .iter()
                                    .filter(|((project, _), _)| {
                                        project == shared_project_id.as_str()
                                    })
                                    .map(|((_, instance), profile)| {
                                        (instance.clone(), profile.clone())
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let mut prepared = match prepare_launches(
                            &shared_store,
                            &shared_project_id,
                            std::slice::from_ref(&id),
                            &project_root,
                            &selections,
                        ) {
                            Ok(prepared) => prepared,
                            Err(locked) => {
                                let _ = reply.send(Err(locked));
                                continue;
                            }
                        };
                        if stop_for_restart(&mut session, &id, &mut shares, &mut pending_shares)
                            .is_err()
                        {
                            update_projection(&session, &views, &worker_id, &instances);
                            let _ = reply.send(Err(false));
                            continue;
                        }
                        if let Ok(mut all) = views.lock()
                            && let Some(view) = all.get_mut(&worker_id)
                        {
                            view.ports.remove(id.as_str());
                            view.exits.remove(id.as_str());
                            let run = view.browser_runs.entry(id.to_string()).or_default();
                            run.requested += 1;
                            run.active = false;
                            run.scanner = None;
                        }
                        let result = prepared.pop().ok_or(false).and_then(|launch| {
                            session.start_prepared(&id, launch).map_err(|_| false)
                        });
                        update_projection(&session, &views, &worker_id, &instances);
                        let _ = reply.send(result);
                    }
                    WorkerCommand::StopInstance(id, reply) => {
                        if let Ok(mut all) = views.lock()
                            && let Some(run) = all
                                .get_mut(&worker_id)
                                .and_then(|view| view.browser_runs.get_mut(id.as_str()))
                        {
                            run.active = false;
                            run.scanner = None;
                        }
                        let _ = block_share(&id, &mut shares, &mut pending_shares);
                        let result = session.stop(&id).map_err(|_| ());
                        update_projection(&session, &views, &worker_id, &instances);
                        if result.is_ok()
                            && let Some(launch) = pending_shares.get_mut(&id)
                        {
                            launch.reply_after_instance_stop_cleanup(reply);
                        } else {
                            let _ = reply.send(result);
                        }
                    }
                    WorkerCommand::UpdateSettings(id, reply) => {
                        let active = session.status(&id).is_some_and(|status| {
                            matches!(
                                status.state(),
                                InstanceState::Running | InstanceState::Starting
                            )
                        });
                        let outcome = if !active {
                            InstanceSettingsSaveResult::SavedOnly
                        } else {
                            let selections = launch_profiles
                                .lock()
                                .map(|profiles| {
                                    profiles
                                        .iter()
                                        .filter(|((project, _), _)| {
                                            project == shared_project_id.as_str()
                                        })
                                        .map(|((_, instance), profile)| {
                                            (instance.clone(), profile.clone())
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            match prepare_launches(&shared_store, &shared_project_id, std::slice::from_ref(&id), &project_root, &selections)
                                .and_then(|mut prepared| prepared.pop().ok_or(false)) {
                                Err(locked) => InstanceSettingsSaveResult::SavedButRuntimeError {
                                    stage: "preflight".into(),
                                    message: if locked {
                                        "Saved settings; unlock saved overrides before restart."
                                    } else {
                                        "Saved settings, but the replacement run could not be prepared."
                                    }.into(),
                                },
                                Ok(launch) => {
                                     if stop_for_restart(&mut session, &id, &mut shares, &mut pending_shares).is_err() {
                                        InstanceSettingsSaveResult::SavedButRuntimeError {
                                            stage: "stop".into(),
                                            message: "Saved settings, but the existing run could not be stopped.".into(),
                                        }
                                    } else {
                                        if let Ok(mut all) = views.lock()
                                            && let Some(view) = all.get_mut(&worker_id)
                                        {
                                            let run = view.browser_runs.entry(id.to_string()).or_default();
                                            run.requested += 1;
                                            run.active = false;
                                            run.scanner = None;
                                        }
                                        if session.start_prepared(&id, launch).is_err() {
                                            InstanceSettingsSaveResult::SavedButRuntimeError {
                                                stage: "start".into(),
                                                message: "Saved settings, but the replacement run could not start.".into(),
                                            }
                                        } else {
                                            InstanceSettingsSaveResult::Restarted
                                        }
                                    }
                                }
                            }
                        };
                        update_projection(&session, &views, &worker_id, &instances);
                        let _ = reply.send(outcome);
                    }
                    WorkerCommand::Stop(reply) => {
                        if let Ok(mut all) = views.lock()
                            && let Some(view) = all.get_mut(&worker_id)
                        {
                            for run in view.browser_runs.values_mut() {
                                run.active = false;
                                run.scanner = None;
                                run.share_blocked_run = Some(run.requested);
                                run.share = None;
                            }
                        }
                        cancel_pending(&mut pending_shares);
                        publish_invalidation(&invalidations);
                        shares.clear();
                        let result = session.stop_all().map_err(|_| ());
                        update_projection(&session, &views, &worker_id, &instances);
                        if result.is_ok() {
                            reap_pending(&mut pending_shares);
                        }
                        let _ = reply.send(result);
                    }
                    WorkerCommand::Shutdown(reply) => {
                        shares.clear();
                        cancel_pending(&mut pending_shares);
                        reap_pending(&mut pending_shares);
                        let result = session.stop_all().map_err(|_| ());
                        update_projection(&session, &views, &worker_id, &instances);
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
                    WorkerCommand::InstanceActive(id, reply) => {
                        let active = session.status(&id).is_some_and(|status| {
                            matches!(
                                status.state(),
                                InstanceState::Starting | InstanceState::Running
                            )
                        });
                        let _ = reply.send(active);
                    }
                }
                refresh_shares(&session, &mut shares, &mut pending_shares);
            }
            drop(shares);
            cancel_pending(&mut pending_shares);
            reap_pending(&mut pending_shares);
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
                browser_runs: BTreeMap::new(),
                running_since: None,
            });
        for id in instances {
            if let Some(status) = session.status(id) {
                view.states.insert(id.to_string(), status.state());
                if status.state() != InstanceState::Running {
                    view.metrics.remove(id.as_str());
                    view.ports.remove(id.as_str());
                    if status.state() != InstanceState::Starting
                        && let Some(run) = view.browser_runs.get_mut(id.as_str())
                    {
                        run.active = false;
                        run.scanner = None;
                    }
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
