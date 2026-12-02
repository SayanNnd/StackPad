use serde_json::{Value, json};
use stackpad_core::store::{ProjectStore, StoreError};
use std::{fs, time::SystemTime};

struct TempFile(std::path::PathBuf);

impl TempFile {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "stackpad-r74-{}-{}.json",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn reads_fixed_schema1_vault_locked_and_unlocked() {
    const FIXTURE: &str = include_str!("fixtures/vault_schema1_reference.json");
    const PASSPHRASE: &str = "synthetic-r7-passphrase";
    let path = TempFile::new();
    fs::write(&path.0, FIXTURE).unwrap();
    let before = fs::read(&path.0).unwrap();
    let mut store = ProjectStore::open(path.0.clone());

    assert!(!store.is_unlocked());
    let summaries = store.list().unwrap();
    assert_eq!(summaries.len(), 1);
    let summary = &summaries[0];
    assert_eq!(summary.project.id.as_str(), "prøject-雪");
    assert_eq!(summary.project.instances[0].id.as_str(), "实例-é");
    assert!(summary.project.instances[0].environment.is_empty());
    assert_eq!(
        summary
            .has_saved_overrides
            .get(&summary.project.instances[0].id),
        Some(&true)
    );
    assert_eq!(fs::read(&path.0).unwrap(), before);

    assert!(store.unlock(PASSPHRASE).is_ok());
    assert!(store.is_unlocked());
    let projects = store.list_unlocked().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(
        projects[0].instances[0].environment.get("API_TOKEN"),
        Some(&"synthetic-not-a-secret".to_owned())
    );
    assert_eq!(
        projects[0].instances[0].environment.get("EMPTY"),
        Some(&String::new())
    );
    assert_eq!(fs::read(&path.0).unwrap(), before);
}

#[test]
fn fixed_schema1_verifier_rejects_wrong_passphrase_without_rewrite() {
    const FIXTURE: &str = include_str!("fixtures/vault_schema1_reference.json");
    let path = TempFile::new();
    fs::write(&path.0, FIXTURE).unwrap();
    let before = fs::read(&path.0).unwrap();
    let mut store = ProjectStore::open(path.0.clone());

    assert!(matches!(
        store.unlock("synthetic-wrong-passphrase"),
        Err(StoreError::VaultAuthenticationFailed)
    ));
    assert!(!store.is_unlocked());
    assert_eq!(fs::read(&path.0).unwrap(), before);
}

#[test]
fn unlocked_reader_rejects_changed_salt_without_rewriting_source() {
    const FIXTURE: &str = include_str!("fixtures/vault_schema1_reference.json");
    let path = TempFile::new();
    fs::write(&path.0, FIXTURE).unwrap();
    let mut store = ProjectStore::open(path.0.clone());
    store.unlock("synthetic-r7-passphrase").unwrap();

    let mut replaced: Value = serde_json::from_str(FIXTURE).unwrap();
    replaced["vault"]["salt"] = json!("ffeeddccbbaa99887766554433221100");
    let replaced = serde_json::to_vec(&replaced).unwrap();
    fs::write(&path.0, &replaced).unwrap();

    assert_eq!(fs::read(&path.0).unwrap(), replaced);
    assert!(matches!(
        store.list_unlocked(),
        Err(StoreError::VaultAuthenticationFailed)
    ));
}

#[test]
fn initialized_reader_rejects_replaced_null_vault_without_rewriting_source() {
    const FIXTURE: &str = include_str!("fixtures/vault_schema1_reference.json");
    let path = TempFile::new();
    fs::write(&path.0, FIXTURE).unwrap();
    let mut store = ProjectStore::open(path.0.clone());
    store.unlock("synthetic-r7-passphrase").unwrap();

    let mut replaced: Value = serde_json::from_str(FIXTURE).unwrap();
    replaced["vault"] = Value::Null;
    let replaced = serde_json::to_vec(&replaced).unwrap();
    fs::write(&path.0, &replaced).unwrap();

    assert_eq!(fs::read(&path.0).unwrap(), replaced);
    assert!(matches!(
        store.list_unlocked(),
        Err(StoreError::VaultAuthenticationFailed)
    ));
}
