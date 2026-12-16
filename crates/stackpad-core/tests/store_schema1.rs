use stackpad_core::model::{Command, DetectedStack, Instance, InstanceId, Project, ProjectId};
use stackpad_core::store::ProjectStore;
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

static TEMP_FILE_ID: AtomicU64 = AtomicU64::new(0);

struct TempFile(PathBuf);

impl TempFile {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "stackpad-r7-{}-{}-{}.json",
            std::process::id(),
            TEMP_FILE_ID.fetch_add(1, Ordering::Relaxed),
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
fn missing_store_lists_empty_without_creating_file() {
    let path = TempFile::new();
    let store = ProjectStore::open(path.0.clone());
    assert!(store.list().unwrap().is_empty());
    assert!(!path.0.exists());
}

#[test]
fn reads_synthetic_schema1_metadata_and_redacts_vault_values() {
    let path = TempFile::new();
    let input = r#"{
      "schemaVersion":1,"vault":null,"projects":[
        {"metadata":{"id":"p-1","name":"Café","root":"C:/工作/应用","lastRun":1700000000,"instances":[
          {"id":"i-b","name":"第二","workingDir":"C:/工作/应用/二","stack":3,
           "executable":"pnpm.cmd","args":["run","dev"],"flags":["--host"],
           "manualUrl":null},
          {"id":"i-a","name":"First","workingDir":"C:/work/first","stack":1,
           "executable":"npm.cmd","args":["start"],"flags":[],
           "manualUrl":"http://localhost:3000"}
        ]},"environments":{}}
      ]
    }"#;
    fs::write(&path.0, input).unwrap();
    let before = fs::read(&path.0).unwrap();
    let store = ProjectStore::open(path.0.clone());
    let summaries = store.list().unwrap();
    assert_eq!(summaries.len(), 1);
    let project = &summaries[0].project;
    assert_eq!(project.id.as_str(), "p-1");
    assert_eq!(project.name, "Café");
    assert_eq!(project.root, PathBuf::from("C:/工作/应用"));
    assert_eq!(
        project
            .last_run
            .unwrap()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        1_700_000_000
    );
    assert_eq!(
        project
            .instances
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>(),
        ["i-b", "i-a"]
    );
    assert_eq!(project.instances[1].stack, DetectedStack::Node);
    assert!(project.instances.iter().all(|i| i.environment.is_empty()));
    assert!(
        summaries[0]
            .has_saved_overrides
            .values()
            .all(|saved| !saved)
    );

    // Metadata-only creation/listing must not require unlock or initialize the vault.
    let after_bytes = fs::read(&path.0).unwrap();
    assert_eq!(after_bytes, before);
    let after = String::from_utf8(after_bytes).unwrap();
    let json: serde_json::Value = serde_json::from_str(&after).unwrap();
    assert_eq!(json["schemaVersion"], 1);
    assert!(json["vault"].is_null());
    assert!(!after.contains("SECRET"));
}

