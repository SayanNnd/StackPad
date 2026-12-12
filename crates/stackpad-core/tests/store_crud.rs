use stackpad_core::model::{Command, DetectedStack, Instance, InstanceId, Project, ProjectId};
use stackpad_core::store::{ProjectStore, StoreError};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

static TEMP_DIR_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stackpad-store-crud-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            TEMP_DIR_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("projects.json")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn project(id: &str, environment: &[(&str, &str)]) -> Project {
    Project {
        id: ProjectId::new(id.into()).unwrap(),
        name: id.into(),
        root: "C:/synthetic".into(),
        instances: vec![Instance {
            id: InstanceId::new(format!("{id}-instance")).unwrap(),
            name: "server".into(),
            working_dir: "C:/synthetic".into(),
            stack: DetectedStack::Node,
            command: Command {
                executable: "node.exe".into(),
                args: vec![],
            },
            flags: vec![],
            environment: environment
                .iter()
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect::<BTreeMap<_, _>>(),
            manual_url: None,
        }],
        last_run: None,
    }
}

fn max_project_store(path: &PathBuf) {
    let projects: Vec<_> = (0..10_000)
        .map(|index| {
            serde_json::json!({
                "metadata": {
                    "id": format!("p{index}"),
                    "name": "p",
                    "root": "C:/synthetic",
                    "lastRun": null,
                    "instances": []
                },
                "environments": {}
            })
        })
        .collect();
    fs::write(
        path,
        serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "vault": null,
            "projects": projects
        }))
        .unwrap(),
    )
    .unwrap();
}

fn oversized_environment_project(id: &str) -> Project {
    const MAX_CIPHER_HEX: usize = 32 * 1024 * 1024;
    let plaintext_len = MAX_CIPHER_HEX / 2 + 1 - 16;
    let value_len = plaintext_len - br#"{"K":""}"#.len();
    let mut value = project(id, &[]);
    value.instances[0]
        .environment
        .insert("K".into(), "x".repeat(value_len));
    value
}

#[test]
fn locked_metadata_crud_and_explicit_remove_preserve_opaque_environments() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-r75-passphrase").unwrap();
    store
        .add(&project("saved", &[("TOKEN", "synthetic-value")]))
        .unwrap();
    store.lock();
    let before: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let opaque = before["projects"][0]["environments"]["saved-instance"].clone();

    let mut locked = ProjectStore::open(path.clone());
    locked.add_metadata(&project("metadata", &[])).unwrap();
    let mut changed = project("saved", &[]);
    changed.name = "renamed".into();
    locked.update_metadata(&changed).unwrap();
    let after: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        after["projects"][0]["environments"]["saved-instance"],
        opaque
    );
    assert_eq!(locked.list().unwrap()[0].project.name, "renamed");

    locked
        .remove(&ProjectId::new("saved".into()).unwrap())
        .unwrap();
    assert_eq!(locked.list().unwrap().len(), 1);
    assert_eq!(locked.list().unwrap()[0].project.id.as_str(), "metadata");
}

#[test]
fn full_add_and_update_require_unlock_and_round_trip_environment() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut locked = ProjectStore::open(path.clone());
    let original = project("full", &[("TOKEN", "synthetic-value")]);
    assert!(locked.add(&original).is_err());
    assert!(!path.exists());

    locked.unlock("synthetic-r75-passphrase").unwrap();
    locked.add(&original).unwrap();
    locked.lock();
    let mut locked = ProjectStore::open(path.clone());
    let mut changed = project("full", &[("TOKEN", "updated-value")]);
    changed.name = "updated".into();
    assert!(locked.update(&changed).is_err());
    locked.unlock("synthetic-r75-passphrase").unwrap();
    locked.update(&changed).unwrap();
    locked.lock();

    let mut reopened = ProjectStore::open(path);
    reopened.unlock("synthetic-r75-passphrase").unwrap();
    let loaded = reopened.list_unlocked().unwrap();
    assert_eq!(loaded[0].name, "updated");
    assert_eq!(
        loaded[0].instances[0]
            .environment
            .get("TOKEN")
            .map(String::as_str),
        Some("updated-value")
    );
}

