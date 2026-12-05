use std::{
    fs,
    path::{Path, PathBuf},
};

use stackpad_app::AppState;
use stackpad_app::{EnvironmentFileChange, EnvironmentFileIntent, EnvironmentMigrationSource};
use stackpad_core::{
    model::{Command, DetectedStack, Instance, InstanceId, Project, ProjectId},
    store::ProjectStore,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-environment-file-save-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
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

fn setup(root: &std::path::Path) -> AppState {
    let working = root.join("instance");
    fs::create_dir(&working).unwrap();
    let project = Project {
        id: ProjectId::new("file-project".into()).unwrap(),
        name: "File project".into(),
        root: root.to_path_buf(),
        instances: vec![Instance {
            id: InstanceId::new("server".into()).unwrap(),
            name: "Server".into(),
            working_dir: PathBuf::from("instance"),
            stack: DetectedStack::Node,
            command: Command {
                executable: PathBuf::from("node"),
                args: Vec::new(),
            },
            flags: Vec::new(),
            environment: Default::default(),
            manual_url: None,
        }],
        last_run: None,
    };
    ProjectStore::open(root.join("projects.json"))
        .add_metadata(&project)
        .unwrap();
    AppState::open(root.join("projects.json"))
}

#[test]
fn migration_preserves_file_conflicts_and_writes_missing_keys_then_clears_only_source() {
    use stackpad_core::store::EnvironmentChange;

    let temp = TempDir::new();
    let state = setup(&temp.0);
    let file = temp.0.join("instance/.env");
    fs::write(&file, "CONFLICT=file-value\nKEEP=unchanged\n").unwrap();
    state
        .vault_unlock("synthetic migration passphrase".into())
        .unwrap();
    state
        .environment_profile_save(
            "file-project",
            "server",
            "Default",
            &[
                EnvironmentChange::Set {
                    key: "CONFLICT".into(),
                    value: "vault-conflict".into(),
                },
                EnvironmentChange::Set {
                    key: "MISSING".into(),
                    value: "synthetic-migrated-value".into(),
                },
            ],
        )
        .unwrap();
    state
        .environment_profile_create("file-project", "server", "Other")
        .unwrap();
    state
        .environment_profile_save(
            "file-project",
            "server",
            "Other",
            &[EnvironmentChange::Set {
                key: "OTHER_PROFILE".into(),
                value: "synthetic-other-profile".into(),
            }],
        )
        .unwrap();
    state
        .instance_environment_save(
            "file-project",
            "server",
            &[EnvironmentChange::Set {
                key: "INSTANCE_VALUE".into(),
                value: "synthetic-instance-value".into(),
            }],
        )
        .unwrap();

    let preview = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    state
        .environment_file_migrate(
            "file-project",
            "server",
            EnvironmentMigrationSource::EncryptedDefault,
            &preview.revision,
        )
        .unwrap();

    let contents = fs::read_to_string(&file).unwrap();
    assert!(
        contents.contains("CONFLICT=file-value"),
        "existing file value must win"
    );
    assert!(
        contents.contains("MISSING=synthetic-migrated-value"),
        "missing vault key must be written"
    );
    assert!(
        state
            .environment_profile_keys("file-project", "server", "Default")
            .unwrap()
            .is_empty(),
        "migrated default vault values must be cleared"
    );
    assert!(
        state
            .environment_profile_reveal("file-project", "server", "Other", "OTHER_PROFILE")
            .is_ok_and(|value| value == "synthetic-other-profile"),
        "other profile value must remain"
    );
    assert!(
        state
            .instance_environment_reveal("file-project", "server", "INSTANCE_VALUE")
            .unwrap()
            .as_str()
            == "synthetic-instance-value",
        "per-instance value must remain"
    );
}

#[test]
fn legacy_override_migration_clears_only_the_selected_instance_overrides() {
    use stackpad_core::store::EnvironmentChange;

    let temp = TempDir::new();
    let state = setup(&temp.0);
    let file = temp.0.join("instance/.env");
    state
        .vault_unlock("synthetic migration passphrase".into())
        .unwrap();
    state
        .instance_environment_save(
            "file-project",
            "server",
            &[EnvironmentChange::Set {
                key: "LEGACY_VALUE".into(),
                value: "synthetic-legacy-value".into(),
            }],
        )
        .unwrap();
    state
        .environment_profile_create("file-project", "server", "Other")
        .unwrap();
    state
        .environment_profile_save(
            "file-project",
            "server",
            "Other",
            &[EnvironmentChange::Set {
                key: "OTHER_PROFILE".into(),
                value: "synthetic-other-profile".into(),
            }],
        )
        .unwrap();
    let preview = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    state
        .environment_file_migrate(
            "file-project",
            "server",
            EnvironmentMigrationSource::LegacyOverrides,
            &preview.revision,
        )
        .unwrap();

    let contents = fs::read_to_string(&file).unwrap();
    assert!(
        contents.contains("LEGACY_VALUE=synthetic-legacy-value"),
        "legacy override must be written"
    );
    assert!(
        state
            .instance_environment_reveal("file-project", "server", "LEGACY_VALUE")
            .is_err(),
        "migrated instance override must be cleared"
    );
    assert!(
        state
            .environment_profile_reveal("file-project", "server", "Other", "OTHER_PROFILE")
            .is_ok_and(|value| value == "synthetic-other-profile"),
        "other named profile must remain"
    );
}

#[test]
fn migration_rejects_stale_and_locked_requests_without_mutating_file_or_source() {
    use stackpad_core::store::EnvironmentChange;

    let temp = TempDir::new();
    let state = setup(&temp.0);
    let file = temp.0.join("instance/.env");
    fs::write(&file, "KEEP=file-value\n").unwrap();
    state
        .vault_unlock("synthetic migration passphrase".into())
        .unwrap();
    state
        .environment_profile_save(
            "file-project",
            "server",
            "Default",
            &[EnvironmentChange::Set {
                key: "SECRET".into(),
                value: "synthetic-secret".into(),
            }],
        )
        .unwrap();
    let preview = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    fs::write(&file, "KEEP=external-value\n").unwrap();
    assert!(
        state
            .environment_file_migrate(
                "file-project",
                "server",
                EnvironmentMigrationSource::EncryptedDefault,
                &preview.revision,
            )
            .is_err()
    );
    assert!(
        fs::read_to_string(&file).is_ok_and(|contents| contents == "KEEP=external-value\n"),
        "stale migration must preserve externally changed file"
    );
    assert!(
        state
            .environment_profile_reveal("file-project", "server", "Default", "SECRET")
            .is_ok_and(|value| value == "synthetic-secret"),
        "stale migration must preserve vault source"
    );

    let current = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    state.vault_lock().unwrap();
    assert!(
        state
            .environment_file_migrate(
                "file-project",
                "server",
                EnvironmentMigrationSource::EncryptedDefault,
                &current.revision,
            )
            .is_err()
    );
    assert!(
        fs::read_to_string(&file).is_ok_and(|contents| contents == "KEEP=external-value\n"),
        "locked migration must leave file unchanged"
    );
    assert!(
        state
            .environment_profile_keys("file-project", "server", "Default")
            .is_err(),
        "vault values must remain inaccessible while locked"
    );
}

#[test]
fn draft_file_save_creates_explicit_values_without_saved_project_metadata() {
    let temp = TempDir::new();
    let working = temp.0.join("new/nested");
    fs::create_dir_all(&working).unwrap();
    fs::write(working.join(".env.example"), "TOKEN=replace-me\n").unwrap();
    let state = AppState::open(temp.0.join("projects.json"));

    let preview = state
        .draft_environment_file_preview(&temp.0, &working)
        .unwrap();
    assert_eq!(preview.path, working.join(".env"));
    assert!(!preview.exists);
    state
        .draft_environment_file_save(
            &temp.0,
            &working,
            EnvironmentFileIntent::Create,
            &preview.revision,
            &[EnvironmentFileChange::Set {
                key: "TOKEN".into(),
                value: "entered-value".into(),
            }],
        )
        .unwrap();

    let saved = fs::read_to_string(working.join(".env")).unwrap();
    assert_eq!(saved, "TOKEN=entered-value\n");
    assert_eq!(
        fs::read_to_string(working.join(".env.example")).unwrap(),
        "TOKEN=replace-me\n"
    );
}

#[test]
fn draft_file_save_rejects_stale_preview_without_overwriting_file() {
    let temp = TempDir::new();
    let working = temp.0.join("instance");
    fs::create_dir(&working).unwrap();
    let state = AppState::open(temp.0.join("projects.json"));
    let preview = state
        .draft_environment_file_preview(&temp.0, &working)
        .unwrap();
    fs::write(working.join(".env"), "TOKEN=external\n").unwrap();

    assert!(
        state
            .draft_environment_file_save(
                &temp.0,
                &working,
                EnvironmentFileIntent::Create,
                &preview.revision,
                &[EnvironmentFileChange::Set {
                    key: "TOKEN".into(),
                    value: "entered-value".into(),
                }],
            )
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(working.join(".env")).unwrap(),
        "TOKEN=external\n"
    );
}

#[test]
fn draft_file_save_rejects_empty_create_without_creating_env_file() {
    let temp = TempDir::new();
    let working = temp.0.join("instance");
    fs::create_dir(&working).unwrap();
    let state = AppState::open(temp.0.join("projects.json"));
    let preview = state
        .draft_environment_file_preview(&temp.0, &working)
        .unwrap();
    let file = working.join(".env");

    assert!(
        state
            .draft_environment_file_save(
                &temp.0,
                &working,
                EnvironmentFileIntent::Create,
                &preview.revision,
                &[],
            )
            .is_err(),
        "empty Create must be rejected"
    );
    assert!(!file.exists(), "empty Create must leave .env absent");
}

#[test]
fn draft_file_preview_rejects_working_directories_outside_root() {
    let temp = TempDir::new();
    let state = AppState::open(temp.0.join("projects.json"));
    let outside = TempDir::new();

    for working in [
        outside.0.clone(),
        temp.0.join("..").join(outside.0.file_name().unwrap()),
    ] {
        assert!(
            state
                .draft_environment_file_preview(Path::new(&temp.0), &working)
                .is_err(),
            "outside-root working directory must be rejected"
        );
    }
}

#[cfg(windows)]
#[test]
fn edit_replacement_preserves_protected_file_dacl() {
    use std::process::Command as ProcessCommand;

    let temp = TempDir::new();
    let state = setup(&temp.0);
    let file = temp.0.join("instance/.env");
    fs::write(&file, "TOKEN=old\n").unwrap();

    let sid = ProcessCommand::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .expect("whoami must run for protected-DACL test");
    assert!(sid.status.success(), "whoami must report current user SID");
    let sid = String::from_utf8(sid.stdout)
        .expect("whoami output must be UTF-8")
        .trim()
        .rsplit(',')
        .next()
        .map(|value| value.trim_matches('"').to_owned())
        .filter(|sid| sid.starts_with("S-"))
        .expect("whoami must return a numeric SID");
    let acl = ProcessCommand::new("icacls")
        .arg(&file)
        .args(["/grant:r"])
        .arg(format!("*{sid}:(F)"))
        .args(["/inheritance:r"])
        .output();
    assert!(
        acl.is_ok_and(|output| output.status.success()),
        "icacls must establish protected DACL"
    );
    let sibling = temp.0.join("instance/ordinary.txt");
    fs::write(&sibling, "ordinary").unwrap();
    let before = ProcessCommand::new("icacls")
        .arg(&file)
        .output()
        .expect("icacls must read protected file DACL");
    assert!(
        before.status.success(),
        "icacls must read protected file DACL"
    );
    let ordinary = ProcessCommand::new("icacls")
        .arg(&sibling)
        .output()
        .expect("icacls must read ordinary file DACL");
    assert!(
        ordinary.status.success(),
        "icacls must read ordinary file DACL"
    );
    assert!(
        before.stdout != ordinary.stdout,
        "protected file DACL must differ from ordinary sibling DACL"
    );

    let preview = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    state
        .environment_file_save(
            "file-project",
            "server",
            EnvironmentFileIntent::Edit,
            &preview.revision,
            &[EnvironmentFileChange::Set {
                key: "TOKEN".into(),
                value: "new".into(),
            }],
        )
        .unwrap();

    let after = ProcessCommand::new("icacls")
        .arg(&file)
        .output()
        .expect("icacls must reread edited file DACL");
    assert!(
        after.status.success(),
        "icacls must reread edited file DACL"
    );
    assert!(
        fs::read_to_string(file).unwrap() == "TOKEN=new\n",
        "Edit must update file contents"
    );
    assert!(
        after.stdout == before.stdout,
        "Edit must preserve the file DACL and inheritance protection; verify that icacls did not skip setup"
    );
}

#[test]
fn file_preview_uses_instance_folder_and_write_creates_only_if_absent() {
    let temp = TempDir::new();
    let state = setup(&temp.0);
    let file = temp.0.join("instance/.env");

    let preview = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    assert_eq!(preview.path, file);
    assert!(!preview.exists);
    state
        .environment_file_save(
            "file-project",
            "server",
            EnvironmentFileIntent::Create,
            &preview.revision,
            &[EnvironmentFileChange::Set {
                key: "TOKEN".into(),
                value: "synthetic-value".into(),
            }],
        )
        .unwrap();
    let created = fs::read_to_string(&file).unwrap();
    assert!(
        created.contains("TOKEN=synthetic-value"),
        "created key missing"
    );

    let current = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    assert!(
        state
            .environment_file_save(
                "file-project",
                "server",
                EnvironmentFileIntent::Create,
                &current.revision,
                &[EnvironmentFileChange::Set {
                    key: "TOKEN".into(),
                    value: "replacement".into(),
                }],
            )
            .is_err()
    );
    assert!(
        fs::read_to_string(file).unwrap() == created,
        "Create must not overwrite an existing file"
    );
}

#[test]
fn file_save_preserves_comments_and_unrelated_entries_and_rejects_stale_revision() {
    let temp = TempDir::new();
    let state = setup(&temp.0);
    let file = temp.0.join("instance/.env");
    fs::write(
        &file,
        "# keep this\nKEEP=unchanged\nALSO_KEEP=present\nTOKEN=old\n",
    )
    .unwrap();
    let preview = state
        .environment_file_preview("file-project", "server")
        .unwrap();

    fs::write(
        &file,
        "# changed outside StackPad\nKEEP=external\nTOKEN=old\n",
    )
    .unwrap();
    assert!(
        state
            .environment_file_save(
                "file-project",
                "server",
                EnvironmentFileIntent::Edit,
                &preview.revision,
                &[EnvironmentFileChange::Set {
                    key: "TOKEN".into(),
                    value: "new".into(),
                }],
            )
            .is_err()
    );
    assert!(
        fs::read_to_string(&file).unwrap()
            == "# changed outside StackPad\nKEEP=external\nTOKEN=old\n",
        "stale edit must leave externally changed file untouched"
    );

    let current = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    state
        .environment_file_save(
            "file-project",
            "server",
            EnvironmentFileIntent::Edit,
            &current.revision,
            &[EnvironmentFileChange::Set {
                key: "TOKEN".into(),
                value: "new".into(),
            }],
        )
        .unwrap();
    let saved = fs::read_to_string(file).unwrap();
    assert!(
        saved.contains("# changed outside StackPad"),
        "comment must survive"
    );
    assert!(
        saved.contains("KEEP=external"),
        "unrelated entry must survive"
    );
    assert!(saved.contains("TOKEN=new"), "edited entry missing");
}

#[test]
fn file_edit_preserves_export_prefix_inline_comment_crlf_and_unique_assignment() {
    let temp = TempDir::new();
    let state = setup(&temp.0);
    let file = temp.0.join("instance/.env");
    fs::write(
        &file,
        "KEEP=unchanged\r\n  export TOKEN = old-value # keep inline\r\nTAIL=text\r\n",
    )
    .unwrap();
    let preview = state
        .environment_file_preview("file-project", "server")
        .unwrap();

    state
        .environment_file_save(
            "file-project",
            "server",
            EnvironmentFileIntent::Edit,
            &preview.revision,
            &[EnvironmentFileChange::Set {
                key: "TOKEN".into(),
                value: "new-value".into(),
            }],
        )
        .unwrap();

    let saved = fs::read(&file).unwrap();
    assert!(
        saved == b"KEEP=unchanged\r\n  export TOKEN = new-value # keep inline\r\nTAIL=text\r\n",
        "edit must preserve exact assignment formatting, inline comment, CRLF, and unrelated text"
    );
    assert!(
        String::from_utf8_lossy(&saved)
            .lines()
            .filter(|line| line.contains("TOKEN"))
            .count()
            == 1,
        "edit must not create a duplicate assignment"
    );
}

#[test]
fn explicit_env_values_round_trip_through_default_reveal() {
    let temp = TempDir::new();
    let state = setup(&temp.0);
    let values = [
        ("SPACE_VALUE", "value with spaces"),
        ("HASH_VALUE", "value#literal"),
        ("DOLLAR_VALUE", "$literal"),
        ("BACKSLASH_VALUE", r"left\right"),
        ("QUOTE_VALUE", r#"value"quoted'"#),
    ];
    let preview = state
        .environment_file_preview("file-project", "server")
        .unwrap();

    state
        .environment_file_save(
            "file-project",
            "server",
            EnvironmentFileIntent::Create,
            &preview.revision,
            &values
                .iter()
                .map(|(key, value)| EnvironmentFileChange::Set {
                    key: (*key).into(),
                    value: (*value).into(),
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();

    for (key, expected) in values {
        assert!(
            state
                .default_environment_reveal("file-project", "server", key)
                .is_ok_and(|actual| actual == expected),
            "explicit file value must round-trip through reveal"
        );
    }
}

#[test]
fn appeared_after_absent_preview_and_invalid_payload_leave_file_unchanged() {
    let temp = TempDir::new();
    let state = setup(&temp.0);
    let file = temp.0.join("instance/.env");
    let absent = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    fs::write(&file, "OUTSIDE=preserve\n").unwrap();
    assert!(
        state
            .environment_file_save(
                "file-project",
                "server",
                EnvironmentFileIntent::Create,
                &absent.revision,
                &[EnvironmentFileChange::Set {
                    key: "TOKEN".into(),
                    value: "synthetic-value".into(),
                }],
            )
            .is_err()
    );
    assert!(
        fs::read_to_string(&file).unwrap() == "OUTSIDE=preserve\n",
        "Create must leave a file that appeared after preview unchanged"
    );

    let current = state
        .environment_file_preview("file-project", "server")
        .unwrap();
    assert!(
        state
            .environment_file_save(
                "file-project",
                "server",
                EnvironmentFileIntent::Edit,
                &current.revision,
                &[EnvironmentFileChange::Set {
                    key: "TOKEN".into(),
                    value: String::new(),
                }],
            )
            .is_err()
    );
    assert!(
        fs::read_to_string(file).unwrap() == "OUTSIDE=preserve\n",
        "invalid payload must leave file unchanged"
    );
}
