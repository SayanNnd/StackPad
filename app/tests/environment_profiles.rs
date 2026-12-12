use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

use stackpad_app::AppState;
use stackpad_core::{
    model::{
        Command, DetectedStack, Instance, InstanceId, InstanceState, ProcessMetrics, Project,
        ProjectId,
    },
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
    store::{EnvironmentChange, ProjectStore},
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "stackpad-environment-profiles-{}-{id}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn instance(id: &str, working_dir: PathBuf) -> Instance {
    Instance {
        id: InstanceId::new(id.into()).unwrap(),
        name: id.into(),
        working_dir,
        stack: DetectedStack::Node,
        command: Command {
            executable: PathBuf::from("node"),
            args: Vec::new(),
        },
        flags: Vec::new(),
        environment: Default::default(),
        manual_url: None,
    }
}

fn project(id: &str, root: PathBuf, instances: Vec<Instance>) -> Project {
    Project {
        id: ProjectId::new(id.into()).unwrap(),
        name: id.into(),
        root,
        instances,
        last_run: None,
    }
}

#[test]
fn profiles_are_encrypted_scoped_masked_and_require_unlock_for_values() {
    let temp = TempDir::new();
    let shared = temp.0.join("shared");
    let other = temp.0.join("other");
    fs::create_dir(&shared).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(shared.join(".env"), "FILE_VALUE=leave-this-file-alone\n").unwrap();
    fs::write(
        other.join(".env.example"),
        "EXAMPLE_VALUE=never-apply-this\n",
    )
    .unwrap();

    let store_path = temp.0.join("projects.json");
    let mut store = ProjectStore::open(store_path.clone());
    store
        .add_metadata(&project(
            "project",
            temp.0.clone(),
            vec![
                instance("first", shared.clone()),
                instance("same-folder", shared.clone()),
                instance("other-folder", other.clone()),
            ],
        ))
        .unwrap();
    store
        .add_metadata(&project(
            "another-project",
            temp.0.clone(),
            vec![instance("first", shared.clone())],
        ))
        .unwrap();
    drop(store);

    let state = AppState::open(store_path.clone());
    let passphrase = "synthetic test passphrase".to_owned();
    let secret = "synthetic-profile-secret-do-not-print";

    state.vault_unlock(passphrase.clone()).unwrap();
    state
        .instance_environment_save(
            "project",
            "first",
            &[EnvironmentChange::Set {
                key: "EXISTING_OVERRIDE".into(),
                value: "synthetic-existing-value".into(),
            }],
        )
        .unwrap();
    state
        .environment_profile_create("project", "first", "Staging")
        .unwrap();
    state
        .environment_profile_save(
            "project",
            "first",
            "Staging",
            &[EnvironmentChange::Set {
                key: "PROFILE_TOKEN".into(),
                value: secret.into(),
            }],
        )
        .unwrap();
    state
        .environment_profile_create("project", "other-folder", "Local")
        .unwrap();
    state
        .environment_profile_create("another-project", "first", "Local")
        .unwrap();

    let names = state.environment_profile_names("project", "first").unwrap();
    assert!(names.iter().any(|name| name == "Default"));
    assert!(names.iter().any(|name| name == "Staging"));
    assert!(
        state
            .environment_profile_names("project", "same-folder")
            .unwrap()
            .iter()
            .any(|name| name == "Staging"),
        "instances sharing a working folder share profiles"
    );
    assert!(
        !state
            .environment_profile_names("project", "other-folder")
            .unwrap()
            .iter()
            .any(|name| name == "Staging"),
        "profiles do not cross working folders"
    );
    assert!(
        !state
            .environment_profile_names("another-project", "first")
            .unwrap()
            .iter()
            .any(|name| name == "Staging"),
        "profiles do not cross projects"
    );
    assert_eq!(
        state
            .environment_profile_keys("project", "first", "Staging")
            .unwrap(),
        ["PROFILE_TOKEN"]
    );
    assert!(
        state
            .environment_profile_reveal("project", "first", "Staging", "PROFILE_TOKEN")
            .unwrap()
            == secret,
        "explicit reveal returns the saved value"
    );
    assert!(
        !fs::read_to_string(&store_path).unwrap().contains(secret),
        "saved values must not appear in the readable project store"
    );

    state.vault_lock().unwrap();
    assert!(
        state
            .environment_profile_names("project", "first")
            .unwrap()
            .iter()
            .any(|name| name == "Staging"),
        "profile names remain visible while locked"
    );
    assert!(
        state
            .environment_profile_keys("project", "first", "Staging")
            .is_err()
    );
    assert!(
        state
            .environment_profile_reveal("project", "first", "Staging", "PROFILE_TOKEN")
            .is_err()
    );
    assert!(
        state
            .environment_profile_save(
                "project",
                "first",
                "Staging",
                &[EnvironmentChange::Set {
                    key: "PROFILE_TOKEN".into(),
                    value: "another-synthetic-secret".into(),
                }],
            )
            .is_err()
    );

    state.vault_unlock(passphrase).unwrap();
    assert!(
        state
            .environment_profile_reveal("project", "first", "Staging", "PROFILE_TOKEN")
            .unwrap()
            == secret,
        "failed locked write must preserve saved value"
    );
    let mut persisted = ProjectStore::open(store_path.clone());
    persisted.unlock("synthetic test passphrase").unwrap();
    assert!(
        persisted.list_unlocked().unwrap()[0].instances[0]
            .environment
            .get("EXISTING_OVERRIDE")
            .is_some_and(|value| value == "synthetic-existing-value"),
        "profile edits must preserve existing instance overrides"
    );
    assert_eq!(
        fs::read_to_string(shared.join(".env")).unwrap(),
        "FILE_VALUE=leave-this-file-alone\n"
    );
    assert_eq!(
        fs::read_to_string(other.join(".env.example")).unwrap(),
        "EXAMPLE_VALUE=never-apply-this\n"
    );
}

