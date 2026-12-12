use crate::model::{DetectedStack, Instance, InstanceId, Project, ProjectId};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::{Zeroize, Zeroizing};

#[doc(hidden)]
pub use zeroize::Zeroizing as EnvironmentPlaintext;

const MAX_PROJECTS: usize = 10_000;
const MAX_ENVIRONMENT_ENTRIES: usize = 10_000;
const MAX_STORE_BYTES: usize = 64 * 1024 * 1024;
const MAX_CIPHER_HEX_BYTES: usize = 32 * 1024 * 1024;
const CIPHER_TAG_BYTES: usize = 16;

pub struct ProjectSummary {
    pub project: Project,
    pub has_saved_overrides: BTreeMap<InstanceId, bool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnvironmentProfileEditor {
    pub keys: Vec<String>,
    pub working_dir: PathBuf,
    pub revision: String,
}

pub enum EnvironmentChange {
    Set { key: String, value: String },
    Remove { key: String },
}

impl Drop for EnvironmentChange {
    fn drop(&mut self) {
        match self {
            Self::Set { key, value } => {
                key.zeroize();
                value.zeroize();
            }
            Self::Remove { key } => key.zeroize(),
        }
    }
}

pub struct ProjectStore {
    path: PathBuf,
    key: [u8; 32],
    salt: [u8; 16],
    initialized: bool,
    unlocked: bool,
}

fn environment_aad(project: &ProjectId, instance: &InstanceId) -> Vec<u8> {
    let mut aad = b"StackPad\0environment\0v1\0".to_vec();
    for part in [project.as_str().as_bytes(), instance.as_str().as_bytes()] {
        aad.extend_from_slice(&(part.len() as u64).to_be_bytes());
        aad.extend_from_slice(part);
    }
    aad
}

fn profile_aad(project: &ProjectId, folder: &str, profile: &str) -> Vec<u8> {
    let mut aad = b"StackPad\0environment-profile\0v1\0".to_vec();
    for part in [project.as_str(), folder, profile] {
        aad.extend_from_slice(&(part.len() as u64).to_be_bytes());
        aad.extend_from_slice(part.as_bytes());
    }
    aad
}

fn encrypt_profile(
    key: &[u8; 32],
    project: &ProjectId,
    folder: &str,
    profile: &str,
    values: &Value,
    empty: bool,
) -> Result<Value, StoreError> {
    // A fixed slice bounds JSON output without reallocating and keeps partial writes wipeable.
    let mut plain = Zeroizing::new(vec![0; MAX_CIPHER_HEX_BYTES / 2 - CIPHER_TAG_BYTES]);
    let mut writer = Cursor::new(plain.as_mut_slice());
    serde_json::to_writer(&mut writer, values).map_err(|_| StoreError::InvalidProject)?;
    let len = writer.position() as usize;
    let mut record = encrypt(key, &plain[..len], &profile_aad(project, folder, profile))?;
    record["empty"] = Value::Bool(empty);
    Ok(record)
}

fn profile_revision(record: &Value) -> Result<String, StoreError> {
    let corrupt = || StoreError::CorruptFile { backup: None };
    let nonce = record["nonce"].as_str().ok_or_else(corrupt)?;
    let ciphertext = record["ciphertext"].as_str().ok_or_else(corrupt)?;
    let tag_start = ciphertext
        .len()
        .checked_sub(CIPHER_TAG_BYTES * 2)
        .ok_or_else(corrupt)?;
    let tag = ciphertext.get(tag_start..).ok_or_else(corrupt)?;
    let empty = match record["empty"].as_bool() {
        Some(true) => "true",
        Some(false) => "false",
        None => "missing",
    };
    // After decoding authenticates the record, the nonce and tag identify its ciphertext.
    Ok(format!("{nonce}:{tag}:{empty}"))
}

fn valid_selected_profile(name: &str) -> bool {
    name.eq_ignore_ascii_case("Default") || valid_profile_name(name)
}

fn profile_folder(path: &Path) -> String {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if normalized.file_name().is_some() => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    if normalized.as_os_str().is_empty() {
        normalized.push(".");
    }
    let mut value = normalized.to_string_lossy().replace('/', "\\");
    #[cfg(windows)]
    {
        value = value.to_lowercase();
    }
    value
}

fn valid_profile_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.trim() == name
        && !name.eq_ignore_ascii_case("Default")
        && name.len() <= 128
        && !name.contains('\0')
}

fn valid_environment_key(key: &str) -> bool {
    !key.is_empty() && !key.contains(['=', '\0'])
}

fn same_environment_key(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::CompareStringOrdinal;
        if a.is_ascii() && b.is_ascii() {
            return a.eq_ignore_ascii_case(b);
        }
        let a: Vec<u16> = a.encode_utf16().collect();
        let b: Vec<u16> = b.encode_utf16().collect();
        let (Ok(a_len), Ok(b_len)) = (i32::try_from(a.len()), i32::try_from(b.len())) else {
            return false;
        };
        // SAFETY: buffers remain alive for this call and lengths match their UTF-16 contents.
        unsafe { CompareStringOrdinal(a.as_ptr(), a_len, b.as_ptr(), b_len, 1) == 2 }
    }
    #[cfg(not(windows))]
    {
        a.eq_ignore_ascii_case(b)
    }
}

fn validate_profile_values(values: &Value) -> Result<(), StoreError> {
    let object = values
        .as_object()
        .ok_or(StoreError::CorruptFile { backup: None })?;
    if object.len() > MAX_ENVIRONMENT_ENTRIES {
        return Err(StoreError::CorruptFile { backup: None });
    }
    let mut keys: Vec<&str> = Vec::with_capacity(object.len());
    for (key, value) in object {
        if !valid_environment_key(key)
            || !value.is_string()
            || keys.iter().any(|old| same_environment_key(old, key))
        {
            return Err(StoreError::CorruptFile { backup: None });
        }
        keys.push(key.as_str());
    }
    Ok(())
}

fn apply_environment_changes<'a>(
    values: &mut Value,
    changes: impl Iterator<Item = &'a EnvironmentChange> + Clone,
) -> Result<bool, StoreError> {
    let mut seen: Vec<&str> = Vec::new();
    for change in changes.clone() {
        let key = match change {
            EnvironmentChange::Set { key, value } => {
                if value.contains('\0') {
                    return Err(StoreError::InvalidProject);
                }
                key
            }
            EnvironmentChange::Remove { key } => key,
        };
        if !valid_environment_key(key) || seen.iter().any(|old| same_environment_key(old, key)) {
            return Err(StoreError::InvalidProject);
        }
        seen.push(key);
    }
    let map = values
        .as_object_mut()
        .ok_or(StoreError::CorruptFile { backup: None })?;
    let mut changed = false;
    for change in changes {
        match change {
            EnvironmentChange::Set { key, value } => {
                let collisions: Vec<_> = map
                    .keys()
                    .filter(|old| same_environment_key(old, key))
                    .cloned()
                    .collect();
                if collisions.len() > 1 {
                    return Err(StoreError::InvalidProject);
                }
                let old = collisions.first().cloned();
                if let Some(old) = old {
                    changed |= old != *key || map.get(&old).and_then(Value::as_str) != Some(value);
                    if let Some(mut prior) = map.remove(&old) {
                        wipe_json_value(&mut prior);
                    }
                } else {
                    changed = true;
                }
                map.insert(key.clone(), Value::String(value.clone()));
            }
            EnvironmentChange::Remove { key } => {
                let collisions: Vec<_> = map
                    .keys()
                    .filter(|old| same_environment_key(old, key))
                    .cloned()
                    .collect();
                if collisions.len() > 1 {
                    return Err(StoreError::InvalidProject);
                }
                if let Some(old) = collisions.first() {
                    changed = true;
                    if let Some(mut prior) = map.remove(old) {
                        wipe_json_value(&mut prior);
                    }
                }
            }
        }
    }
    if map.len() > MAX_ENVIRONMENT_ENTRIES {
        return Err(StoreError::InvalidProject);
    }
    Ok(changed)
}

fn wipe_json_value(value: &mut Value) {
    match value {
        Value::String(value) => value.zeroize(),
        Value::Array(values) => values.iter_mut().for_each(wipe_json_value),
        Value::Object(values) => {
            for (mut key, mut value) in std::mem::take(values) {
                key.zeroize();
                wipe_json_value(&mut value);
            }
        }
        _ => {}
    }
}
#[derive(Debug)]
pub enum StoreError {
    Io(std::io::Error),
    VaultLocked,
    NotFound,
    AlreadyExists,
    InvalidProject,
    CorruptFile { backup: Option<PathBuf> },
    UnsupportedVersion { backup: PathBuf },
    VaultAuthenticationFailed,
    CryptoFailure,
}
basic_display!(StoreError, "project store operation failed");
io_source!(StoreError, Self::Io(e) => e);

#[derive(Debug, PartialEq, Eq)]
pub enum EnvironmentProfileDeletion {
    Deleted,
    InUse,
    Stale,
}

