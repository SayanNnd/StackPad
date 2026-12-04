use stackpad_core::model::{Command, DetectedStack, Instance, InstanceId, Project, ProjectId};
use stackpad_core::store::{EnvironmentChange, ProjectStore};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stackpad-environment-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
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

fn project() -> Project {
    let instance = |id: &str, environment: &[(&str, &str)]| Instance {
        id: InstanceId::new(id.into()).unwrap(),
        name: id.into(),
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
    };

    Project {
        id: ProjectId::new("environment-project".into()).unwrap(),
        name: "original metadata".into(),
        root: "C:/synthetic".into(),
        instances: vec![
            instance(
                "target",
                &[("KEEP", "synthetic-keep"), ("REMOVE", "synthetic-remove")],
            ),
            instance("sibling", &[("SIBLING", "synthetic-sibling")]),
        ],
        last_run: None,
    }
}

fn ids() -> (ProjectId, InstanceId) {
    (
        ProjectId::new("environment-project".into()).unwrap(),
        InstanceId::new("target".into()).unwrap(),
    )
}

#[test]
fn targeted_update_changes_only_selected_encrypted_environment_and_preserves_metadata() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-environment-passphrase").unwrap();
    store.add(&project()).unwrap();
    let before: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let sibling_ciphertext = before["projects"][0]["environments"]["sibling"].clone();

    let (project_id, instance_id) = ids();
    store
        .update_environment(
            &project_id,
            &instance_id,
            &[
                EnvironmentChange::Set {
                    key: "LITERAL".into(),
                    value: "equals=a=b".into(),
                },
                EnvironmentChange::Set {
                    key: "EMPTY".into(),
                    value: String::new(),
                },
                EnvironmentChange::Remove {
                    key: "REMOVE".into(),
                },
            ],
        )
        .unwrap();

    let after: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        after["projects"][0]["environments"]["sibling"],
        sibling_ciphertext
    );
    assert_eq!(
        after["projects"][0]["metadata"]["name"],
        "original metadata"
    );
    assert!(
        store
            .environment_value(&project_id, &instance_id, "KEEP")
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .environment_value(&project_id, &instance_id, "REMOVE")
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .environment_value(&project_id, &instance_id, "LITERAL")
            .unwrap()
            .as_deref()
            == Some("equals=a=b")
    );
    assert!(
        store
            .environment_value(&project_id, &instance_id, "EMPTY")
            .unwrap()
            .as_deref()
            == Some("")
    );
    assert!(
        store
            .environment_value(
                &project_id,
                &InstanceId::new("sibling".into()).unwrap(),
                "SIBLING"
            )
            .unwrap()
            .is_some()
    );
}

#[test]
fn targeted_environment_reads_and_updates_require_unlocked_vault() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-environment-passphrase").unwrap();
    store.add(&project()).unwrap();
    store.lock();
    let (project_id, instance_id) = ids();

    assert!(store.environment_names(&project_id, &instance_id).is_err());
    assert!(
        store
            .environment_value(&project_id, &instance_id, "KEEP")
            .is_err()
    );
    assert!(
        store
            .update_environment(
                &project_id,
                &instance_id,
                &[EnvironmentChange::Set {
                    key: "NEW".into(),
                    value: "synthetic-new".into(),
                }],
            )
            .is_err()
    );
}

#[test]
fn targeted_environment_list_returns_names_without_values() {
    let temp = TempDir::new();
    let mut store = ProjectStore::open(temp.file());
    store.unlock("synthetic-environment-passphrase").unwrap();
    store.add(&project()).unwrap();
    let (project_id, instance_id) = ids();

    let names = store.environment_names(&project_id, &instance_id).unwrap();
    assert!(names.contains(&"KEEP".to_owned()));
    assert!(names.contains(&"REMOVE".to_owned()));
    assert!(!names.iter().any(|name| name.contains("synthetic")));
}

#[test]
fn invalid_environment_changes_are_rejected_atomically() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic-environment-passphrase").unwrap();
    store.add(&project()).unwrap();
    let before = fs::read(&path).unwrap();
    let (project_id, instance_id) = ids();

    for changes in [
        vec![EnvironmentChange::Set {
            key: String::new(),
            value: "x".into(),
        }],
        vec![EnvironmentChange::Set {
            key: "HAS=EQUALS".into(),
            value: "x".into(),
        }],
        vec![EnvironmentChange::Set {
            key: "NUL_VALUE".into(),
            value: "x\0y".into(),
        }],
        vec![
            EnvironmentChange::Set {
                key: "DUPLICATE".into(),
                value: "first".into(),
            },
            EnvironmentChange::Remove {
                key: "duplicate".into(),
            },
        ],
    ] {
        assert!(
            store
                .update_environment(&project_id, &instance_id, &changes)
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(
            store
                .environment_value(&project_id, &instance_id, "KEEP")
                .unwrap()
                .is_some()
        );
    }
}

#[test]
fn explicit_vault_initialization_persists_configuration_without_metadata_changes() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    assert!(!store.vault_configured().unwrap());
    store.unlock("synthetic-environment-passphrase").unwrap();
    store.initialize_vault().unwrap();
    assert!(store.vault_configured().unwrap());

    let reopened = ProjectStore::open(path);
    assert!(reopened.vault_configured().unwrap());
    assert!(!reopened.is_unlocked());
}