#[test]
fn default_profile_starts_empty_is_permanent_and_is_shared_only_with_same_folder() {
    let temp = TempDir::new();
    let shared = temp.0.join("shared");
    let other = temp.0.join("other");
    fs::create_dir(&shared).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(shared.join(".env"), "").unwrap();
    fs::write(other.join(".env.example"), "").unwrap();

    let store_path = temp.0.join("projects.json");
    let mut store = ProjectStore::open(store_path.clone());
    store
        .add_metadata(&project(
            "project",
            temp.0.clone(),
            vec![
                instance("first", shared.clone()),
                instance("same-folder", shared),
                instance("other-folder", other),
            ],
        ))
        .unwrap();
    drop(store);

    let state = AppState::open(store_path);
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    let initially_empty = state
        .environment_profile_keys("project", "first", "Default")
        .unwrap();
    assert!(initially_empty.is_empty(), "Default must start empty");

    let secret = "synthetic-default-profile-secret";
    state
        .environment_profile_save(
            "project",
            "first",
            "Default",
            &[EnvironmentChange::Set {
                key: "DEFAULT_TOKEN".into(),
                value: secret.into(),
            }],
        )
        .unwrap();

    let names = state.environment_profile_names("project", "first").unwrap();
    assert!(
        names.iter().any(|name| name == "Default"),
        "saving values must not remove the permanent Default profile"
    );
    assert!(
        state
            .environment_profile_keys("project", "same-folder", "Default")
            .unwrap()
            .iter()
            .any(|key| key == "DEFAULT_TOKEN"),
        "Default values must be visible to an instance sharing the folder"
    );
    let revealed = state
        .environment_profile_reveal("project", "same-folder", "Default", "DEFAULT_TOKEN")
        .unwrap();
    assert!(
        revealed == secret,
        "explicit reveal returns the saved value"
    );
    assert!(
        state
            .environment_profile_keys("project", "other-folder", "Default")
            .unwrap()
            .is_empty(),
        "Default values must not cross working folders"
    );
}

#[test]
fn default_profile_lists_file_keys_masked_reveals_only_on_request_and_never_changes_env() {
    let temp = TempDir::new();
    let working = temp.0.join("working");
    fs::create_dir(&working).unwrap();
    let env_file = working.join(".env");
    let contents = "FILE_TOKEN=synthetic-file-secret\nEMPTY_KEY=\n";
    fs::write(&env_file, contents).unwrap();
    let store_path = temp.0.join("projects.json");
    let mut store = ProjectStore::open(store_path.clone());
    store
        .add_metadata(&project(
            "project",
            temp.0.clone(),
            vec![instance("server", PathBuf::from("working"))],
        ))
        .unwrap();
    drop(store);
    let state = AppState::open(store_path);
    let keys = state.default_environment_keys("project", "server").unwrap();
    assert!(
        keys == ["EMPTY_KEY", "FILE_TOKEN"],
        "Default editor must list keys from the actual .env"
    );
    assert!(
        !format!("{keys:?}").contains("synthetic-file-secret"),
        "key metadata must not expose file values"
    );
    assert!(
        state
            .default_environment_reveal("project", "server", "FILE_TOKEN")
            .is_ok_and(|value| value == "synthetic-file-secret"),
        "explicit Default reveal must return the actual working-folder value"
    );
    assert!(
        fs::read_to_string(env_file).is_ok_and(|after| after == contents),
        "opening and revealing Default must leave .env unchanged"
    );
}