fn utf8(path: &std::path::Path) -> Result<String, StoreError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or(StoreError::InvalidProject)
}

fn decode_hex(value: &str) -> Result<Vec<u8>, StoreError> {
    if !value.len().is_multiple_of(2) {
        return Err(StoreError::CorruptFile { backup: None });
    }
    value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let digit = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                _ => None,
            };
            Ok(
                (digit(pair[0]).ok_or(StoreError::CorruptFile { backup: None })? << 4)
                    | digit(pair[1]).ok_or(StoreError::CorruptFile { backup: None })?,
            )
        })
        .collect()
}

fn decrypt(key: &[u8; 32], nonce: &[u8], ciphertext: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    let nonce: &[u8; 24] = nonce.try_into().ok()?;
    XChaCha20Poly1305::new(key.into())
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .ok()
}

fn encrypt(key: &[u8; 32], plain: &[u8], aad: &[u8]) -> Result<Value, StoreError> {
    let mut nonce = Zeroizing::new([0u8; 24]);
    getrandom::fill(&mut *nonce).map_err(|_| StoreError::CryptoFailure)?;
    let cipher = XChaCha20Poly1305::new(key.into())
        .encrypt(XNonce::from_slice(&*nonce), Payload { msg: plain, aad })
        .map_err(|_| StoreError::CryptoFailure)?;
    Ok(json!({"nonce":hex(&*nonce),"ciphertext":hex(&cipher)}))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 15) as usize] as char);
    }
    out
}

fn backup_with(
    path: &Path,
    mut copy: impl FnMut(&mut fs::File) -> std::io::Result<()>,
) -> Result<PathBuf, StoreError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let name = path.file_name().ok_or_else(|| {
        StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "store path",
        ))
    })?;
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    for _ in 0..1000 {
        let n = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let target = parent.join(format!(
            "{}.corrupt-{}-{n}.bak",
            name.to_string_lossy(),
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(mut file) => {
                if let Err(e) = copy(&mut file).and_then(|_| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&target);
                    return Err(StoreError::Io(e));
                }
                return Ok(target);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(StoreError::Io(e)),
        }
    }
    Err(StoreError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "backup",
    )))
}

fn backup(path: &Path, original: &[u8]) -> Result<PathBuf, StoreError> {
    backup_with(path, |file| file.write_all(original))
}

impl Drop for ProjectStore {
    fn drop(&mut self) {
        self.lock();
    }
}

struct WipeValue(Value);

impl Drop for WipeValue {
    fn drop(&mut self) {
        fn wipe(value: &mut Value) {
            match value {
                Value::String(value) => value.zeroize(),
                Value::Array(values) => values.iter_mut().for_each(wipe),
                Value::Object(values) => {
                    for (mut key, mut value) in std::mem::take(values) {
                        key.zeroize();
                        wipe(&mut value);
                    }
                }
                _ => {}
            }
        }
        wipe(&mut self.0);
    }
}

struct WipeProjects(Vec<Project>);

impl WipeProjects {
    fn take(&mut self) -> Vec<Project> {
        std::mem::take(&mut self.0)
    }
}

impl Drop for WipeProjects {
    fn drop(&mut self) {
        for project in &mut self.0 {
            for instance in &mut project.instances {
                for (mut key, mut value) in std::mem::take(&mut instance.environment) {
                    key.zeroize();
                    value.zeroize();
                }
            }
        }
    }
}

fn instance_json(i: &Instance) -> Result<Value, StoreError> {
    Ok(json!({
        "id": i.id.as_str(), "name": i.name, "workingDir": utf8(&i.working_dir)?,
        "stack": match i.stack { DetectedStack::Unknown => 0, DetectedStack::Node => 1, DetectedStack::Vite => 2, DetectedStack::Expo => 3, DetectedStack::Cargo => 4 }, "executable": utf8(&i.command.executable)?,
        "args": i.command.args, "flags": i.flags, "manualUrl": i.manual_url,
    }))
}

fn last_run_seconds(time: SystemTime) -> Result<i64, StoreError> {
    let seconds = match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_secs()).ok(),
        Err(error) => {
            let duration = error.duration();
            i64::try_from(duration.as_secs())
                .ok()
                .and_then(|seconds| seconds.checked_neg())
                .and_then(|seconds| seconds.checked_sub(i64::from(duration.subsec_nanos() != 0)))
        }
    };
    seconds.ok_or(StoreError::InvalidProject)
}

fn project_json(project: &Project) -> Result<Value, StoreError> {
    let last_run = project.last_run.map(last_run_seconds).transpose()?;
    Ok(json!({
        "id": project.id.as_str(),
        "name": project.name,
        "root": utf8(&project.root)?,
        "lastRun": last_run,
        "instances": project.instances.iter().map(instance_json).collect::<Result<Vec<_>, StoreError>>()?
    }))
}

fn read_project(value: &Value) -> Result<Project, StoreError> {
    let read = || -> Result<Project, ()> {
        let s = |v: &Value, key| {
            v.get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or(())
        };
        let id = ProjectId::new(s(value, "id")?).map_err(|_| ())?;
        let last_run = match value.get("lastRun").ok_or(())? {
            Value::Null => None,
            v => {
                let secs = v.as_i64().ok_or(())?;
                let t = if secs >= 0 {
                    UNIX_EPOCH.checked_add(Duration::from_secs(secs as u64))
                } else {
                    UNIX_EPOCH.checked_sub(Duration::from_secs(secs.unsigned_abs()))
                }
                .ok_or(())?;
                Some(t)
            }
        };
        let mut instances = Vec::new();
        for v in value.get("instances").and_then(Value::as_array).ok_or(())? {
            let stack = match v.get("stack").and_then(Value::as_i64).ok_or(())? {
                0 => DetectedStack::Unknown,
                1 => DetectedStack::Node,
                2 => DetectedStack::Vite,
                3 => DetectedStack::Expo,
                4 => DetectedStack::Cargo,
                _ => return Err(()),
            };
            let args = v
                .get("args")
                .and_then(Value::as_array)
                .ok_or(())?
                .iter()
                .map(|x| x.as_str().map(str::to_owned).ok_or(()))
                .collect::<Result<_, _>>()?;
            let flags = v
                .get("flags")
                .and_then(Value::as_array)
                .ok_or(())?
                .iter()
                .map(|x| x.as_str().map(str::to_owned).ok_or(()))
                .collect::<Result<_, _>>()?;
            instances.push(Instance {
                id: InstanceId::new(s(v, "id")?).map_err(|_| ())?,
                name: s(v, "name")?,
                working_dir: PathBuf::from(s(v, "workingDir")?),
                stack,
                command: crate::model::Command {
                    executable: PathBuf::from(s(v, "executable")?),
                    args,
                },
                flags,
                environment: BTreeMap::new(),
                manual_url: match v.get("manualUrl").ok_or(())? {
                    Value::Null => None,
                    x => Some(x.as_str().ok_or(())?.into()),
                },
            });
        }
        Ok(Project {
            id,
            name: s(value, "name")?,
            root: PathBuf::from(s(value, "root")?),
            instances,
            last_run,
        })
    };
    read().map_err(|_| StoreError::CorruptFile { backup: None })
}