#[test]
fn malformed_and_unknown_schema_get_unique_exact_backups_without_source_rewrite() {
    for (contents, expected_fragment) in [
        ("{\"schemaVersion\":", "CorruptFile"),
        (
            r#"{"schemaVersion":987654,"vault":null,"projects":[]}"#,
            "UnsupportedVersion",
        ),
    ] {
        let temp = TempDir::new();
        let path = temp.file();
        fs::write(&path, contents).unwrap();
        let result = ProjectStore::open(path.clone()).list();
        let backup_path = match result {
            Err(StoreError::CorruptFile { backup: Some(path) })
                if expected_fragment == "CorruptFile" =>
            {
                path
            }
            Err(StoreError::UnsupportedVersion { backup })
                if expected_fragment == "UnsupportedVersion" =>
            {
                backup
            }
            Err(error) => panic!("{expected_fragment} expected, got {error}"),
            Ok(_) => panic!("{expected_fragment} expected, got successful listing"),
        };
        let backups: Vec<_> = fs::read_dir(&temp.0)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|entry| entry != &path)
            .collect();
        assert_eq!(backups.len(), 1, "expected one recovery backup");
        assert_eq!(backups[0], backup_path);
        assert_eq!(fs::read(&backups[0]).unwrap(), contents.as_bytes());
        assert_eq!(fs::read(&path).unwrap(), contents.as_bytes());
        let second_backup = match ProjectStore::open(path.clone()).list() {
            Err(StoreError::CorruptFile { backup: Some(path) })
                if expected_fragment == "CorruptFile" =>
            {
                path
            }
            Err(StoreError::UnsupportedVersion { backup })
                if expected_fragment == "UnsupportedVersion" =>
            {
                backup
            }
            Err(error) => panic!("{expected_fragment} expected on repeat, got {error}"),
            Ok(_) => panic!("{expected_fragment} expected on repeat, got successful listing"),
        };
        let backups_after: Vec<_> = fs::read_dir(&temp.0)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|entry| entry != &path)
            .collect();
        assert_eq!(backups_after.len(), 2, "each failed read needs a backup");
        assert_ne!(backup_path, second_backup);
        assert!(backups_after.contains(&backup_path));
        assert!(backups_after.contains(&second_backup));
        assert_ne!(backups_after[0], backups_after[1]);
        for backup in backups_after {
            assert_eq!(fs::read(backup).unwrap(), contents.as_bytes());
        }
        assert_eq!(fs::read(&path).unwrap(), contents.as_bytes());
    }
}

#[test]
fn structurally_invalid_envelope_gets_exact_backup_without_source_rewrite() {
    let temp = TempDir::new();
    let path = temp.file();
    let contents = br#"{"schemaVersion":1,"vault":null,"projects":42}"#;
    fs::write(&path, contents).unwrap();

    let backup = match ProjectStore::open(path.clone()).list() {
        Err(StoreError::CorruptFile { backup: Some(path) }) => path,
        Err(error) => panic!("CorruptFile expected, got {error}"),
        Ok(_) => panic!("CorruptFile expected, got successful listing"),
    };
    assert_eq!(fs::read(&backup).unwrap(), contents);
    assert_eq!(fs::read(&path).unwrap(), contents);
}

#[test]
fn oversized_input_gets_full_byte_exact_backup_without_source_rewrite() {
    const MAX_STORE_BYTES: u64 = 64 * 1024 * 1024;
    const EXTRA: usize = 32;
    let temp = TempDir::new();
    let path = temp.file();
    let file = fs::File::create(&path).unwrap();
    file.set_len(MAX_STORE_BYTES + EXTRA as u64).unwrap();
    drop(file);
    let mut source = fs::OpenOptions::new().write(true).open(&path).unwrap();
    use std::io::{Seek, SeekFrom, Write};
    source.seek(SeekFrom::Start(0)).unwrap();
    source.write_all(b"synthetic oversized store").unwrap();
    source.seek(SeekFrom::End(-16)).unwrap();
    source.write_all(b"synthetic-tail!!").unwrap();
    drop(source);

    let backup = match ProjectStore::open(path.clone()).list() {
        Err(StoreError::CorruptFile { backup: Some(path) }) => path,
        Err(error) => panic!("CorruptFile expected, got {error}"),
        Ok(_) => panic!("CorruptFile expected, got successful listing"),
    };
    for candidate in [&path, &backup] {
        assert_eq!(
            fs::metadata(candidate).unwrap().len(),
            MAX_STORE_BYTES + EXTRA as u64
        );
        let mut file = fs::File::open(candidate).unwrap();
        use std::io::Read;
        let mut head = [0; 25];
        file.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"synthetic oversized store");
        file.seek(SeekFrom::End(-16)).unwrap();
        let mut tail = [0; 16];
        file.read_exact(&mut tail).unwrap();
        assert_eq!(&tail, b"synthetic-tail!!");
    }
}