#[test]
fn legacy_instance_overrides_migrate_to_a_new_encrypted_profile_for_only_that_instance_folder() {
    let temp = TempDir::new();
    let project_root = temp.0.join("project");
    let first_folder = project_root.join("apps").join("web");
    let first_folder_env = first_folder.join(".env");
    let other_folder = project_root.join("apps").join("worker");
    for folder in [&first_folder, &other_folder] {
        fs::create_dir_all(folder).unwrap();
    }
    let store_path = temp.0.join("projects.json");
    let mut store = ProjectStore::open(store_path.clone());
    store
        .add_metadata(&project(
            "migration",
            project_root.clone(),
            vec![
                instance("first", first_folder.clone()),
                instance("same-folder", first_folder.clone()),
                instance("other-folder", other_folder),
            ],
        ))
        .unwrap();
    drop(store);
    let state = AppState::open(store_path.clone());
    state
        .vault_unlock("synthetic migration passphrase".into())
        .unwrap();
    state
        .instance_environment_save(
            "migration",
            "first",
            &[EnvironmentChange::Set {
                key: "LEGACY_TOKEN".into(),
                value: "synthetic-legacy-value".into(),
            }],
        )
        .unwrap();
    state
        .instance_environment_save(
            "migration",
            "same-folder",
            &[EnvironmentChange::Set {
                key: "PEER_TOKEN".into(),
                value: "synthetic-peer-legacy-value".into(),
            }],
        )
        .unwrap();

    state
        .instance_environment_legacy_migrate("migration", "first", "Recovered")
        .unwrap();

    assert_eq!(
        state
            .environment_profile_reveal("migration", "first", "Recovered", "LEGACY_TOKEN")
            .unwrap(),
        "synthetic-legacy-value"
    );
    assert_eq!(
        state
            .environment_profile_reveal("migration", "same-folder", "Recovered", "LEGACY_TOKEN")
            .unwrap(),
        "synthetic-legacy-value",
        "recovered profile is visible to peers sharing the working folder"
    );
    assert!(
        state
            .instance_environment_reveal("migration", "first", "LEGACY_TOKEN")
            .is_err(),
        "successful migration clears only the selected instance's legacy values"
    );
    assert_eq!(
        state
            .instance_environment_reveal("migration", "same-folder", "PEER_TOKEN")
            .unwrap(),
        "synthetic-peer-legacy-value",
        "peer legacy values remain untouched"
    );
    assert!(
        state
            .environment_profile_names("migration", "other-folder")
            .unwrap()
            .iter()
            .all(|name| name != "Recovered"),
        "legacy values must not migrate to another folder"
    );
    assert_eq!(
        state
            .instance_environment_profile("migration", "first")
            .unwrap(),
        Some("Default".into()),
        "migration must not change the launch selection"
    );
    assert_eq!(
        state
            .instance_environment_profile("migration", "same-folder")
            .unwrap(),
        Some("Default".into()),
        "sharing recovered profile must not change peer launch selection"
    );
    assert!(
        !first_folder_env.exists(),
        "migration must not create or edit .env"
    );
    assert!(
        !fs::read_to_string(store_path)
            .unwrap()
            .contains("synthetic-legacy-value"),
        "migrated values must remain encrypted"
    );
    assert!(
        !state
            .environment_profile_keys("migration", "first", "Default")
            .unwrap()
            .contains(&"LEGACY_TOKEN".to_owned()),
        "migration must leave Default untouched"
    );
}