fn load(path: &PathBuf) -> Result<Value, StoreError> {
    let mut file = match OpenOptions::new().read(true).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(json!({"schemaVersion":1,"vault":null,"projects":[]}));
        }
        Err(e) => return Err(StoreError::Io(e)),
    };
    let mut data = Vec::new();
    (&mut file)
        .take(MAX_STORE_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(StoreError::Io)?;
    if data.len() > MAX_STORE_BYTES {
        file.seek(SeekFrom::Start(0)).map_err(StoreError::Io)?;
        let target = backup_with(path, |out| {
            std::io::copy(&mut (&mut file).take(u64::MAX), out).map(|_| ())
        })?;
        return Err(StoreError::CorruptFile {
            backup: Some(target),
        });
    }
    let value: Value = match serde_json::from_slice(&data) {
        Ok(value) => value,
        Err(_) => {
            return Err(StoreError::CorruptFile {
                backup: Some(backup(path, &data)?),
            });
        }
    };
    if value
        .get("schemaVersion")
        .and_then(Value::as_i64)
        .is_some_and(|v| v != 1)
    {
        return Err(StoreError::UnsupportedVersion {
            backup: backup(path, &data)?,
        });
    }
    let validation = (|| -> Result<(), StoreError> {
        if value.get("schemaVersion").and_then(Value::as_u64) != Some(1)
            || value.get("projects").and_then(Value::as_array).is_none()
            || value.get("vault").is_none()
        {
            return Err(StoreError::CorruptFile { backup: None });
        }
        let projects = value["projects"]
            .as_array()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        if projects.len() > MAX_PROJECTS || data.len() > MAX_STORE_BYTES {
            return Err(StoreError::CorruptFile { backup: None });
        }
        let vault = &value["vault"];
        if !vault.is_null() {
            let verifier = vault
                .get("verifier")
                .ok_or(StoreError::CorruptFile { backup: None })?;
            let nonce = verifier
                .get("nonce")
                .and_then(Value::as_str)
                .ok_or(StoreError::CorruptFile { backup: None })?;
            let ciphertext = verifier
                .get("ciphertext")
                .and_then(Value::as_str)
                .ok_or(StoreError::CorruptFile { backup: None })?;
            let salt = vault
                .get("salt")
                .and_then(Value::as_str)
                .ok_or(StoreError::CorruptFile { backup: None })?;
            if vault.get("algorithm").and_then(Value::as_str) != Some("argon2id13")
                || vault.get("opslimit").and_then(Value::as_u64) != Some(2)
                || vault.get("memlimit").and_then(Value::as_u64) != Some(67_108_864)
                || salt.len() != 32
                || !salt
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                || nonce.len() != 48
                || !nonce
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                || ciphertext.len() < 64
                || ciphertext.len() > MAX_CIPHER_HEX_BYTES
                || ciphertext.len() % 2 != 0
                || !ciphertext
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return Err(StoreError::CorruptFile { backup: None });
            }
        }
        let mut has_environment_records = false;
        let mut project_ids = std::collections::BTreeSet::new();
        for record in projects {
            if !record.is_object() {
                return Err(StoreError::CorruptFile { backup: None });
            }
            let p = read_project(
                record
                    .get("metadata")
                    .ok_or(StoreError::CorruptFile { backup: None })?,
            )?;
            if !project_ids.insert(p.id.as_str().to_owned()) {
                return Err(StoreError::CorruptFile { backup: None });
            }
            let mut instance_ids = std::collections::BTreeSet::new();
            if p.instances
                .iter()
                .any(|i| !instance_ids.insert(i.id.as_str().to_owned()))
            {
                return Err(StoreError::CorruptFile { backup: None });
            }
            let envs = record
                .get("environments")
                .and_then(Value::as_object)
                .ok_or(StoreError::CorruptFile { backup: None })?;
            if envs
                .keys()
                .any(|id| !p.instances.iter().any(|i| i.id.as_str() == id))
            {
                return Err(StoreError::CorruptFile { backup: None });
            }
            for record in envs.values() {
                has_environment_records = true;
                if !record.is_object() || record.as_object().is_none_or(|fields| fields.len() != 2)
                {
                    return Err(StoreError::CorruptFile { backup: None });
                }
                let nonce = record
                    .get("nonce")
                    .and_then(Value::as_str)
                    .ok_or(StoreError::CorruptFile { backup: None })?;
                let cipher = record
                    .get("ciphertext")
                    .and_then(Value::as_str)
                    .ok_or(StoreError::CorruptFile { backup: None })?;
                if nonce.len() != 48
                    || !nonce
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    || cipher.len() < 64
                    || cipher.len() > MAX_CIPHER_HEX_BYTES
                    || cipher.len() % 2 != 0
                    || !cipher
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                {
                    return Err(StoreError::CorruptFile { backup: None });
                }
            }
            if let Some(profiles) = record.get("environment_profiles") {
                let profiles = profiles
                    .as_object()
                    .ok_or(StoreError::CorruptFile { backup: None })?;
                for (folder, named) in profiles {
                    if folder.is_empty() {
                        return Err(StoreError::CorruptFile { backup: None });
                    }
                    let named = named
                        .as_object()
                        .ok_or(StoreError::CorruptFile { backup: None })?;
                    if named.len() > 1_000 {
                        return Err(StoreError::CorruptFile { backup: None });
                    }
                    let mut profile_names: Vec<&str> = Vec::new();
                    for (name, cipher) in named {
                        if (!name.eq_ignore_ascii_case("Default") && !valid_profile_name(name))
                            || profile_names
                                .iter()
                                .any(|old| old.eq_ignore_ascii_case(name))
                        {
                            return Err(StoreError::CorruptFile { backup: None });
                        }
                        profile_names.push(name);
                        if !cipher.is_object()
                            || cipher.as_object().is_none_or(|fields| {
                                (fields.len() != 2 && fields.len() != 3)
                                    || fields.get("empty").is_some_and(|empty| !empty.is_boolean())
                            })
                        {
                            return Err(StoreError::CorruptFile { backup: None });
                        }
                        let nonce = cipher["nonce"]
                            .as_str()
                            .ok_or(StoreError::CorruptFile { backup: None })?;
                        let ciphertext = cipher["ciphertext"]
                            .as_str()
                            .ok_or(StoreError::CorruptFile { backup: None })?;
                        if nonce.len() != 48
                            || !nonce
                                .bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                            || ciphertext.len() < 32
                            || ciphertext.len() > MAX_CIPHER_HEX_BYTES
                            || ciphertext.len() % 2 != 0
                            || !ciphertext
                                .bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                        {
                            return Err(StoreError::CorruptFile { backup: None });
                        }
                    }
                    has_environment_records |= !named.is_empty();
                }
            }
            if let Some(selections) = record.get("environment_profile_selections") {
                let selections = selections
                    .as_object()
                    .ok_or(StoreError::CorruptFile { backup: None })?;
                for (id, selection) in selections {
                    if !p.instances.iter().any(|item| item.id.as_str() == id)
                        || !selection.is_object()
                        || selection.as_object().is_none_or(|fields| fields.len() != 2)
                        || selection["folder"].as_str().is_none_or(str::is_empty)
                        || selection["profile"]
                            .as_str()
                            .is_none_or(|name| !valid_selected_profile(name))
                    {
                        return Err(StoreError::CorruptFile { backup: None });
                    }
                }
            }
        }
        if has_environment_records && vault.is_null() {
            return Err(StoreError::CorruptFile { backup: None });
        }
        Ok(())
    })();
    match validation {
        Ok(()) => Ok(value),
        Err(StoreError::CorruptFile { .. }) => Err(StoreError::CorruptFile {
            backup: Some(backup(path, &data)?),
        }),
        Err(error) => Err(error),
    }
}

struct StoreWrite {
    path: PathBuf,
    parent: PathBuf,
    _lock: File,
}

impl StoreWrite {
    fn lock(path: &Path) -> Result<Self, StoreError> {
        // Resolve an existing Windows filename, including its 8.3 alias, once for
        // the lock, read and replacement. A missing store still uses its input path.
        #[cfg(windows)]
        let path = if path.file_name().is_some() {
            match path.canonicalize() {
                Ok(path) => path,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => path.to_path_buf(),
                Err(error) => return Err(StoreError::Io(error)),
            }
        } else {
            path.to_path_buf()
        };
        #[cfg(not(windows))]
        let path = path.to_path_buf();

        let mut lock_name = path
            .file_name()
            .ok_or_else(|| {
                StoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "store path has no file name",
                ))
            })?
            .to_os_string();
        lock_name.push(".lock");
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        fs::create_dir_all(&parent).map_err(StoreError::Io)?;
        // Keep the sidecar in place so every writer locks the same file across renames.
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(parent.join(lock_name))
            .map_err(StoreError::Io)?;
        lock.lock().map_err(StoreError::Io)?;
        Ok(Self {
            path,
            parent,
            _lock: lock,
        })
    }

    fn load(&self) -> Result<Value, StoreError> {
        load(&self.path)
    }
}

fn save(write: &StoreWrite, value: &Value) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec(value).map_err(|_| StoreError::CorruptFile { backup: None })?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err(StoreError::InvalidProject);
    }
    let StoreWrite { path, parent, .. } = write;
    for n in 0..100 {
        let temp = parent.join(format!(".stackpad-{}-{n}.tmp", std::process::id()));
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(StoreError::Io(e)),
        };
        let result = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        if let Err(e) = result {
            let _ = fs::remove_file(&temp);
            return Err(StoreError::Io(e));
        }
        if let Err(e) = fs::rename(&temp, path) {
            let _ = fs::remove_file(&temp);
            return Err(StoreError::Io(e));
        }
        return Ok(());
    }
    Err(StoreError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "temporary file",
    )))
}

fn validate_project(project: &Project) -> Result<(), StoreError> {
    if project.id.as_str().is_empty() || project.instances.iter().any(|i| i.id.as_str().is_empty())
    {
        return Err(StoreError::InvalidProject);
    }
    let mut ids = std::collections::BTreeSet::new();
    if project.instances.iter().any(|i| !ids.insert(i.id.as_str())) {
        return Err(StoreError::InvalidProject);
    }
    Ok(())
}

fn ensure_project_capacity(count: usize) -> Result<(), StoreError> {
    if count >= MAX_PROJECTS {
        Err(StoreError::InvalidProject)
    } else {
        Ok(())
    }
}

fn clear_changed_profile_selections(record: &mut Value, old: &Project, new: &Project) {
    for previous in &old.instances {
        let current = new.instances.iter().find(|item| item.id == previous.id);
        clear_changed_profile_selection(record, previous, current);
    }
}