#[test]
fn writes_schema1_metadata_and_lists_it_without_unlocking() {
    let path = TempFile::new();
    let expected: serde_json::Value = serde_json::from_str(
        r#"{"schemaVersion":1,"vault":null,"projects":[{"metadata":{
          "id":"p-1","name":"Café","root":"C:/工作/应用","lastRun":null,
          "instances":[
            {"id":"i-b","name":"第二","workingDir":"C:/工作/应用/二","stack":3,
             "executable":"pnpm.cmd","args":["run","dev"],"flags":["--host"],"manualUrl":null},
            {"id":"i-a","name":"First","workingDir":"C:/work/first","stack":2,
             "executable":"npm.cmd","args":["start"],"flags":[],"manualUrl":"http://localhost:3000"}
          ]},"environments":{}}]}"#,
    )
    .unwrap();
    let project = Project {
        id: ProjectId::new("p-1".into()).unwrap(),
        name: "Café".into(),
        root: "C:/工作/应用".into(),
        instances: vec![
            Instance {
                id: InstanceId::new("i-b".into()).unwrap(),
                name: "第二".into(),
                working_dir: "C:/工作/应用/二".into(),
                stack: DetectedStack::Expo,
                command: Command {
                    executable: "pnpm.cmd".into(),
                    args: vec!["run".into(), "dev".into()],
                },
                flags: vec!["--host".into()],
                environment: BTreeMap::new(),
                manual_url: None,
            },
            Instance {
                id: InstanceId::new("i-a".into()).unwrap(),
                name: "First".into(),
                working_dir: "C:/work/first".into(),
                stack: DetectedStack::Vite,
                command: Command {
                    executable: "npm.cmd".into(),
                    args: vec!["start".into()],
                },
                flags: vec![],
                environment: BTreeMap::new(),
                manual_url: Some("http://localhost:3000".into()),
            },
        ],
        last_run: None,
    };
    let mut store = ProjectStore::open(path.0.clone());
    store.add_metadata(&project).unwrap();
    let actual: serde_json::Value = serde_json::from_slice(&fs::read(&path.0).unwrap()).unwrap();
    assert_eq!(actual, expected);

    let summaries = store.list().unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].project.id.as_str(), "p-1");
    assert_eq!(summaries[0].project.name, "Café");
    assert_eq!(summaries[0].project.root, PathBuf::from("C:/工作/应用"));
    assert_eq!(
        summaries[0]
            .project
            .instances
            .iter()
            .map(|instance| instance.id.as_str())
            .collect::<Vec<_>>(),
        ["i-b", "i-a"]
    );
    assert_eq!(summaries[0].project.instances[1].stack, DetectedStack::Vite);
    assert!(
        summaries[0]
            .project
            .instances
            .iter()
            .all(|instance| instance.environment.is_empty())
    );
}

fn small_project(id: &str, last_run: Option<SystemTime>) -> Project {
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
            environment: BTreeMap::new(),
            manual_url: None,
        }],
        last_run,
    }
}

#[test]
fn malformed_cipher_record_rejects_metadata_write_without_leaking_or_rewriting() {
    let path = TempFile::new();
    let input = r#"{"schemaVersion":1,"vault":{"algorithm":"argon2id13","opslimit":2,
      "memlimit":67108864,"salt":"00112233445566778899aabbccddeeff",
      "verifier":{"nonce":"000000000000000000000000000000000000000000000000",
      "ciphertext":"0000000000000000000000000000000000000000000000000000000000000000"}},
      "projects":[{"metadata":{
      "id":"old","name":"old","root":"C:/old","lastRun":null,"instances":[
        {"id":"old-i","name":"old","workingDir":"C:/old","stack":1,
         "executable":"node.exe","args":[],"flags":[],"manualUrl":null}]},
      "environments":{"old-i":{"nonce":"NOT_A_NONCE","ciphertext":"SYNTHETIC_SECRET_MARKER",
      "unexpected":"synthetic"}}}]}"#;
    fs::write(&path.0, input).unwrap();
    let before = fs::read(&path.0).unwrap();
    let mut store = ProjectStore::open(path.0.clone());

    let error = store.add_metadata(&small_project("new", None)).unwrap_err();
    assert_eq!(error.to_string(), "project store operation failed");
    assert!(!error.to_string().contains("SYNTHETIC_SECRET_MARKER"));
    assert_eq!(fs::read(&path.0).unwrap(), before);
}