#[test]
fn failed_legacy_profile_migration_preserves_source_values() {
    let temp = TempDir::new();
    let working = temp.0.join("working");
    fs::create_dir(&working).unwrap();
    let store_path = temp.0.join("projects.json");
    let mut store = ProjectStore::open(store_path.clone());
    store
        .add_metadata(&project(
            "migration",
            temp.0.clone(),
            vec![instance("server", working)],
        ))
        .unwrap();
    drop(store);
    let state = AppState::open(store_path);
    state
        .vault_unlock("synthetic migration passphrase".into())
        .unwrap();
    state
        .instance_environment_save(
            "migration",
            "server",
            &[EnvironmentChange::Set {
                key: "LEGACY_TOKEN".into(),
                value: "synthetic-legacy-value".into(),
            }],
        )
        .unwrap();
    state
        .environment_profile_create("migration", "server", "Already exists")
        .unwrap();

    assert!(
        state
            .instance_environment_legacy_migrate("migration", "server", "Already exists")
            .is_err(),
        "an existing profile name must be rejected"
    );
    assert!(
        state
            .instance_environment_legacy_migrate("migration", "server", "  ")
            .is_err(),
        "an invalid profile name must be rejected"
    );
    assert_eq!(
        state
            .instance_environment_reveal("migration", "server", "LEGACY_TOKEN")
            .unwrap(),
        "synthetic-legacy-value",
        "rejected migrations must leave the legacy source intact"
    );
}

fn new_profile_state(temp: &TempDir) -> (AppState, PathBuf, PathBuf) {
    let working = temp.0.join("working");
    fs::create_dir(&working).unwrap();
    let store_path = temp.0.join("projects.json");
    let mut store = ProjectStore::open(store_path.clone());
    store
        .add_metadata(&project(
            "project",
            temp.0.clone(),
            vec![instance("server", PathBuf::from("working"))],
        ))
        .unwrap();
    (AppState::open(store_path.clone()), store_path, working)
}

#[test]
fn new_profile_import_preview_returns_only_working_folder_keys_and_revision_metadata() {
    let temp = TempDir::new();
    let (state, _, working) = new_profile_state(&temp);
    let env_file = working.join(".env");
    let value = "synthetic-preview-only-value";
    fs::write(temp.0.join(".env"), "ROOT_ONLY=ignored\n").unwrap();
    fs::write(&env_file, format!("FILE_TOKEN={value}\r\nEMPTY_KEY=\r\n")).unwrap();

    let preview = state
        .environment_profile_import_preview("project", "server")
        .expect("preview should work without unlocking the vault");
    assert!(preview.exists);
    assert_eq!(preview.keys, ["EMPTY_KEY", "FILE_TOKEN"]);
    assert!(!preview.revision.is_empty());
    let payload = serde_json::to_value(&preview).unwrap();
    let fields: Vec<_> = payload
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(fields, ["exists", "gitTracking", "keys", "revision"]);
    assert!(
        !payload.to_string().contains(value),
        "preview must not expose values"
    );

    fs::remove_file(&env_file).unwrap();
    let missing = state
        .environment_profile_import_preview("project", "server")
        .expect("missing .env should have a preview");
    assert!(!missing.exists);
    assert!(missing.keys.is_empty());
    assert!(
        missing.revision != preview.revision,
        "file removal invalidates the revision"
    );
}

#[test]
fn new_profile_import_saves_only_consented_keys_and_leaves_source_bytes_unchanged() {
    let temp = TempDir::new();
    let (state, store_path, working) = new_profile_state(&temp);
    let env_file = working.join(".env");
    let value = "synthetic-import-selected-value";
    let contents =
        format!("# keep this comment\r\nSKIPPED=synthetic-unselected-value\r\nTOKEN={value}");
    fs::write(&env_file, &contents).unwrap();
    let preview = state
        .environment_profile_import_preview("project", "server")
        .expect("existing .env should be available to review");
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();

    assert!(
        state
            .environment_profile_create_with_entries(
                "project",
                "server",
                "Imported",
                &[],
                Some(stackpad_app::EnvironmentProfileImport {
                    keys: vec!["TOKEN".into()],
                    expected_revision: preview.revision,
                    consent: true,
                }),
            )
            .is_ok(),
        "create a profile with the explicitly selected file key"
    );
    assert_eq!(
        state
            .environment_profile_keys("project", "server", "Imported")
            .unwrap(),
        ["TOKEN"]
    );
    assert!(
        state
            .environment_profile_reveal("project", "server", "Imported", "TOKEN")
            .is_ok_and(|saved| saved == value),
        "the copied entry matches the source value"
    );
    assert!(!fs::read_to_string(store_path).unwrap().contains(value));
    assert!(fs::read(env_file).is_ok_and(|saved| saved == contents.as_bytes()));
    assert_eq!(
        state
            .instance_environment_profile("project", "server")
            .unwrap()
            .as_deref(),
        Some("Default")
    );
}