#[test]
fn negative_schema_version_is_unsupported_and_backed_up() {
    let temp = TempDir::new();
    let path = temp.file();
    let contents = br#"{"schemaVersion":-1,"vault":null,"projects":[]}"#;
    fs::write(&path, contents).unwrap();
    let backup = match ProjectStore::open(path.clone()).list() {
        Err(StoreError::UnsupportedVersion { backup }) => backup,
        Err(error) => panic!("UnsupportedVersion expected, got {error}"),
        Ok(_) => panic!("UnsupportedVersion expected, got successful listing"),
    };
    assert_eq!(fs::read(backup).unwrap(), contents);
    assert_eq!(fs::read(path).unwrap(), contents);
}

#[test]
fn add_rejects_project_count_over_limit_without_rewriting_file() {
    let temp = TempDir::new();
    let path = temp.file();
    max_project_store(&path);
    let before = fs::read(&path).unwrap();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-r75-passphrase").unwrap();
    let error = store.add(&project("over-limit", &[])).unwrap_err();
    assert!(matches!(error, StoreError::InvalidProject));
    let after = fs::read(&path).unwrap();
    assert!(before == after, "rejected full add changed the store");
}

#[test]
fn add_metadata_rejects_project_count_over_limit_without_rewriting_file() {
    let temp = TempDir::new();
    let path = temp.file();
    max_project_store(&path);
    let before = fs::read(&path).unwrap();
    let mut store = ProjectStore::open(path.clone());
    let error = store.add_metadata(&project("over-limit", &[])).unwrap_err();
    assert!(matches!(error, StoreError::InvalidProject));
    let after = fs::read(&path).unwrap();
    assert!(before == after, "rejected metadata add changed the store");
}

#[test]
fn full_add_rejects_ciphertext_hex_over_limit_without_writing() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-r75-passphrase").unwrap();
    let before = fs::read(&path).unwrap_or_default();
    let error = store
        .add(&oversized_environment_project("oversized-add"))
        .unwrap_err();
    assert!(matches!(error, StoreError::InvalidProject));
    assert_eq!(fs::read(&path).unwrap_or_default(), before);
}

#[test]
fn full_update_rejects_ciphertext_hex_over_limit_without_rewriting_file() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-r75-passphrase").unwrap();
    store.add(&project("oversized-update", &[])).unwrap();
    let before = fs::read(&path).unwrap();
    let error = store
        .update(&oversized_environment_project("oversized-update"))
        .unwrap_err();
    assert!(matches!(error, StoreError::InvalidProject));
    let after = fs::read(&path).unwrap();
    assert!(before == after, "rejected update changed the store");
}

#[test]
fn stale_unlocked_writer_rejects_replaced_salt_without_overwriting_source() {
    const FIXTURE: &str = include_str!("fixtures/vault_schema1_reference.json");
    let temp = TempDir::new();
    let path = temp.file();
    fs::write(&path, FIXTURE).unwrap();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-r7-passphrase").unwrap();

    let mut replaced: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    replaced["vault"]["salt"] = serde_json::json!("ffeeddccbbaa99887766554433221100");
    let replaced = serde_json::to_vec(&replaced).unwrap();
    fs::write(&path, &replaced).unwrap();

    assert!(store.add(&project("stale", &[])).is_err());
    assert_eq!(fs::read(&path).unwrap(), replaced);
}

#[test]
fn duplicate_instance_ids_reject_full_add_without_disk_write() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-r75-passphrase").unwrap();
    let mut duplicate = project("duplicate", &[]);
    duplicate.instances.push(duplicate.instances[0].clone());
    assert!(store.add(&duplicate).is_err());
    assert!(!path.exists());
}

#[test]
fn locked_instance_metadata_add_preserves_existing_opaque_environment() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-r75-passphrase").unwrap();
    store
        .add(&project("saved", &[("TOKEN", "synthetic-value")]))
        .unwrap();
    store.lock();

    let before: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let opaque = before["projects"][0]["environments"]["saved-instance"].clone();
    let instance = project("new", &[]).instances.remove(0);
    store
        .add_instance_metadata(&ProjectId::new("saved".into()).unwrap(), &instance)
        .unwrap();

    let after: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        after["projects"][0]["environments"]["saved-instance"],
        opaque
    );
    assert_eq!(store.list().unwrap()[0].project.instances.len(), 2);
}