#[test]
fn locked_metadata_add_preserves_opaque_cipher_record_and_vault() {
    let path = TempFile::new();
    let nonce = "01".repeat(24);
    let ciphertext = "ab".repeat(32);
    let vault = serde_json::json!({
        "algorithm": "argon2id13",
        "opslimit": 2,
        "memlimit": 67108864u64,
        "salt": "00112233445566778899aabbccddeeff",
        "verifier": {
            "nonce": "000000000000000000000000000000000000000000000000",
            "ciphertext": "0000000000000000000000000000000000000000000000000000000000000000"
        }
    });
    let input = format!(
        r#"{{"schemaVersion":1,"vault":{},"projects":[{{"metadata":{{
          "id":"old","name":"old","root":"C:/old","lastRun":null,"instances":[
            {{"id":"old-i","name":"old","workingDir":"C:/old","stack":1,
             "executable":"node.exe","args":[],"flags":[],"manualUrl":null}}]}},
          "environments":{{"old-i":{{"nonce":"{nonce}","ciphertext":"{ciphertext}"}}}}}}]}}"#,
        vault
    );
    let original: serde_json::Value = serde_json::from_str(&input).unwrap();
    fs::write(&path.0, input).unwrap();
    let mut store = ProjectStore::open(path.0.clone());
    store.add_metadata(&small_project("new", None)).unwrap();
    let after: serde_json::Value = serde_json::from_slice(&fs::read(&path.0).unwrap()).unwrap();
    assert_eq!(after["vault"], original["vault"]);
    assert_eq!(
        after["projects"][0]["environments"]["old-i"],
        original["projects"][0]["environments"]["old-i"]
    );
    assert_eq!(after["projects"][1]["environments"], serde_json::json!({}));
}

#[test]
fn ciphertext_record_with_extra_field_is_rejected_without_rewrite_or_diagnostic_leak() {
    let path = TempFile::new();
    let input = format!(
        r#"{{"schemaVersion":1,"vault":{{"algorithm":"argon2id13","opslimit":2,
          "memlimit":67108864,"salt":"00112233445566778899aabbccddeeff",
          "verifier":{{"nonce":"{}","ciphertext":"{}"}}}},"projects":[{{
          "metadata":{{"id":"old","name":"old","root":"C:/old","lastRun":null,"instances":[
            {{"id":"old-i","name":"old","workingDir":"C:/old","stack":1,
             "executable":"node.exe","args":[],"flags":[],"manualUrl":null}}]}},
          "environments":{{"old-i":{{"nonce":"{}","ciphertext":"{}",
            "unexpected":"SYNTHETIC_EXTRA_MARKER"}}}}}}]}}"#,
        "00".repeat(24),
        "00".repeat(32),
        "01".repeat(24),
        "ab".repeat(32)
    );
    fs::write(&path.0, input).unwrap();
    let before = fs::read(&path.0).unwrap();
    let error = ProjectStore::open(path.0.clone())
        .add_metadata(&small_project("new", None))
        .unwrap_err();
    assert_eq!(error.to_string(), "project store operation failed");
    assert!(!error.to_string().contains("SYNTHETIC_EXTRA_MARKER"));
    assert_eq!(fs::read(&path.0).unwrap(), before);
}

#[test]
fn null_vault_with_valid_cipher_record_is_rejected_without_rewrite() {
    let path = TempFile::new();
    let input = format!(
        r#"{{"schemaVersion":1,"vault":null,"projects":[{{"metadata":{{
          "id":"old","name":"old","root":"C:/old","lastRun":null,"instances":[
            {{"id":"old-i","name":"old","workingDir":"C:/old","stack":1,
             "executable":"node.exe","args":[],"flags":[],"manualUrl":null}}]}},
          "environments":{{"old-i":{{"nonce":"{}","ciphertext":"{}"}}}}}}]}}"#,
        "01".repeat(24),
        "ab".repeat(32)
    );
    fs::write(&path.0, input).unwrap();
    let before = fs::read(&path.0).unwrap();
    let result = ProjectStore::open(path.0.clone()).list();
    assert!(result.is_err());
    assert_eq!(fs::read(&path.0).unwrap(), before);
}

#[test]
fn pre_epoch_metadata_timestamp_round_trips() {
    let path = TempFile::new();
    let timestamp = SystemTime::UNIX_EPOCH - std::time::Duration::from_secs(1);
    let mut store = ProjectStore::open(path.0.clone());
    store
        .add_metadata(&small_project("pre-epoch", Some(timestamp)))
        .unwrap();
    let summaries = store.list().unwrap();
    assert_eq!(summaries[0].project.last_run, Some(timestamp));
}