#[test]
fn new_profile_import_rejects_unapproved_keys_or_changed_source_without_saving() {
    let temp = TempDir::new();
    let (state, _, working) = new_profile_state(&temp);
    let env_file = working.join(".env");
    let original = b"TOKEN=synthetic-original-value\r\n";
    fs::write(&env_file, original).unwrap();
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    let revision = state
        .environment_profile_import_preview("project", "server")
        .expect("existing .env should be available to review")
        .revision;
    let import = |name, keys: &[&str], consent| {
        state.environment_profile_create_with_entries(
            "project",
            "server",
            name,
            &[],
            Some(stackpad_app::EnvironmentProfileImport {
                keys: keys.iter().copied().map(str::to_owned).collect(),
                expected_revision: revision.clone(),
                consent,
            }),
        )
    };

    for (name, keys, consent) in [
        ("No consent", &["TOKEN"][..], false),
        ("Empty selection", &[][..], true),
        ("Unknown key", &["TOKEN", "UNKNOWN"][..], true),
        ("Duplicate key", &["TOKEN", "TOKEN"][..], true),
    ] {
        assert!(
            import(name, keys, consent).is_err(),
            "{name} must be rejected"
        );
    }
    state.vault_lock().unwrap();
    assert!(
        import("Locked", &["TOKEN"], true).is_err(),
        "vault must be unlocked"
    );
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    assert!(fs::read(&env_file).is_ok_and(|bytes| bytes == original));

    let edited = b"TOKEN=synthetic-edited-value\r\n";
    fs::write(&env_file, edited).unwrap();
    assert!(
        import("Edited", &["TOKEN"], true).is_err(),
        "changed values invalidate review even when keys match"
    );
    assert!(fs::read(&env_file).is_ok_and(|bytes| bytes == edited));
    fs::remove_file(&env_file).unwrap();
    assert!(
        import("Deleted", &["TOKEN"], true).is_err(),
        "a deleted source invalidates review"
    );
    assert!(
        !env_file.exists(),
        "a rejected import must not recreate .env"
    );
    assert_eq!(
        state
            .environment_profile_names("project", "server")
            .unwrap(),
        ["Default"]
    );
}

#[test]
fn new_profile_import_excludes_nul_values_but_accepts_usable_keys() {
    let temp = TempDir::new();
    let (state, _, working) = new_profile_state(&temp);
    let env_file = working.join(".env");
    let contents = b"BAD=synthetic\0invalid\nGOOD=synthetic-usable\n";
    fs::write(&env_file, contents).unwrap();
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    let preview = state
        .environment_profile_import_preview("project", "server")
        .unwrap();
    let import = |name, keys: Vec<String>| {
        state.environment_profile_create_with_entries(
            "project",
            "server",
            name,
            &[],
            Some(stackpad_app::EnvironmentProfileImport {
                keys,
                expected_revision: preview.revision.clone(),
                consent: true,
            }),
        )
    };

    assert_eq!(
        import("Invalid", vec!["BAD".into()]).unwrap_err().code,
        "invalid_request"
    );
    import("Usable", vec!["GOOD".into()]).unwrap();
    assert!(
        state
            .environment_profile_reveal("project", "server", "Usable", "GOOD")
            .is_ok_and(|value| value == "synthetic-usable")
    );
    assert_eq!(
        state
            .environment_profile_names("project", "server")
            .unwrap(),
        ["Default", "Usable"]
    );
    assert!(fs::read(env_file).is_ok_and(|bytes| bytes == contents));
    assert_eq!(
        preview.keys,
        ["GOOD"],
        "preview should offer only usable keys"
    );
}

#[test]
fn new_profile_import_returns_typed_consent_locked_and_stale_errors() {
    let temp = TempDir::new();
    let (state, _, working) = new_profile_state(&temp);
    let env_file = working.join(".env");
    fs::write(&env_file, b"TOKEN=synthetic-original\n").unwrap();
    let revision = state
        .environment_profile_import_preview("project", "server")
        .unwrap()
        .revision;
    let import = |consent| {
        state.environment_profile_create_with_entries(
            "project",
            "server",
            "Imported",
            &[],
            Some(stackpad_app::EnvironmentProfileImport {
                keys: vec!["TOKEN".into()],
                expected_revision: revision.clone(),
                consent,
            }),
        )
    };

    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    assert_eq!(import(false).unwrap_err().code, "invalid_request");
    state.vault_lock().unwrap();
    assert_eq!(import(true).unwrap_err().code, "vault_locked");
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    fs::write(&env_file, b"TOKEN=synthetic-edited\n").unwrap();
    assert_eq!(import(true).unwrap_err().code, "environment_file_stale");
    assert_eq!(
        state
            .environment_profile_names("project", "server")
            .unwrap(),
        ["Default"]
    );
}