#[test]
fn same_folder_instances_keep_independent_settings_and_ids_across_reopen() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut first = project("shared", &[("TOKEN", "first-secret")]);
    let mut second = project("shared", &[("TOKEN", "second-secret")])
        .instances
        .remove(0);
    second.id = InstanceId::new("second-instance".into()).unwrap();
    second.name = "worker".into();
    second.command.executable = "worker.exe".into();
    second.command.args = vec!["serve".into(), "--port".into(), "2".into()];
    second.flags = vec!["--strict".into()];
    second.manual_url = Some("http://localhost:2".into());
    first.instances[0].manual_url = Some("http://localhost:1".into());
    first.instances.push(second);

    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-r75-passphrase").unwrap();
    store.add(&first).unwrap();
    store.lock();

    let bytes = fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("first-secret"));
    assert!(!String::from_utf8_lossy(&bytes).contains("second-secret"));
    let envelope: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let ciphertext = envelope["projects"][0]["environments"].clone();
    assert_ne!(ciphertext["shared-instance"], ciphertext["second-instance"]);

    let mut reopened = ProjectStore::open(path.clone());
    reopened.unlock("synthetic-r75-passphrase").unwrap();
    let loaded = reopened.list_unlocked().unwrap();
    assert_eq!(loaded[0].instances[0].id.as_str(), "shared-instance");
    assert_eq!(loaded[0].instances[1].id.as_str(), "second-instance");
    assert_eq!(
        loaded[0].instances[0].command.executable,
        PathBuf::from("node.exe")
    );
    assert_eq!(
        loaded[0].instances[1].command.executable,
        PathBuf::from("worker.exe")
    );
    assert_eq!(
        loaded[0].instances[1].command.args,
        ["serve", "--port", "2"]
    );
    assert_eq!(loaded[0].instances[1].flags, ["--strict"]);
    assert_eq!(
        loaded[0].instances[0].manual_url.as_deref(),
        Some("http://localhost:1")
    );
    assert_eq!(
        loaded[0].instances[1].manual_url.as_deref(),
        Some("http://localhost:2")
    );
    assert_eq!(loaded[0].instances[0].environment["TOKEN"], "first-secret");
    assert_eq!(loaded[0].instances[1].environment["TOKEN"], "second-secret");

    reopened.lock();
    let mut metadata = ProjectStore::open(path.clone());
    let mut changed = project("shared", &[]);
    changed.instances[0].id = InstanceId::new("shared-instance".into()).unwrap();
    let mut second = project("shared", &[]).instances.remove(0);
    second.id = InstanceId::new("second-instance".into()).unwrap();
    second.name = "worker".into();
    second.command.executable = "worker.exe".into();
    second.command.args = vec!["serve".into(), "--port".into(), "2".into()];
    second.flags = vec!["--strict".into()];
    second.manual_url = Some("http://localhost:2".into());
    changed.instances.push(second);
    changed.name = "renamed".into();
    changed.instances[0].name = "frontend".into();
    metadata.update_metadata(&changed).unwrap();
    let after: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(after["projects"][0]["environments"], ciphertext);
}

#[cfg(windows)]
#[test]
fn atomic_replace_failure_preserves_store_cleans_temp_and_allows_retry() {
    struct RestorePermissions {
        path: PathBuf,
        original: Option<fs::Permissions>,
    }
    impl Drop for RestorePermissions {
        fn drop(&mut self) {
            if let Some(permissions) = self.original.take() {
                let _ = fs::set_permissions(&self.path, permissions);
            }
        }
    }

    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-r75-passphrase").unwrap();
    store
        .add(&project("atomic", &[("TOKEN", "atomic-secret")]))
        .unwrap();
    let before = fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&before).contains("atomic-secret"));

    let original_permissions = fs::metadata(&path).unwrap().permissions();
    let restore = RestorePermissions {
        path: path.clone(),
        original: Some(original_permissions.clone()),
    };
    let mut permissions = original_permissions;
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();

    let mut changed = project("atomic", &[("TOKEN", "retry-secret")]);
    changed.name = "replacement".into();
    match store.update(&changed) {
        Err(StoreError::Io(_)) => {
            assert_eq!(fs::read(&path).unwrap(), before);
            let mut entries: Vec<_> = fs::read_dir(&temp.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            entries.sort_unstable();
            let vault_name = path.file_name().unwrap().to_os_string();
            let mut lock_name = vault_name.clone();
            lock_name.push(".lock");
            assert_eq!(entries, [vault_name, lock_name.clone()]);
            assert!(fs::read(path.with_file_name(lock_name)).unwrap().is_empty());
        }
        Ok(()) => {
            drop(restore);
            panic!("read-only destination did not block replacement");
        }
        Err(error) => {
            drop(restore);
            panic!("expected I/O replacement failure, got {error}");
        }
    }

    drop(restore);
    store.update(&changed).unwrap();
    let persisted = fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&persisted).contains("retry-secret"));
    let mut reopened = ProjectStore::open(path);
    reopened.unlock("synthetic-r75-passphrase").unwrap();
    let loaded = reopened.list_unlocked().unwrap();
    assert_eq!(loaded[0].name, "replacement");
    assert_eq!(loaded[0].instances[0].environment["TOKEN"], "retry-secret");
}