#[test]
fn fractional_timestamps_serialize_to_floor_epoch_seconds() {
    let path = TempFile::new();
    // Schema-1 lastRun uses whole epoch seconds; fractional values floor to that second.
    let positive = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_999);
    let mut store = ProjectStore::open(path.0.clone());
    store
        .add_metadata(&small_project("fractional", Some(positive)))
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path.0).unwrap()).unwrap();
    assert_eq!(json["projects"][0]["metadata"]["lastRun"], 1);

    let negative = SystemTime::UNIX_EPOCH - std::time::Duration::from_millis(1_001);
    let path = TempFile::new();
    let mut store = ProjectStore::open(path.0.clone());
    store
        .add_metadata(&small_project("negative-fractional", Some(negative)))
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path.0).unwrap()).unwrap();
    assert_eq!(json["projects"][0]["metadata"]["lastRun"], -2);
}

#[test]
fn oversized_store_read_is_rejected_without_rewrite() {
    const MAX_STORE_BYTES: usize = 64 * 1024 * 1024;
    let path = TempFile::new();
    let file = fs::File::create(&path.0).unwrap();
    file.set_len((MAX_STORE_BYTES + 1) as u64).unwrap();
    drop(file);
    let result = ProjectStore::open(path.0.clone()).list();
    assert!(result.is_err());
    assert_eq!(
        fs::metadata(&path.0).unwrap().len(),
        (MAX_STORE_BYTES + 1) as u64
    );
}

#[test]
fn ciphertext_at_schema1_hex_limit_is_accepted_and_one_byte_over_is_rejected() {
    const MAX_CIPHER_HEX_BYTES: usize = 32 * 1024 * 1024;
    for (cipher_len, accepted) in [
        (MAX_CIPHER_HEX_BYTES, true),
        (MAX_CIPHER_HEX_BYTES + 2, false),
    ] {
        let path = TempFile::new();
        let ciphertext = "a".repeat(cipher_len);
        let input = format!(
            r#"{{"schemaVersion":1,"vault":{{"algorithm":"argon2id13","opslimit":2,
              "memlimit":67108864,"salt":"00112233445566778899aabbccddeeff",
              "verifier":{{"nonce":"{}","ciphertext":"{}"}}}},"projects":[{{"metadata":{{
              "id":"p","name":"p","root":"C:/p","lastRun":null,"instances":[
                {{"id":"i","name":"i","workingDir":"C:/p","stack":1,
                 "executable":"node.exe","args":[],"flags":[],"manualUrl":null}}]}},
              "environments":{{"i":{{"nonce":"{}","ciphertext":"{}"}}}}}}]}}"#,
            "00".repeat(24),
            "00".repeat(32),
            "00".repeat(24),
            ciphertext
        );
        fs::write(&path.0, &input).unwrap();
        let result = ProjectStore::open(path.0.clone()).list();
        assert_eq!(result.is_ok(), accepted, "ciphertext length {cipher_len}");
        if !accepted {
            assert_eq!(fs::read(&path.0).unwrap(), input.as_bytes());
        }
    }
}

#[test]
fn out_of_system_time_schema_timestamp_errors_without_rewrite_or_panic() {
    let path = TempFile::new();
    let input = r#"{"schemaVersion":1,"vault":null,"projects":[{"metadata":{
      "id":"boundary","name":"boundary","root":"C:/boundary","lastRun":-9223372036854775808,
      "instances":[]},"environments":{}}]}"#;
    fs::write(&path.0, input).unwrap();
    let before = fs::read(&path.0).unwrap();
    let result = std::panic::catch_unwind(|| ProjectStore::open(path.0.clone()).list());
    assert!(
        result.is_ok(),
        "list panicked at the schema timestamp boundary"
    );
    assert!(result.unwrap().is_err());
    assert_eq!(fs::read(&path.0).unwrap(), before);
}