#[test]
fn new_profile_typed_entries_are_created_atomically_and_cannot_replace_an_existing_profile() {
    let temp = TempDir::new();
    let (state, _, working) = new_profile_state(&temp);
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    let value = "synthetic-typed-entry";
    let url = "http://localhost:3000";
    let set = |key: &str, value: &str| EnvironmentChange::Set {
        key: key.into(),
        value: value.into(),
    };
    let create = |name, entries: &[EnvironmentChange]| {
        state.environment_profile_create_with_entries("project", "server", name, entries, None)
    };

    assert!(create("QA", &[set("TOKEN", value), set("INVALID=KEY", "unused")]).is_err());
    assert_eq!(
        state
            .environment_profile_names("project", "server")
            .unwrap(),
        ["Default"]
    );
    assert!(
        create("QA", &[set("TOKEN", value), set("URL", url)]).is_ok(),
        "a new profile should persist all valid typed entries together"
    );
    assert!(create("QA", &[set("TOKEN", "synthetic-replacement")]).is_err());
    assert_eq!(
        state
            .environment_profile_keys("project", "server", "QA")
            .unwrap(),
        ["TOKEN", "URL"]
    );
    for (key, expected) in [("TOKEN", value), ("URL", url)] {
        assert!(
            state
                .environment_profile_reveal("project", "server", "QA", key)
                .is_ok_and(|saved| saved == expected),
            "duplicate names must leave the original entries intact"
        );
    }
    assert!(
        !working.join(".env").exists(),
        "typed values belong to the encrypted profile"
    );
}

#[derive(Default)]
struct ProfileTestBackend {
    starts: AtomicUsize,
    stops: AtomicUsize,
}

struct ProfileTestRun {
    _events: mpsc::Sender<ProcessEvent>,
}

impl ProcessHandle for ProfileTestRun {}

impl ProcessBackend for ProfileTestBackend {
    fn start(
        &self,
        _: &Instance,
        events: mpsc::Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        self.starts.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(ProfileTestRun { _events: events }))
    }

    fn stop(&self, _: &dyn ProcessHandle) -> Result<(), ProcessError> {
        self.stop_all()
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        self.stops.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn sample_metrics(&self, _: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        Err(ProcessError::MetricsUnavailable)
    }
}

#[test]
fn delete_profile_removes_only_the_named_folder_profile_and_leaves_running_instances_alone() {
    let temp = TempDir::new();
    for folder in ["shared", "other"] {
        fs::create_dir(temp.0.join(folder)).unwrap();
    }
    let env_file = temp.0.join("shared").join(".env");
    let original = b"# Preserve formatting\r\nFILE_KEY=synthetic\r\n";
    fs::write(&env_file, original).unwrap();
    let store_path = temp.0.join("projects.json");
    ProjectStore::open(store_path.clone())
        .add_metadata(&project(
            "project",
            temp.0.clone(),
            vec![
                instance("editor", "shared".into()),
                instance("running", "shared".into()),
                instance("elsewhere", "other".into()),
            ],
        ))
        .unwrap();
    let backend = Arc::new(ProfileTestBackend::default());
    let state = AppState::with_backend(store_path.clone(), temp.0.join("logs"), backend.clone());
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    for (instance, name, key) in [
        ("editor", "Staging", "SHARED_KEY"),
        ("editor", "Preview", "PREVIEW_KEY"),
        ("elsewhere", "Staging", "OTHER_KEY"),
    ] {
        state
            .environment_profile_create_with_entries(
                "project",
                instance,
                name,
                &[EnvironmentChange::Set {
                    key: key.into(),
                    value: "synthetic-profile-value".into(),
                }],
                None,
            )
            .unwrap();
    }
    state
        .instance_environment_profile_select("project", "elsewhere", Some("Staging"))
        .unwrap();
    state
        .instance_environment_profile_select("project", "running", Some("Staging"))
        .unwrap();
    state.instance_start("project", "running").unwrap();
    state
        .instance_environment_profile_select("project", "running", Some("Preview"))
        .unwrap();

    let editor = state
        .environment_profile_editor("project", "editor", "Staging")
        .unwrap();
    state
        .environment_profile_delete(
            "project",
            "editor",
            "Staging",
            Path::new("shared"),
            &editor.revision,
        )
        .expect("delete the unused launch profile even if a live run used it at startup");

    for instance in ["editor", "running"] {
        assert_eq!(
            state
                .environment_profile_names("project", instance)
                .unwrap(),
            ["Default", "Preview"]
        );
    }
    assert_eq!(
        AppState::open(store_path)
            .environment_profile_names("project", "editor")
            .unwrap(),
        ["Default", "Preview"],
        "the deletion must persist"
    );
    assert_eq!(
        state
            .environment_profile_keys("project", "elsewhere", "Staging")
            .unwrap(),
        ["OTHER_KEY"]
    );
    assert_eq!(
        state.default_environment_keys("project", "editor").unwrap(),
        ["FILE_KEY"]
    );
    assert!(
        fs::read(env_file).unwrap() == original,
        "deletion must preserve the source .env bytes"
    );
    for (instance, selection) in [
        ("editor", "Default"),
        ("running", "Preview"),
        ("elsewhere", "Staging"),
    ] {
        assert_eq!(
            state
                .instance_environment_profile("project", instance)
                .unwrap()
                .as_deref(),
            Some(selection)
        );
    }
    assert!(
        state
            .project_detail("project")
            .unwrap()
            .instances
            .iter()
            .any(|instance| instance.id == "running" && instance.state == InstanceState::Running)
    );
    assert_eq!(backend.starts.load(Ordering::Relaxed), 1);
    assert_eq!(backend.stops.load(Ordering::Relaxed), 0);
}