fn clear_changed_profile_selection(
    record: &mut Value,
    previous: &Instance,
    current: Option<&Instance>,
) {
    if let Some(selections) = record
        .get_mut("environment_profile_selections")
        .and_then(Value::as_object_mut)
        && current.is_none_or(|item| {
            profile_folder(&item.working_dir) != profile_folder(&previous.working_dir)
        })
    {
        selections.remove(previous.id.as_str());
    }
}

fn verify_metadata_state(store: &ProjectStore, data: &Value) -> Result<(), StoreError> {
    if store.unlocked && store.initialized {
        verify_write_state(store, data)?;
    }
    Ok(())
}

fn verify_write_state(store: &ProjectStore, data: &Value) -> Result<(), StoreError> {
    if !store.unlocked {
        return Err(StoreError::VaultLocked);
    }
    let vault = &data["vault"];
    if store.initialized {
        if vault.is_null() {
            return Err(StoreError::VaultAuthenticationFailed);
        }
        let salt = decode_hex(
            vault["salt"]
                .as_str()
                .ok_or(StoreError::CorruptFile { backup: None })?,
        )?;
        if salt.as_slice() != store.salt {
            return Err(StoreError::VaultAuthenticationFailed);
        }
        let nonce = decode_hex(
            vault["verifier"]["nonce"]
                .as_str()
                .ok_or(StoreError::CorruptFile { backup: None })?,
        )?;
        let cipher = decode_hex(
            vault["verifier"]["ciphertext"]
                .as_str()
                .ok_or(StoreError::CorruptFile { backup: None })?,
        )?;
        let proof = Zeroizing::new(
            decrypt(&store.key, &nonce, &cipher, b"StackPad verifier v1")
                .ok_or(StoreError::VaultAuthenticationFailed)?,
        );
        if proof.as_slice() != b"StackPad vault verifier v1" {
            return Err(StoreError::VaultAuthenticationFailed);
        }
    } else if !vault.is_null() {
        return Err(StoreError::VaultAuthenticationFailed);
    }
    Ok(())
}

