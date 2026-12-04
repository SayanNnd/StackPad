use crate::model::{DetectedStack, Instance, InstanceId, Project, ProjectId};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};
use zeroize::{Zeroize, Zeroizing};

const MAX_PROJECTS: usize = 10_000;
const MAX_STORE_BYTES: usize = 64 * 1024 * 1024;
const MAX_CIPHER_HEX_BYTES: usize = 32 * 1024 * 1024;
const CIPHER_TAG_BYTES: usize = 16;

pub struct ProjectSummary {
    pub project: Project,
    pub has_saved_overrides: BTreeMap<InstanceId, bool>,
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

fn project_json(project: &Project) -> Result<Value, StoreError> {
    let last_run = project
        .last_run
        .map(|time| {
            let seconds = match time.duration_since(UNIX_EPOCH) {
                Ok(duration) => i64::try_from(duration.as_secs()).ok(),
                Err(error) => {
                    let duration = error.duration();
                    i64::try_from(duration.as_secs())
                        .ok()
                        .and_then(|seconds| seconds.checked_neg())
                        .and_then(|seconds| {
                            if duration.subsec_nanos() == 0 {
                                Some(seconds)
                            } else {
                                seconds.checked_sub(1)
                            }
                        })
                }
            };
            seconds.ok_or(StoreError::InvalidProject)
        })
        .transpose()?;
    Ok(json!({
        "id": project.id.as_str(),
        "name": project.name,
        "root": utf8(&project.root)?,
        "lastRun": last_run,
        "instances": project.instances.iter().map(|i| Ok(json!({
            "id": i.id.as_str(), "name": i.name, "workingDir": utf8(&i.working_dir)?,
            "stack": match i.stack { DetectedStack::Unknown => 0, DetectedStack::Node => 1, DetectedStack::Vite => 2, DetectedStack::Expo => 3, DetectedStack::Cargo => 4 }, "executable": utf8(&i.command.executable)?,
            "args": i.command.args, "flags": i.flags, "manualUrl": i.manual_url,
        }))).collect::<Result<Vec<_>, StoreError>>()?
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

fn save(path: &PathBuf, value: &Value) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec(value).map_err(|_| StoreError::CorruptFile { backup: None })?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    fs::create_dir_all(parent).map_err(StoreError::Io)?;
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
        let mut data = load(&self.path)?;
        verify_write_state(self, &data)?;
        if !self.initialized {
            self.commit_vault(&mut data)?;
            save(&self.path, &data)?;
            self.initialized = true;
        }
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
        if !enc.is_null() {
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
        let mut seen: Vec<&str> = Vec::new();
        for change in changes {
            let key = match change {
                EnvironmentChange::Set { key, value } => {
                    if value.contains('\0') {
                        return Err(StoreError::InvalidProject);
                    }
                    key
                }
                EnvironmentChange::Remove { key } => key,
            };
            if !valid_environment_key(key) || seen.iter().any(|old| same_environment_key(old, key))
            {
                return Err(StoreError::InvalidProject);
            }
            seen.push(key);
        }
        let mut data = load(&self.path)?;
        verify_write_state(self, &data)?;
        let enc = Self::environment_record(&data, project, instance)?
            .1
            .clone();
        let mut env = if enc.is_null() {
            WipeValue(json!({}))
        } else {
            self.decode_environment(project, instance, &enc)?
        };
        let values = env
            .0
            .as_object_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        let mut changed = false;
        for change in changes {
            match change {
                EnvironmentChange::Set { key, value } => {
                    if values
                        .keys()
                        .filter(|old| same_environment_key(old, key))
                        .count()
                        > 1
                    {
                        return Err(StoreError::InvalidProject);
                    }
                    let old = values
                        .keys()
                        .find(|old| same_environment_key(old, key))
                        .cloned();
                    if let Some(old) = old {
                        changed |=
                            old != *key || values.get(&old).and_then(Value::as_str) != Some(value);
                        if let Some(Value::String(mut prior)) = values.remove(&old) {
                            prior.zeroize();
                        }
                    } else {
                        changed = true;
                    }
                    values.insert(key.clone(), Value::String(value.clone()));
                }
                EnvironmentChange::Remove { key } => {
                    if values
                        .keys()
                        .filter(|old| same_environment_key(old, key))
                        .count()
                        > 1
                    {
                        return Err(StoreError::InvalidProject);
                    }
                    if let Some(old) = values
                        .keys()
                        .find(|old| same_environment_key(old, key))
                        .cloned()
                    {
                        changed = true;
                        if let Some(Value::String(mut prior)) = values.remove(&old) {
                            prior.zeroize();
                        }
                    }
                }
            }
        }
        if values.len() > 10_000 {
            return Err(StoreError::InvalidProject);
        }
        let empty = values.is_empty();
        let _ = values;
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
        save(&self.path, &data)?;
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
        let mut data = load(&self.path)?;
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
        save(&self.path, &data)?;
        self.initialized = true;
        Ok(())
    }
    pub fn add_metadata(&mut self, project: &Project) -> Result<(), StoreError> {
        if project.instances.iter().any(|i| !i.environment.is_empty()) {
            return Err(StoreError::InvalidProject);
        }
        let mut data = load(&self.path)?;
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
        save(&self.path, &data)
    }
    pub fn add_instance_metadata(
        &mut self,
        project: &ProjectId,
        instance: &Instance,
    ) -> Result<(), StoreError> {
        if !instance.environment.is_empty() {
            return Err(StoreError::InvalidProject);
        }
        let mut data = load(&self.path)?;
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
        save(&self.path, &data)
    }
    pub fn update(&mut self, project: &Project) -> Result<(), StoreError> {
        if !self.unlocked {
            return Err(StoreError::VaultLocked);
        }
        let mut data = load(&self.path)?;
        verify_write_state(self, &data)?;
        validate_project(project)?;
        let index = data["projects"]
            .as_array()
            .ok_or(StoreError::CorruptFile { backup: None })?
            .iter()
            .position(|r| r["metadata"]["id"] == project.id.as_str())
            .ok_or(StoreError::NotFound)?;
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
        data["projects"][index]["metadata"] = project_json(project)?;
        data["projects"][index]["environments"] = envs;
        save(&self.path, &data)?;
        self.initialized = true;
        Ok(())
    }
    pub fn update_metadata(&mut self, project: &Project) -> Result<(), StoreError> {
        if project.instances.iter().any(|i| !i.environment.is_empty()) {
            return Err(StoreError::InvalidProject);
        }
        let mut data = load(&self.path)?;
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
        record["metadata"] = project_json(project)?;
        save(&self.path, &data)
    }
    pub fn remove(&mut self, id: &ProjectId) -> Result<(), StoreError> {
        if id.as_str().is_empty() {
            return Err(StoreError::InvalidProject);
        }
        let mut data = load(&self.path)?;
        verify_metadata_state(self, &data)?;
        let rows = data["projects"]
            .as_array_mut()
            .ok_or(StoreError::CorruptFile { backup: None })?;
        let len = rows.len();
        rows.retain(|r| r["metadata"]["id"] != id.as_str());
        if rows.len() == len {
            return Err(StoreError::NotFound);
        }
        save(&self.path, &data)
    }
}