#[test]
fn delete_profile_rejects_a_launch_selection_on_another_instance_in_the_same_folder() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    ProjectStore::open(store_path.clone())
        .add_metadata(&project(
            "project",
            temp.0.clone(),
            vec![instance("editor", ".".into()), instance("peer", ".".into())],
        ))
        .unwrap();
    let state = AppState::open(store_path);
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    state
        .environment_profile_create("project", "editor", "Staging")
        .unwrap();
    state
        .instance_environment_profile_select("project", "peer", Some("Staging"))
        .unwrap();

    let editor = state
        .environment_profile_editor("project", "editor", "Staging")
        .unwrap();
    assert_eq!(
        state
            .environment_profile_delete(
                "project",
                "editor",
                "Staging",
                Path::new("."),
                &editor.revision,
            )
            .unwrap_err()
            .code,
        "environment_profile_in_use"
    );
    assert_eq!(
        state.environment_profile_names("project", "peer").unwrap(),
        ["Default", "Staging"]
    );
    assert_eq!(
        state
            .instance_environment_profile("project", "peer")
            .unwrap()
            .as_deref(),
        Some("Staging")
    );
}

#[test]
fn delete_profile_rejects_reserved_default_and_requires_an_unlocked_vault() {
    let temp = TempDir::new();
    let (state, _, _) = new_profile_state(&temp);
    state
        .vault_unlock("synthetic test passphrase".into())
        .unwrap();
    state
        .environment_profile_create("project", "server", "Staging")
        .unwrap();
    let editor = state
        .environment_profile_editor("project", "server", "Staging")
        .unwrap();
    for name in ["Default", "default"] {
        assert_eq!(
            state
                .environment_profile_delete(
                    "project",
                    "server",
                    name,
                    Path::new("working"),
                    &editor.revision,
                )
                .unwrap_err()
                .code,
            "invalid_request"
        );
    }

    state.vault_lock().unwrap();
    assert_eq!(
        state
            .environment_profile_delete(
                "project",
                "server",
                "Staging",
                Path::new("working"),
                &editor.revision,
            )
            .unwrap_err()
            .code,
        "vault_locked"
    );
    assert_eq!(
        state
            .environment_profile_names("project", "server")
            .unwrap(),
        ["Default", "Staging"]
    );
}