impl ProjectStore {
    pub fn open(path: PathBuf) -> Self {
        #[cfg(windows)]
        let path = {
            use std::os::windows::ffi::{OsStrExt, OsStringExt};
            use std::path::Component;

            let verbatim = matches!(path.components().next(), Some(Component::Prefix(prefix)) if prefix.kind().is_verbatim());
            // Ordinary Windows paths alias trailing dots and spaces in a file name.
            // Normalize before deriving the sidecar name or passing the path to rename.
            match path.file_name().filter(|_| !verbatim) {
                Some(name) => {
                    let wide: Vec<_> = name.encode_wide().collect();
                    let end = wide
                        .iter()
                        .rposition(|&unit| unit != u16::from(b'.') && unit != u16::from(b' '));
                    if let Some(end) = end.filter(|&end| end + 1 < wide.len()) {
                        path.with_file_name(std::ffi::OsString::from_wide(&wide[..=end]))
                    } else {
                        path
                    }
                }
                None => path,
            }
        };
        Self {
            path,
            key: [0; 32],
            salt: [0; 16],
            initialized: false,
            unlocked: false,
        }
    }
    pub fn is_unlocked(&self) -> bool {
        self.unlocked
    }
    pub fn vault_configured(&self) -> Result<bool, StoreError> {
        Ok(!load(&self.path)?["vault"].is_null())
    }
    pub fn initialize_vault(&mut self) -> Result<(), StoreError> {
        if self.initialized {
            return verify_write_state(self, &load(&self.path)?);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_write_state(self, &data)?;
        self.commit_vault(&mut data)?;
        save(&write, &data)?;
        self.initialized = true;
        Ok(())
    }
    fn environment_record<'a>(
        data: &'a Value,
        project: &ProjectId,
        instance: &InstanceId,
    ) -> Result<(&'a Value, &'a Value), StoreError> {
        let record = data["projects"]
            .as_array()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter()
            .find(|r| r["metadata"]["id"] == project.as_str())
            .ok_or(StoreError::NotFound)?;
        if !record["metadata"]["instances"]
            .as_array()
            .is_some_and(|xs| xs.iter().any(|x| x["id"] == instance.as_str()))
        {
            return Err(StoreError::NotFound);
        }
        Ok((record, &record["environments"][instance.as_str()]))
    }
    fn decode_environment(
        &self,
        project: &ProjectId,
        instance: &InstanceId,
        enc: &Value,
    ) -> Result<WipeValue, StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        if !self.initialized {
            return Err(StoreError::VaultAuthenticationFailed);
        }
        let nonce = decode_hex(
            enc["nonce"]
                .as_str()
                .ok_or(StoreError::CorruptFile { backup: None })?,
        )?;
        let cipher = decode_hex(
            enc["ciphertext"]
                .as_str()
                .ok_or(StoreError::CorruptFile { backup: None })?,
        )?;
        let aad = environment_aad(project, instance);
        let plain = Zeroizing::new(
            decrypt(&self.key, &nonce, &cipher, &aad)
                .ok_or(StoreError::VaultAuthenticationFailed)?,
        );
        let value = WipeValue(
            serde_json::from_slice(&plain).map_err(|_| StoreError::CorruptFile { backup: None })?,
        );
        if !value.0.is_object()
            || value.0.as_object().is_some_and(|o| {
                o.iter()
                    .any(|(k, v)| !valid_environment_key(k) || !v.is_string())
            })
        {
            return Err(StoreError::CorruptFile { backup: None });
        }
        Ok(value)
    }

    fn profile_record<'a>(
        data: &'a Value,
        project: &ProjectId,
        folder: &str,
    ) -> Result<&'a Value, StoreError> {
        let record = data["projects"]
            .as_array()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter()
            .find(|r| r["metadata"]["id"] == project.as_str())
            .ok_or(StoreError::NotFound)?;
        let belongs = record["metadata"]["instances"]
            .as_array()
            .is_some_and(|instances| {
                instances.iter().any(|i| {
                    i["workingDir"]
                        .as_str()
                        .is_some_and(|path| profile_folder(Path::new(path)) == folder)
                })
            });
        if !belongs {
            return Err(StoreError::NotFound);
        }
        Ok(&record["environment_profiles"][folder])
    }

    pub fn environment_profile_selection(
        &self,
        project: &ProjectId,
        instance: &InstanceId,
    ) -> Result<Option<String>, StoreError> {
        let data = load(&self.path)?;
        if self.unlocked {
            verify_write_state(self, &data)?;
        }
        let (record, _) = Self::environment_record(&data, project, instance)?;
        let selection = &record["environment_profile_selections"][instance.as_str()];
        if selection.is_null() {
            return Ok(None);
        }
        let stored_folder = selection["folder"]
            .as_str()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        let name = selection["profile"]
            .as_str()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        let saved = read_project(&record["metadata"])?;
        let current_folder = saved
            .instances
            .iter()
            .find(|item| item.id == *instance)
            .map(|item| profile_folder(&item.working_dir))
            .ok_or(StoreError::NotFound)?;
        if stored_folder != current_folder || !valid_selected_profile(name) {
            return Err(StoreError::InvalidProject);
        }
        Ok(Some(name.to_owned()))
    }

    pub fn set_environment_profile_selection(
        &mut self,
        project: &ProjectId,
        instance: &InstanceId,
        profile: Option<&str>,
    ) -> Result<(), StoreError> {
        if profile.is_some_and(|name| !valid_selected_profile(name)) {
            return Err(StoreError::InvalidProject);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_metadata_state(self, &data)?;
        let (record, _) = Self::environment_record(&data, project, instance)?;
        let saved = read_project(&record["metadata"])?;
        let folder = saved
            .instances
            .iter()
            .find(|item| item.id == *instance)
            .map(|item| profile_folder(&item.working_dir))
            .ok_or(StoreError::NotFound)?;
        if let Some(name) = profile
            && !name.eq_ignore_ascii_case("Default")
            && Self::profile_record(&data, project, &folder)?
                .get(name)
                .is_none()
        {
            return Err(StoreError::NotFound);
        }
        let record = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|record| record["metadata"]["id"] == project.as_str())
            .ok_or(StoreError::NotFound)?;
        if let Some(name) = profile {
            let name = if name.eq_ignore_ascii_case("Default") {
                "Default"
            } else {
                name
            };
            record["environment_profile_selections"][instance.as_str()] =
                json!({"folder":folder,"profile":name});
        } else if let Some(selections) = record
            .get_mut("environment_profile_selections")
            .and_then(Value::as_object_mut)
        {
            selections.remove(instance.as_str());
        }
        save(&write, &data)
    }

    pub fn environment_profile_names(
        &self,
        project: &ProjectId,
        folder: &Path,
    ) -> Result<Vec<String>, StoreError> {
        let folder = profile_folder(folder);
        let data = load(&self.path)?;
        if self.unlocked {
            verify_write_state(self, &data)?;
        }
        let profiles = Self::profile_record(&data, project, &folder)?;
        let mut names = vec!["Default".to_owned()];
        if let Some(profiles) = profiles.as_object() {
            names.extend(
                profiles
                    .keys()
                    .filter(|name| !name.eq_ignore_ascii_case("Default"))
                    .cloned(),
            );
        }
        Ok(names)
    }

    /// Deletes a named profile unless a same-folder instance uses it for launch.
    /// The caller supplies IDs with this profile selected for launch in the session.
    /// Matching stored selections are removed.
    pub fn delete_environment_profile(
        &mut self,
        project: &ProjectId,
        instance: &InstanceId,
        name: &str,
        expected_working_dir: &Path,
        expected_revision: &str,
        launch_selections: &[InstanceId],
    ) -> Result<EnvironmentProfileDeletion, StoreError> {
        if !valid_profile_name(name) {
            return Err(StoreError::InvalidProject);
        }
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_write_state(self, &data)?;
        let record = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|record| record["metadata"]["id"] == project.as_str())
            .ok_or(StoreError::NotFound)?;
        let saved = read_project(&record["metadata"])?;
        let folder = saved
            .instances
            .iter()
            .find(|item| item.id == *instance)
            .map(|item| profile_folder(&item.working_dir))
            .ok_or(StoreError::NotFound)?;
        if folder != profile_folder(expected_working_dir) {
            return Ok(EnvironmentProfileDeletion::Stale);
        }
        let profile = record["environment_profiles"][&folder]
            .get(name)
            .ok_or(StoreError::NotFound)?;
        if profile_revision(profile)? != expected_revision {
            return Ok(EnvironmentProfileDeletion::Stale);
        }
        self.decode_profile(project, &folder, name, profile)?;
        if saved.instances.iter().any(|item| {
            profile_folder(&item.working_dir) == folder && launch_selections.contains(&item.id)
        }) {
            return Ok(EnvironmentProfileDeletion::InUse);
        }
        if let Some(selections) = record
            .get_mut("environment_profile_selections")
            .and_then(Value::as_object_mut)
        {
            selections.retain(|_, selection| {
                selection["folder"] != folder || selection["profile"] != name
            });
        }
        record["environment_profiles"][&folder]
            .as_object_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .remove(name);
        save(&write, &data)?;
        Ok(EnvironmentProfileDeletion::Deleted)
    }

    pub fn create_environment_profile(
        &mut self,
        project: &ProjectId,
        folder: &Path,
        name: &str,
    ) -> Result<(), StoreError> {
        self.create_environment_profile_with_entries(project, folder, name, std::iter::empty())
    }

    pub fn create_environment_profile_with_entries<'a>(
        &mut self,
        project: &ProjectId,
        folder: &Path,
        name: &str,
        entries: impl IntoIterator<Item = &'a EnvironmentChange>,
    ) -> Result<(), StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        if !valid_profile_name(name) {
            return Err(StoreError::InvalidProject);
        }
        let entries: Vec<_> = entries
            .into_iter()
            .take(MAX_ENVIRONMENT_ENTRIES + 1)
            .collect();
        if entries.len() > MAX_ENVIRONMENT_ENTRIES
            || entries
                .iter()
                .any(|entry| matches!(entry, EnvironmentChange::Remove { .. }))
        {
            return Err(StoreError::InvalidProject);
        }
        let mut values = WipeValue(json!({}));
        let has_entries = apply_environment_changes(&mut values.0, entries.iter().copied())?;
        let folder = profile_folder(folder);
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_write_state(self, &data)?;
        let existing = Self::profile_record(&data, project, &folder)?;
        if existing
            .as_object()
            .is_some_and(|p| p.keys().any(|old| old.eq_ignore_ascii_case(name)))
        {
            return Err(StoreError::AlreadyExists);
        }
        let profile = encrypt_profile(&self.key, project, &folder, name, &values.0, !has_entries)?;
        let record = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|r| r["metadata"]["id"] == project.as_str())
            .ok_or(StoreError::NotFound)?;
        record["environment_profiles"][&folder][name] = profile;
        save(&write, &data)
    }

    pub fn migrate_legacy_environment_to_profile(
        &mut self,
        project: &ProjectId,
        instance: &InstanceId,
        folder: &Path,
        name: &str,
    ) -> Result<(), StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        if !valid_profile_name(name) || name.eq_ignore_ascii_case("Default") {
            return Err(StoreError::InvalidProject);
        }
        let folder = profile_folder(folder);
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_write_state(self, &data)?;
        let (_, legacy) = Self::environment_record(&data, project, instance)?;
        if legacy.is_null() {
            return Err(StoreError::NotFound);
        }
        let values = self.decode_environment(project, instance, legacy)?;
        let profiles = Self::profile_record(&data, project, &folder)?;
        if profiles
            .as_object()
            .is_some_and(|profiles| profiles.keys().any(|old| old.eq_ignore_ascii_case(name)))
        {
            return Err(StoreError::AlreadyExists);
        }
        let profile = encrypt_profile(&self.key, project, &folder, name, &values.0, false)?;
        let record = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|record| record["metadata"]["id"] == project.as_str())
            .ok_or(StoreError::NotFound)?;
        record["environment_profiles"][&folder][name] = profile;
        record["environments"]
            .as_object_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .remove(instance.as_str());
        save(&write, &data)?;
        Ok(())
    }

    pub fn environment_profile_editor(
        &self,
        project: &ProjectId,
        instance: &InstanceId,
        name: &str,
    ) -> Result<EnvironmentProfileEditor, StoreError> {
        if !valid_profile_name(name) {
            return Err(StoreError::InvalidProject);
        }
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let data = load(&self.path)?;
        verify_write_state(self, &data)?;
        let (record, _) = Self::environment_record(&data, project, instance)?;
        let working_dir = read_project(&record["metadata"])?
            .instances
            .into_iter()
            .find(|item| item.id == *instance)
            .ok_or(StoreError::NotFound)?
            .working_dir;
        let folder = profile_folder(&working_dir);
        let profile = record["environment_profiles"][&folder]
            .get(name)
            .ok_or(StoreError::NotFound)?;
        let values = self.decode_profile(project, &folder, name, profile)?;
        let keys = values
            .0
            .as_object()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .keys()
            .cloned()
            .collect();
        Ok(EnvironmentProfileEditor {
            keys,
            working_dir,
            revision: profile_revision(profile)?,
        })
    }

    pub fn environment_profile_keys(
        &self,
        project: &ProjectId,
        folder: &Path,
        name: &str,
    ) -> Result<Vec<String>, StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let folder = profile_folder(folder);
        let data = load(&self.path)?;
        if self.unlocked {
            verify_write_state(self, &data)?;
        }
        let enc = Self::profile_record(&data, project, &folder)?;
        let profile = if name.eq_ignore_ascii_case("Default") {
            "Default"
        } else {
            name
        };
        let enc = match enc.get(profile) {
            Some(enc) => enc,
            None if profile == "Default" => return Ok(Vec::new()),
            None => return Err(StoreError::NotFound),
        };
        let values = self.decode_profile(project, &folder, profile, enc)?;
        Ok(values
            .0
            .as_object()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .keys()
            .cloned()
            .collect())
    }

    pub fn environment_migration_sources(
        &self,
        project: &ProjectId,
        instance: &InstanceId,
        folder: &Path,
    ) -> Result<(bool, bool), StoreError> {
        let data = load(&self.path)?;
        if self.unlocked {
            verify_write_state(self, &data)?;
        }
        let (_, legacy) = Self::environment_record(&data, project, instance)?;
        let profiles = Self::profile_record(&data, project, &profile_folder(folder))?;
        let default = profiles.get("Default").or_else(|| {
            profiles.as_object().and_then(|profiles| {
                profiles
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("Default"))
                    .map(|(_, value)| value)
            })
        });
        let has_default = default.is_some_and(|profile| profile["empty"].as_bool() != Some(true));
        Ok((has_default, !legacy.is_null()))
    }

    fn decode_profile(
        &self,
        project: &ProjectId,
        folder: &str,
        name: &str,
        enc: &Value,
    ) -> Result<WipeValue, StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let nonce = decode_hex(
            enc["nonce"]
                .as_str()
                .ok_or(StoreError::CorruptFile { backup: None })?,
        )?;
        let cipher = decode_hex(
            enc["ciphertext"]
                .as_str()
                .ok_or(StoreError::CorruptFile { backup: None })?,
        )?;
        let plain = Zeroizing::new(
            decrypt(
                &self.key,
                &nonce,
                &cipher,
                &profile_aad(project, folder, name),
            )
            .ok_or(StoreError::VaultAuthenticationFailed)?,
        );
        let value = WipeValue(
            serde_json::from_slice(&plain).map_err(|_| StoreError::CorruptFile { backup: None })?,
        );
        validate_profile_values(&value.0)?;
        Ok(value)
    }

    pub fn environment_profile_value(
        &self,
        project: &ProjectId,
        folder: &Path,
        name: &str,
        key: &str,
    ) -> Result<Option<String>, StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let folder = profile_folder(folder);
        let data = load(&self.path)?;
        verify_write_state(self, &data)?;
        let profile = if name.eq_ignore_ascii_case("Default") {
            "Default"
        } else {
            name
        };
        let enc = Self::profile_record(&data, project, &folder)?.get(profile);
        let Some(enc) = enc else {
            if profile == "Default" {
                return Ok(None);
            }
            return Err(StoreError::NotFound);
        };
        let values = self.decode_profile(project, &folder, profile, enc)?;
        let object = values
            .0
            .as_object()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        let mut matches = object
            .iter()
            .filter(|(old, _)| same_environment_key(old, key));
        let value = matches.next().map(|(_, value)| value);
        if matches.next().is_some() {
            return Err(StoreError::InvalidProject);
        }
        Ok(value.and_then(Value::as_str).map(str::to_owned))
    }

    pub fn update_environment_profile(
        &mut self,
        project: &ProjectId,
        folder: &Path,
        name: &str,
        changes: &[EnvironmentChange],
    ) -> Result<(), StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let is_default = name.eq_ignore_ascii_case("Default");
        if !is_default && !valid_profile_name(name) {
            return Err(StoreError::InvalidProject);
        }
        let folder = profile_folder(folder);
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_write_state(self, &data)?;
        let profile = if is_default { "Default" } else { name };
        let old = Self::profile_record(&data, project, &folder)?
            .get(profile)
            .cloned();
        if old.is_none() && !is_default {
            return Err(StoreError::NotFound);
        }
        let mut values = match old {
            Some(old) => self.decode_profile(project, &folder, profile, &old)?,
            None => WipeValue(json!({})),
        };
        if !apply_environment_changes(&mut values.0, changes.iter())? {
            return Ok(());
        }
        let record = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|r| r["metadata"]["id"] == project.as_str())
            .ok_or(StoreError::NotFound)?;
        let empty = values.0.as_object().is_some_and(|values| values.is_empty());
        record["environment_profiles"][&folder][profile] =
            encrypt_profile(&self.key, project, &folder, profile, &values.0, empty)?;
        save(&write, &data)
    }
    pub fn environment_names(
        &self,
        project: &ProjectId,
        instance: &InstanceId,
    ) -> Result<Vec<String>, StoreError> {
        let data = load(&self.path)?;
        if self.unlocked {
            verify_write_state(self, &data)?;
        }
        let (_, enc) = Self::environment_record(&data, project, instance)?;
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        if enc.is_null() {
            return Ok(Vec::new());
        }
        let values = self.decode_environment(project, instance, enc)?;
        Ok(values
            .0
            .as_object()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .keys()
            .cloned()
            .collect())
    }
    pub fn environment_value(
        &self,
        project: &ProjectId,
        instance: &InstanceId,
        key: &str,
    ) -> Result<Option<String>, StoreError> {
        if !valid_environment_key(key) {
            return Err(StoreError::InvalidProject);
        }
        let data = load(&self.path)?;
        if self.unlocked {
            verify_write_state(self, &data)?;
        }
        let (_, enc) = Self::environment_record(&data, project, instance)?;
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        if enc.is_null() {
            return Ok(None);
        }
        let values = self.decode_environment(project, instance, enc)?;
        let object = values
            .0
            .as_object()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        if let Some(value) = object.get(key) {
            return Ok(value.as_str().map(str::to_owned));
        }
        let mut matches = object.iter().filter(|(k, _)| same_environment_key(k, key));
        let value = matches.next().map(|(_, value)| value);
        if matches.next().is_some() {
            return Err(StoreError::InvalidProject);
        }
        Ok(value.and_then(Value::as_str).map(str::to_owned))
    }
    pub fn resolve_launch_instance(
        &self,
        project_id: &ProjectId,
        instance_id: &InstanceId,
    ) -> Result<Instance, StoreError> {
        self.resolve_launch_instance_with_profile(project_id, instance_id, None)
    }
    pub fn resolve_launch_instance_with_profile(
        &self,
        project_id: &ProjectId,
        instance_id: &InstanceId,
        session_profile: Option<Option<&str>>,
    ) -> Result<Instance, StoreError> {
        let data = load(&self.path)?;
        if self.unlocked {
            verify_write_state(self, &data)?;
        }
        let (record, enc) = Self::environment_record(&data, project_id, instance_id)?;
        let mut project = read_project(&record["metadata"])?;
        let index = project
            .instances
            .iter()
            .position(|i| i.id == *instance_id)
            .ok_or(StoreError::NotFound)?;
        let instance = &mut project.instances[index];
        let stored_selection = &record["environment_profile_selections"][instance_id.as_str()];
        let session_folder = profile_folder(&instance.working_dir);
        let session_selection = session_profile.is_some();
        let session_profile = session_profile.flatten();
        if let Some(name) = session_profile.filter(|name| !name.eq_ignore_ascii_case("Default")) {
            if !valid_profile_name(name) {
                return Err(StoreError::InvalidProject);
            }
            let profile = record["environment_profiles"][&session_folder].get(name);
            match profile {
                None => return Err(StoreError::NotFound),
                Some(profile) if !self.unlocked && profile["empty"].as_bool() != Some(true) => {
                    return Err(StoreError::VaultLocked);
                }
                Some(_) if !self.unlocked => instance.environment.clear(),
                Some(profile) => {
                    let mut decoded =
                        self.decode_profile(project_id, &session_folder, name, profile)?;
                    instance.environment = std::mem::take(
                        decoded
                            .0
                            .as_object_mut()
                            .ok_or(StoreError::CorruptFile { backup: None })?,
                    )
                    .into_iter()
                    .map(|(key, value)| match value {
                        Value::String(value) => (key, value),
                        _ => unreachable!(),
                    })
                    .collect();
                }
            }
        } else if session_selection || !stored_selection.is_null() {
            if session_selection {
                if !enc.is_null() {
                    let mut decoded = self.decode_environment(project_id, instance_id, enc)?;
                    instance.environment = std::mem::take(
                        decoded
                            .0
                            .as_object_mut()
                            .ok_or(StoreError::CorruptFile { backup: None })?,
                    )
                    .into_iter()
                    .map(|(key, value)| match value {
                        Value::String(value) => (key, value),
                        _ => unreachable!(),
                    })
                    .collect();
                }
                return Ok(project.instances.swap_remove(index));
            }
            let selected_folder = stored_selection["folder"]
                .as_str()
                .ok_or(StoreError::CorruptFile { backup: None })?;
            let folder = profile_folder(&instance.working_dir);
            let name = stored_selection["profile"]
                .as_str()
                .ok_or(StoreError::CorruptFile { backup: None })?;
            if selected_folder != folder || !valid_selected_profile(name) {
                return Err(StoreError::InvalidProject);
            }
            let name = if name.eq_ignore_ascii_case("Default") {
                "Default"
            } else {
                name
            };
            let profile = record["environment_profiles"][&folder].get(name);
            match profile {
                None if name == "Default" => instance.environment.clear(),
                None => return Err(StoreError::InvalidProject),
                Some(profile) if !self.unlocked && profile["empty"].as_bool() != Some(true) => {
                    return Err(StoreError::VaultLocked);
                }
                Some(_) if !self.unlocked => instance.environment.clear(),
                Some(profile) => {
                    let mut decoded = self.decode_profile(project_id, &folder, name, profile)?;
                    instance.environment = std::mem::take(
                        decoded
                            .0
                            .as_object_mut()
                            .ok_or(StoreError::CorruptFile { backup: None })?,
                    )
                    .into_iter()
                    .map(|(key, value)| match value {
                        Value::String(value) => (key, value),
                        _ => unreachable!(),
                    })
                    .collect();
                }
            }
        } else if !enc.is_null() {
            let mut decoded = self.decode_environment(project_id, instance_id, enc)?;
            instance.environment = std::mem::take(
                decoded
                    .0
                    .as_object_mut()
                    .ok_or(StoreError::CorruptFile { backup: None })?,
            )
            .into_iter()
            .map(|(k, v)| match v {
                Value::String(v) => (k, v),
                _ => unreachable!(),
            })
            .collect();
        }
        Ok(project.instances.swap_remove(index))
    }
    pub fn update_environment(
        &mut self,
        project: &ProjectId,
        instance: &InstanceId,
        changes: &[EnvironmentChange],
    ) -> Result<(), StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_write_state(self, &data)?;
        let enc = Self::environment_record(&data, project, instance)?
            .1
            .clone();
        let mut env = if enc.is_null() {
            WipeValue(json!({}))
        } else {
            self.decode_environment(project, instance, &enc)?
        };
        let changed = apply_environment_changes(&mut env.0, changes.iter())?;
        let empty = env.0.as_object().is_some_and(|values| values.is_empty());
        if !changed {
            return Ok(());
        }
        let plain =
            Zeroizing::new(serde_json::to_vec(&env.0).map_err(|_| StoreError::InvalidProject)?);
        if plain.len() > MAX_CIPHER_HEX_BYTES / 2 - CIPHER_TAG_BYTES {
            return Err(StoreError::InvalidProject);
        }
        if !self.initialized {
            self.commit_vault(&mut data)?;
        }
        let project_record = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|r| r["metadata"]["id"] == project.as_str())
            .ok_or(StoreError::NotFound)?;
        if empty {
            project_record["environments"]
                .as_object_mut()
                .ok_or(StoreError::CorruptFile { backup: None })?
                .remove(instance.as_str());
        } else {
            project_record["environments"][instance.as_str()] =
                encrypt(&self.key, &plain, &environment_aad(project, instance))?;
        }
        save(&write, &data)?;
        self.initialized = true;
        Ok(())
    }
    pub fn unlock(&mut self, passphrase: &str) -> Result<(), StoreError> {
        self.lock();
        if passphrase.is_empty() {
            return Err(StoreError::CryptoFailure);
        }
        let data = load(&self.path)?;
        let vault = &data["vault"];
        let mut salt = Zeroizing::new([0u8; 16]);
        let initialized = !vault.is_null();
        if initialized {
            if vault["algorithm"] != "argon2id13"
                || vault["opslimit"] != 2
                || vault["memlimit"] != 67_108_864
            {
                return Err(StoreError::CorruptFile { backup: None });
            }
            let decoded_salt = decode_hex(
                vault["salt"]
                    .as_str()
                    .ok_or(StoreError::CorruptFile { backup: None })?,
            )?;
            salt.copy_from_slice(&decoded_salt);
        } else if getrandom::fill(&mut *salt).is_err() {
            return Err(StoreError::CryptoFailure);
        }
        let params = Params::new(65_536, 2, 1, Some(32)).map_err(|_| StoreError::CryptoFailure)?;
        let block_count = params.block_count();
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut work = Zeroizing::new(Vec::<argon2::Block>::new());
        work.try_reserve_exact(block_count)
            .map_err(|_| StoreError::CryptoFailure)?;
        work.resize_with(block_count, argon2::Block::default);
        let mut key = Zeroizing::new([0u8; 32]);
        let result = argon.hash_password_into_with_memory(
            passphrase.as_bytes(),
            &*salt,
            &mut *key,
            &mut *work,
        );
        result.map_err(|_| StoreError::CryptoFailure)?;
        if initialized {
            let verifier = &vault["verifier"];
            let nonce = decode_hex(
                verifier["nonce"]
                    .as_str()
                    .ok_or(StoreError::CorruptFile { backup: None })?,
            )?;
            let cipher = decode_hex(
                verifier["ciphertext"]
                    .as_str()
                    .ok_or(StoreError::CorruptFile { backup: None })?,
            )?;
            let mut plain = Zeroizing::new(
                decrypt(&key, &nonce, &cipher, b"StackPad verifier v1")
                    .ok_or(StoreError::VaultAuthenticationFailed)?,
            );
            let valid = plain.as_slice() == b"StackPad vault verifier v1";
            plain.zeroize();
            if !valid {
                return Err(StoreError::VaultAuthenticationFailed);
            }
        }
        self.key.copy_from_slice(&*key);
        self.salt.copy_from_slice(&*salt);
        self.initialized = initialized;
        self.unlocked = true;
        Ok(())
    }
    pub fn unlock_for_desktop(&mut self, passphrase: String) -> Result<(), StoreError> {
        let passphrase = Zeroizing::new(passphrase);
        self.unlock(&passphrase)?;
        if let Err(error) = self.initialize_vault() {
            self.lock();
            return Err(error);
        }
        Ok(())
    }
    pub fn lock(&mut self) {
        self.key.zeroize();
        self.salt.zeroize();
        self.initialized = false;
        self.unlocked = false;
    }
    pub fn list(&self) -> Result<Vec<ProjectSummary>, StoreError> {
        let data = load(&self.path)?;
        data["projects"]
            .as_array()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter()
            .map(|r| {
                let mut project = read_project(
                    r.get("metadata")
                        .ok_or(StoreError::CorruptFile { backup: None })?,
                )?;
                let envs = r["environments"]
                    .as_object()
                    .ok_or(StoreError::CorruptFile { backup: None })?;
                let mut has_saved_overrides = BTreeMap::new();
                for instance in &project.instances {
                    has_saved_overrides
                        .insert(instance.id.clone(), envs.contains_key(instance.id.as_str()));
                }
                project
                    .instances
                    .iter_mut()
                    .for_each(|i| i.environment.clear());
                Ok(ProjectSummary {
                    project,
                    has_saved_overrides,
                })
            })
            .collect()
    }
    pub fn list_unlocked(&self) -> Result<Vec<Project>, StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        if self.initialized {
            let raw = fs::read(&self.path).map_err(StoreError::Io)?;
            let envelope: Value = serde_json::from_slice(&raw)
                .map_err(|_| StoreError::CorruptFile { backup: None })?;
            if envelope.get("vault").is_some_and(Value::is_null) {
                return Err(StoreError::VaultAuthenticationFailed);
            }
        }
        let data = load(&self.path)?;
        if self.initialized {
            if data["vault"].is_null() {
                return Err(StoreError::VaultAuthenticationFailed);
            }
            let persisted_salt = decode_hex(
                data["vault"]["salt"]
                    .as_str()
                    .ok_or(StoreError::CorruptFile { backup: None })?,
            )?;
            if persisted_salt.as_slice() != self.salt {
                return Err(StoreError::VaultAuthenticationFailed);
            }
        } else if !data["vault"].is_null() {
            return Err(StoreError::VaultAuthenticationFailed);
        }
        if self.initialized {
            let vault = &data["vault"];
            let nonce = decode_hex(
                vault["verifier"]["nonce"]
                    .as_str()
                    .ok_or(StoreError::CorruptFile { backup: None })?,
            )?;
            let cipher = decode_hex(
                vault["verifier"]["ciphertext"]
                    .as_str()
                    .ok_or(StoreError::CorruptFile { backup: None })?,
            )?;
            let proof = Zeroizing::new(
                decrypt(&self.key, &nonce, &cipher, b"StackPad verifier v1")
                    .ok_or(StoreError::VaultAuthenticationFailed)?,
            );
            let valid = proof.as_slice() == b"StackPad vault verifier v1";
            if !valid {
                return Err(StoreError::VaultAuthenticationFailed);
            }
        }
        let records = data["projects"]
            .as_array()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        let mut projects = WipeProjects(Vec::with_capacity(records.len()));
        for record in records {
            projects.0.push(read_project(
                record
                    .get("metadata")
                    .ok_or(StoreError::CorruptFile { backup: None })?,
            )?);
            let Some(project) = projects.0.last_mut() else {
                return Err(StoreError::CorruptFile { backup: None });
            };
            let envs = record["environments"]
                .as_object()
                .ok_or(StoreError::CorruptFile { backup: None })?;
            for instance in &mut project.instances {
                if let Some(enc) = envs.get(instance.id.as_str()) {
                    if !self.initialized {
                        return Err(StoreError::VaultAuthenticationFailed);
                    }
                    let nonce = decode_hex(
                        enc["nonce"]
                            .as_str()
                            .ok_or(StoreError::CorruptFile { backup: None })?,
                    )?;
                    let cipher = decode_hex(
                        enc["ciphertext"]
                            .as_str()
                            .ok_or(StoreError::CorruptFile { backup: None })?,
                    )?;
                    let mut aad = b"StackPad\0environment\0v1\0".to_vec();
                    for part in [
                        project.id.as_str().as_bytes(),
                        instance.id.as_str().as_bytes(),
                    ] {
                        aad.extend_from_slice(&(part.len() as u64).to_be_bytes());
                        aad.extend_from_slice(part);
                    }
                    let plain = Zeroizing::new(
                        decrypt(&self.key, &nonce, &cipher, &aad)
                            .ok_or(StoreError::VaultAuthenticationFailed)?,
                    );
                    let parsed: Value = serde_json::from_slice(&plain)
                        .map_err(|_| StoreError::CorruptFile { backup: None })?;
                    let mut parsed = WipeValue(parsed);
                    let values = parsed
                        .0
                        .as_object_mut()
                        .ok_or(StoreError::CorruptFile { backup: None })?;
                    if values.values().any(|value| !value.is_string()) {
                        return Err(StoreError::CorruptFile { backup: None });
                    }
                    instance.environment = std::mem::take(values)
                        .into_iter()
                        .map(|(key, value)| match value {
                            Value::String(value) => (key, value),
                            _ => unreachable!("validated environment values"),
                        })
                        .collect::<BTreeMap<_, _>>();
                    parsed.0 = Value::Null;
                }
            }
        }
        Ok(projects.take())
    }
    fn commit_vault(&self, data: &mut Value) -> Result<(), StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        if !self.initialized {
            let verifier = encrypt(
                &self.key,
                b"StackPad vault verifier v1",
                b"StackPad verifier v1",
            )?;
            data["vault"] = json!({"algorithm":"argon2id13","opslimit":2,"memlimit":67108864,"salt":hex(&self.salt),"verifier":verifier});
        }
        Ok(())
    }
    pub fn add(&mut self, project: &Project) -> Result<(), StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_write_state(self, &data)?;
        validate_project(project)?;
        let projects = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        ensure_project_capacity(projects.len())?;
        if projects
            .iter()
            .any(|r| r["metadata"]["id"] == project.id.as_str())
        {
            return Err(StoreError::AlreadyExists);
        }
        let mut record = json!({"metadata":project_json(project)?,"environments":{}});
        for instance in &project.instances {
            if !instance.environment.is_empty() {
                let plain = Zeroizing::new(
                    serde_json::to_vec(&instance.environment)
                        .map_err(|_| StoreError::InvalidProject)?,
                );
                if plain.len() > MAX_CIPHER_HEX_BYTES / 2 - CIPHER_TAG_BYTES {
                    return Err(StoreError::InvalidProject);
                }
                let mut aad = b"StackPad\0environment\0v1\0".to_vec();
                for part in [
                    project.id.as_str().as_bytes(),
                    instance.id.as_str().as_bytes(),
                ] {
                    aad.extend_from_slice(&(part.len() as u64).to_be_bytes());
                    aad.extend_from_slice(part);
                }
                record["environments"][instance.id.as_str()] = encrypt(&self.key, &plain, &aad)?;
            }
        }
        self.commit_vault(&mut data)?;
        data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .push(record);
        save(&write, &data)?;
        self.initialized = true;
        Ok(())
    }
    pub fn add_metadata(&mut self, project: &Project) -> Result<(), StoreError> {
        if project.instances.iter().any(|i| !i.environment.is_empty()) {
            return Err(StoreError::InvalidProject);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_metadata_state(self, &data)?;
        validate_project(project)?;
        let projects = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        ensure_project_capacity(projects.len())?;
        if projects
            .iter()
            .any(|r| r["metadata"]["id"] == project.id.as_str())
        {
            return Err(StoreError::AlreadyExists);
        }
        projects.push(json!({"metadata":project_json(project)?,"environments":{}}));
        if serde_json::to_vec(&data)
            .map_err(|_| StoreError::CorruptFile { backup: None })?
            .len()
            > MAX_STORE_BYTES
        {
            return Err(StoreError::InvalidProject);
        }
        save(&write, &data)
    }
    pub fn add_instance_metadata(
        &mut self,
        project: &ProjectId,
        instance: &Instance,
    ) -> Result<(), StoreError> {
        if !instance.environment.is_empty() {
            return Err(StoreError::InvalidProject);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_metadata_state(self, &data)?;
        if data["projects"]
            .as_array()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .len()
            > MAX_PROJECTS
        {
            return Err(StoreError::CorruptFile { backup: None });
        }
        let record = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|r| r["metadata"]["id"] == project.as_str())
            .ok_or(StoreError::NotFound)?;
        if record["metadata"]["instances"]
            .as_array()
            .is_some_and(|xs| xs.iter().any(|i| i["id"] == instance.id.as_str()))
        {
            return Err(StoreError::AlreadyExists);
        }
        let mut p = read_project(&record["metadata"])?;
        p.instances.push(instance.clone());
        record["metadata"] = project_json(&p)?;
        save(&write, &data)
    }
    pub fn update_instance_metadata_if_current(
        &mut self,
        project: &ProjectId,
        previous: &Instance,
        updated: &Instance,
    ) -> Result<bool, StoreError> {
        if project.as_str().is_empty()
            || previous.id.as_str().is_empty()
            || previous.id != updated.id
            || !previous.environment.is_empty()
            || !updated.environment.is_empty()
        {
            return Err(StoreError::InvalidProject);
        }
        let expected = instance_json(previous)?;
        let replacement = instance_json(updated)?;
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_metadata_state(self, &data)?;
        let Some(record) = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|r| r["metadata"]["id"] == project.as_str())
        else {
            return Ok(false);
        };
        let saved = read_project(&record["metadata"])?;
        let Some((index, current)) = saved
            .instances
            .iter()
            .enumerate()
            .find(|(_, item)| item.id == previous.id)
        else {
            return Ok(false);
        };
        if instance_json(current)? != expected {
            return Ok(false);
        }
        clear_changed_profile_selection(record, current, Some(updated));
        record["metadata"]["instances"][index] = replacement;
        save(&write, &data)?;
        Ok(true)
    }
    pub fn update(&mut self, project: &Project) -> Result<(), StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_write_state(self, &data)?;
        validate_project(project)?;
        let index = data["projects"]
            .as_array()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter()
            .position(|r| r["metadata"]["id"] == project.id.as_str())
            .ok_or(StoreError::NotFound)?;
        let old = read_project(&data["projects"][index]["metadata"])?;
        let mut envs = json!({});
        for i in &project.instances {
            if !i.environment.is_empty() {
                let plain = Zeroizing::new(
                    serde_json::to_vec(&i.environment).map_err(|_| StoreError::InvalidProject)?,
                );
                if plain.len() > MAX_CIPHER_HEX_BYTES / 2 - CIPHER_TAG_BYTES {
                    return Err(StoreError::InvalidProject);
                }
                let mut aad = b"StackPad\0environment\0v1\0".to_vec();
                for part in [project.id.as_str().as_bytes(), i.id.as_str().as_bytes()] {
                    aad.extend_from_slice(&(part.len() as u64).to_be_bytes());
                    aad.extend_from_slice(part);
                }
                envs[i.id.as_str()] = encrypt(&self.key, &plain, &aad)?;
            }
        }
        self.commit_vault(&mut data)?;
        clear_changed_profile_selections(&mut data["projects"][index], &old, project);
        data["projects"][index]["metadata"] = project_json(project)?;
        data["projects"][index]["environments"] = envs;
        save(&write, &data)?;
        self.initialized = true;
        Ok(())
    }
    pub fn update_metadata(&mut self, project: &Project) -> Result<(), StoreError> {
        if project.instances.iter().any(|i| !i.environment.is_empty()) {
            return Err(StoreError::InvalidProject);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_metadata_state(self, &data)?;
        validate_project(project)?;
        let record = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|r| r["metadata"]["id"] == project.id.as_str())
            .ok_or(StoreError::NotFound)?;
        let old = read_project(&record["metadata"])?;
        let old_ids: std::collections::BTreeSet<_> =
            old.instances.iter().map(|i| i.id.as_str()).collect();
        let new_ids: std::collections::BTreeSet<_> =
            project.instances.iter().map(|i| i.id.as_str()).collect();
        if old_ids != new_ids {
            return Err(StoreError::InvalidProject);
        }
        clear_changed_profile_selections(record, &old, project);
        record["metadata"] = project_json(project)?;
        save(&write, &data)
    }

    pub(crate) fn record_last_run(
        &self,
        project: &ProjectId,
        time: SystemTime,
    ) -> Result<(), StoreError> {
        let is_project = |record: &Value| record["metadata"]["id"] == project.as_str();
        let is_saved = {
            // Check membership without creating a sidecar or a corruption backup.
            let file = match File::open(&self.path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(StoreError::Io(error)),
            };
            let mut bytes = Vec::new();
            file.take(MAX_STORE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(StoreError::Io)?;
            if bytes.len() > MAX_STORE_BYTES {
                return Err(StoreError::CorruptFile { backup: None });
            }
            let snapshot: Value = serde_json::from_slice(&bytes)
                .map_err(|_| StoreError::CorruptFile { backup: None })?;
            snapshot["projects"]
                .as_array()
                .ok_or(StoreError::CorruptFile { backup: None })?
                .iter()
                .any(is_project)
        };
        if !is_saved {
            return Ok(());
        }

        let seconds = last_run_seconds(time)?;
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_metadata_state(self, &data)?;
        let Some(record) = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter_mut()
            .find(|record| is_project(record))
        else {
            return Ok(());
        };
        let last_run = &mut record["metadata"]["lastRun"];
        if last_run.as_i64().is_some_and(|saved| saved >= seconds) {
            return Ok(());
        }
        *last_run = json!(seconds);
        save(&write, &data)
    }

    pub fn remove(&mut self, id: &ProjectId) -> Result<(), StoreError> {
        if id.as_str().is_empty() {
            return Err(StoreError::InvalidProject);
        }
        let write = StoreWrite::lock(&self.path)?;
        let mut data = write.load()?;
        verify_metadata_state(self, &data)?;
        let rows = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        let len = rows.len();
        rows.retain(|r| r["metadata"]["id"] != id.as_str());
        if rows.len() == len {
            return Err(StoreError::NotFound);
        }
        save(&write, &data)
    }
}
