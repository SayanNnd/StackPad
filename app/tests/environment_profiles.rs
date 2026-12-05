use std::{fs, path::PathBuf};

use stackpad_app::AppState;
use stackpad_core::{
    model::{Command, DetectedStack, Instance, InstanceId, Project, ProjectId},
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