#[test]
fn delete_profile_rejects_confirmation_from_a_previous_working_folder() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    let original_folder = Path::new("original");
    let new_folder = Path::new("new");
    let mut saved = project(
        "project",
        temp.0.clone(),
        vec![
            instance("editor", original_folder.into()),
            instance("original-peer", original_folder.into()),
            instance("new-peer", new_folder.into()),
        ],
    );
    let passphrase = "synthetic test passphrase";
    let mut store = ProjectStore::open(store_path.clone());
    store.add_metadata(&saved).unwrap();
    store.unlock_for_desktop(passphrase.into()).unwrap();
    for (folder, key) in [(original_folder, "ORIGINAL_KEY"), (new_folder, "NEW_KEY")] {
        store
            .create_environment_profile_with_entries(
                &saved.id,
                folder,
                "Staging",
                &[EnvironmentChange::Set {
                    key: key.into(),
                    value: "synthetic".into(),
                }],
            )
            .unwrap();
    }
    let state = AppState::open(store_path.clone());
    state.vault_unlock(passphrase.into()).unwrap();
    let confirmed_folder = state
        .instance_settings_get("project", "editor")
        .unwrap()
        .working_directory;
    assert_eq!(confirmed_folder, original_folder);
    let editor = state
        .environment_profile_editor("project", "editor", "Staging")
        .expect("load keys and delete confirmation from the instance's saved folder");
    assert_eq!(editor.keys, ["ORIGINAL_KEY"]);
    assert_eq!(editor.working_dir, confirmed_folder);
    assert!(!editor.revision.is_empty());
    saved.instances[0].working_dir = new_folder.into();
    store.update_metadata(&saved).unwrap();
    let before_delete = fs::read(&store_path).unwrap();

    let result = state.environment_profile_delete(
        "project",
        "editor",
        "Staging",
        &confirmed_folder,
        &editor.revision,
    );

    assert_eq!(result.unwrap_err().code, "environment_profile_stale");
    assert!(
        fs::read(&store_path).is_ok_and(|bytes| bytes == before_delete),
        "stale confirmation must not modify either profile or project metadata"
    );
    for (instance, key) in [("original-peer", "ORIGINAL_KEY"), ("editor", "NEW_KEY")] {
        assert_eq!(
            state
                .environment_profile_keys("project", instance, "Staging")
                .unwrap(),
            [key]
        );
    }
    let current_editor = state
        .environment_profile_editor("project", "editor", "Staging")
        .unwrap();
    assert_eq!(current_editor.keys, ["NEW_KEY"]);
    assert_eq!(current_editor.working_dir, new_folder);
    assert_ne!(current_editor.revision, editor.revision);
    assert_eq!(
        state
            .instance_settings_get("project", "editor")
            .unwrap()
            .working_directory,
        new_folder
    );
}

#[test]
fn delete_profile_clears_only_matching_legacy_launch_assignments() {
    let temp = TempDir::new();
    let store_path = temp.0.join("projects.json");
    let shared = Path::new("shared");
    let other = Path::new("other");
    let saved = project(
        "project",
        temp.0.clone(),
        vec![
            instance("editor", shared.into()),
            instance("peer", shared.into()),
            instance("other-profile", shared.into()),
            instance("other-folder", other.into()),
        ],
    );
    let assignments = ["Staging", "Staging", "Preview", "Staging"];
    let passphrase = "synthetic test passphrase";
    let mut store = ProjectStore::open(store_path.clone());
    store.add_metadata(&saved).unwrap();
    store.unlock_for_desktop(passphrase.into()).unwrap();
    for (folder, name) in [(shared, "Staging"), (shared, "Preview"), (other, "Staging")] {
        store
            .create_environment_profile(&saved.id, folder, name)
            .unwrap();
    }
    for (instance, name) in saved.instances.iter().zip(assignments) {
        store
            .set_environment_profile_selection(&saved.id, &instance.id, Some(name))
            .unwrap();
    }
    drop(store);

    let state = AppState::open(store_path.clone());
    state.vault_unlock(passphrase.into()).unwrap();
    let editor = state
        .environment_profile_editor("project", "editor", "Staging")
        .unwrap();
    state
        .environment_profile_delete("project", "editor", "Staging", shared, &editor.revision)
        .expect("legacy persisted assignments should be cleared with the profile");

    let reopened = ProjectStore::open(store_path);
    assert_eq!(
        reopened
            .environment_profile_names(&saved.id, shared)
            .unwrap(),
        ["Default", "Preview"]
    );
    assert_eq!(
        reopened
            .environment_profile_names(&saved.id, other)
            .unwrap(),
        ["Default", "Staging"]
    );
    for (instance, expected) in
        saved
            .instances
            .iter()
            .zip([None, None, Some("Preview"), Some("Staging")])
    {
        assert_eq!(
            reopened
                .environment_profile_selection(&saved.id, &instance.id)
                .unwrap()
                .as_deref(),
            expected,
            "unexpected persisted assignment for {}",
            instance.id
        );
    }
}
