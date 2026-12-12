use stackpad_core::model::{Command, DetectedStack, Instance, InstanceId, Project, ProjectId};
use stackpad_core::store::{
    EnvironmentChange, EnvironmentProfileDeletion, ProjectStore, StoreError,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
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

fn assert_waits_for_write_lock<T: Send>(
    write: impl FnOnce() -> T + Send,
    release: impl FnOnce(),
    operation: &str,
) -> T {
    use std::{sync::mpsc, thread, time::Duration};

    thread::scope(|scope| {
        let (started_tx, started_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let writer = scope.spawn(move || {
            started_tx.send(()).unwrap();
            let result = write();
            let _ = done_tx.send(());
            result
        });
        let started = started_rx.recv_timeout(Duration::from_secs(10));
        let while_locked = done_rx.recv_timeout(Duration::from_millis(500));
        release();
        let after_release = if matches!(while_locked, Err(mpsc::RecvTimeoutError::Timeout)) {
            done_rx.recv_timeout(Duration::from_secs(10))
        } else {
            Ok(())
        };
        let result = writer.join().unwrap();
        started.expect("writer did not start");
        assert!(
            matches!(while_locked, Err(mpsc::RecvTimeoutError::Timeout)),
            "{operation} must wait while an independent handle holds the sibling lock"
        );
        after_release.expect("writer did not complete within the timeout after lock release");
        result
    })
}

#[test]
fn store_write_lock_covers_profile_deletion_and_releases_on_return() {
    use std::fs::OpenOptions;

    let temp = TempDir::new();
    let lock_path = temp.0.join("projects.json.lock");
    let open_probe = || {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap()
    };
    // Supply the sibling so a missing lock fails on contention, not file setup.
    fs::File::create(&lock_path).unwrap();
    let mut store = ProjectStore::open(temp.file());
    store.unlock("synthetic environment passphrase").unwrap();
    store.add(&project()).unwrap();
    let (project_id, instance_id) = ids();
    let folder = Path::new("C:/synthetic");
    let name = "Staging";
    store
        .create_environment_profile(&project_id, folder, name)
        .unwrap();

    let editor = store
        .environment_profile_editor(&project_id, &instance_id, name)
        .unwrap();
    let holder = open_probe();
    holder.lock().unwrap();
    let deleted = assert_waits_for_write_lock(
        || {
            store.delete_environment_profile(
                &project_id,
                &instance_id,
                name,
                folder,
                &editor.revision,
                &[],
            )
        },
        || drop(holder),
        "profile deletion",
    )
    .unwrap();
    assert!(matches!(deleted, EnvironmentProfileDeletion::Deleted));
    assert!(
        open_probe().try_lock().is_ok(),
        "the sibling must remain and be lockable after successful deletion"
    );

    assert!(matches!(
        store.delete_environment_profile(
            &project_id,
            &instance_id,
            name,
            folder,
            &editor.revision,
            std::slice::from_ref(&instance_id),
        ),
        Err(StoreError::NotFound)
    ));
    assert!(
        open_probe().try_lock().is_ok(),
        "the sibling must remain and be lockable after a failed deletion"
    );
}

const LOCK_HOLDER_PATH: &str = "STACKPAD_TEST_WRITE_LOCK_HOLDER_PATH";

#[test]
fn store_write_lock_external_holder() {
    use std::io::{Read, Write};

    let Some(path) = std::env::var_os(LOCK_HOLDER_PATH) else {
        return;
    };
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    lock.lock().unwrap();
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "store write lock acquired").unwrap();
    stdout.flush().unwrap();
    // The parent terminates this process; EOF also releases the lock if it exits.
    let _ = std::io::stdin().read_exact(&mut [0]);
}

#[test]
fn store_write_lock_blocks_metadata_writer_until_external_holder_dies() {
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
        sync::mpsc,
        thread,
        time::Duration,
    };

    struct LockHolder(Child);

    impl Drop for LockHolder {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let timeout = Duration::from_secs(10);
    let temp = TempDir::new();
    let lock_path = temp.0.join("projects.json.lock");
    fs::File::create(&lock_path).unwrap();
    let mut holder = LockHolder(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "store_write_lock_external_holder", "--nocapture"])
            .env(LOCK_HOLDER_PATH, &lock_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = holder.0.stdout.take().unwrap();
    let (ready_tx, ready_rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line.unwrap() == "store write lock acquired" {
                let _ = ready_tx.send(());
                break;
            }
        }
    });
    if let Err(error) = ready_rx.recv_timeout(timeout) {
        drop(holder);
        reader.join().unwrap();
        panic!("external holder did not acquire the sibling lock: {error}");
    }
    reader.join().unwrap();

    let path = temp.file();
    let mut project = project();
    for instance in &mut project.instances {
        instance.environment.clear();
    }
    assert_waits_for_write_lock(
        || ProjectStore::open(path).add_metadata(&project),
        || drop(holder),
        "add_metadata",
    )
    .unwrap();
}

#[cfg(windows)]
#[test]
fn trailing_dot_store_path_uses_the_same_write_lock() {
    let temp = TempDir::new();
    let path = temp.file();
    let alias = path.with_file_name("projects.json.");
    let mut saved = project();
    for instance in &mut saved.instances {
        instance.environment.clear();
    }
    ProjectStore::open(path.clone())
        .add_metadata(&saved)
        .unwrap();
    let mut writer = ProjectStore::open(alias.clone());
    assert_eq!(writer.list().unwrap()[0].project.id, saved.id);
    let holder = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(temp.0.join("projects.json.lock"))
        .unwrap();
    holder.lock().unwrap();
    saved.name = "updated through alias".into();

    assert_waits_for_write_lock(
        || writer.update_metadata(&saved),
        || drop(holder),
        "metadata update through a trailing-dot alias",
    )
    .unwrap();
    assert_eq!(
        ProjectStore::open(path).list().unwrap()[0].project.name,
        saved.name
    );
}

#[test]
#[cfg(windows)]
fn short_store_filename_uses_the_same_write_lock() {
    use std::os::windows::process::CommandExt;

    let temp = TempDir::new();
    let path = temp.0.join("StackPad Vault Filename.json");
    let mut saved = project();
    for instance in &mut saved.instances {
        instance.environment.clear();
    }
    ProjectStore::open(path.clone())
        .add_metadata(&saved)
        .unwrap();

    let short_name = std::process::Command::new("cmd.exe")
        .current_dir(&temp.0)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .raw_arg(r#"/d /c for %I in ("StackPad Vault Filename.json") do @echo %~snxI"#)
        .output()
        .unwrap();
    assert!(short_name.status.success(), "could not query the 8.3 alias");
    let short_name = std::str::from_utf8(&short_name.stdout).unwrap().trim();
    // With 8.3 name creation disabled, cmd returns the original name.
    let alias = path.with_file_name(short_name);
    assert_eq!(alias.canonicalize().unwrap(), path.canonicalize().unwrap());
    let mut writer = ProjectStore::open(alias);
    assert_eq!(writer.list().unwrap()[0].project.id, saved.id);

    let holder = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path.with_file_name("StackPad Vault Filename.json.lock"))
        .unwrap();
    holder.lock().unwrap();
    saved.name = "updated through short filename".into();
    assert_waits_for_write_lock(
        || writer.update_metadata(&saved),
        || drop(holder),
        "metadata update through the available filename",
    )
    .unwrap();
    assert_eq!(
        ProjectStore::open(path).list().unwrap()[0].project.name,
        saved.name
    );
}

#[test]
fn lazy_profile_creation_entries_can_write_metadata_to_the_same_store() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic environment passphrase").unwrap();
    store.add(&project()).unwrap();
    let mut writer = ProjectStore::open(path);
    let mut saved = writer.list().unwrap().remove(0).project;
    saved.name = "written during entry iteration".into();
    let lock_path = temp.0.join("projects.json.lock");
    let change = EnvironmentChange::Set {
        key: "PROFILE_KEY".into(),
        value: "synthetic".into(),
    };
    let entries = std::iter::once_with(|| {
        let probe = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(lock_path)
            .unwrap();
        assert!(
            probe.try_lock().is_ok(),
            "entry iteration held the store lock; a nested metadata write would deadlock"
        );
        drop(probe);
        writer.update_metadata(&saved).unwrap();
        &change
    });
    let (project_id, _) = ids();
    let folder = Path::new("C:/synthetic");
    store
        .create_environment_profile_with_entries(&project_id, folder, "Staging", entries)
        .unwrap();

    assert_eq!(writer.list().unwrap()[0].project.name, saved.name);
    assert_eq!(
        store
            .environment_profile_keys(&project_id, folder, "Staging")
            .unwrap(),
        ["PROFILE_KEY"]
    );
}

#[test]
fn conditional_instance_metadata_update_preserves_sibling_edits_and_additions() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    let mut saved = project();
    for instance in &mut saved.instances {
        instance.environment.clear();
    }
    store.add_metadata(&saved).unwrap();
    let previous = saved.instances[0].clone();
    let mut updated = previous.clone();
    updated.name = "edited target".into();
    let mut sibling_writer = ProjectStore::open(path);
    saved.instances[1].name = "edited sibling".into();
    sibling_writer.update_metadata(&saved).unwrap();
    let mut added = saved.instances[1].clone();
    added.id = InstanceId::new("added".into()).unwrap();
    added.name = "added sibling".into();
    sibling_writer
        .add_instance_metadata(&saved.id, &added)
        .unwrap();

    assert!(
        store
            .update_instance_metadata_if_current(&saved.id, &previous, &updated)
            .unwrap(),
        "unrelated edits must not invalidate expected metadata"
    );
    let actual = sibling_writer.list().unwrap().remove(0).project;
    assert_eq!(
        actual.instances,
        [updated, saved.instances[1].clone(), added]
    );
}

#[test]
fn conditional_instance_metadata_update_rejects_stale_target() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    let mut saved = project();
    for instance in &mut saved.instances {
        instance.environment.clear();
    }
    store.add_metadata(&saved).unwrap();
    let previous = saved.instances[0].clone();
    let mut updated = previous.clone();
    updated.name = "stale settings edit".into();
    saved.instances[0].working_dir = "C:/new-folder".into();
    ProjectStore::open(path.clone())
        .update_metadata(&saved)
        .unwrap();
    let before = fs::read(&path).unwrap();

    assert!(
        !store
            .update_instance_metadata_if_current(&saved.id, &previous, &updated)
            .unwrap()
    );
    assert!(
        fs::read(&path).unwrap() == before,
        "stale target metadata must leave the newer store bytes intact"
    );

    let current = &saved.instances[0];
    updated.working_dir = current.working_dir.clone();
    assert!(
        store
            .update_instance_metadata_if_current(&saved.id, current, &updated)
            .unwrap(),
        "retrying with current target metadata should succeed"
    );
    assert_eq!(store.list().unwrap()[0].project.instances[0], updated);
}

#[test]
fn editor_revision_rejects_recreated_and_value_only_changed_profiles() {
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    store.unlock("synthetic environment passphrase").unwrap();
    store.add(&project()).unwrap();
    let (project_id, instance_id) = ids();
    let folder = Path::new("C:/synthetic");
    let name = "Staging";
    let entries = [EnvironmentChange::Set {
        key: "PROFILE_KEY".into(),
        value: "synthetic before".into(),
    }];
    store
        .create_environment_profile_with_entries(&project_id, folder, name, &entries)
        .unwrap();
    let original = store
        .environment_profile_editor(&project_id, &instance_id, name)
        .expect("existing named profile must return keys, saved folder and revision");
    assert_eq!(original.keys, ["PROFILE_KEY"]);
    assert_eq!(original.working_dir, folder);
    assert!(!original.revision.is_empty());
    assert!(matches!(
        store
            .delete_environment_profile(
                &project_id,
                &instance_id,
                name,
                &original.working_dir,
                &original.revision,
                &[],
            )
            .unwrap(),
        EnvironmentProfileDeletion::Deleted
    ));
    store
        .create_environment_profile_with_entries(&project_id, folder, name, &entries)
        .unwrap();

    let assert_stale = |store: &mut ProjectStore, revision: &str| {
        let before = fs::read(&path).unwrap();
        assert!(matches!(
            store
                .delete_environment_profile(&project_id, &instance_id, name, folder, revision, &[])
                .unwrap(),
            EnvironmentProfileDeletion::Stale
        ));
        assert!(
            fs::read(&path).unwrap() == before,
            "stale delete must preserve the newer vault bytes"
        );
    };
    let recreated = store
        .environment_profile_editor(&project_id, &instance_id, name)
        .unwrap();
    assert_eq!(recreated.keys, original.keys);
    assert_eq!(recreated.working_dir, original.working_dir);
    assert_stale(&mut store, &original.revision);

    store
        .update_environment_profile(
            &project_id,
            folder,
            name,
            &[EnvironmentChange::Set {
                key: "PROFILE_KEY".into(),
                value: "synthetic after".into(),
            }],
        )
        .unwrap();
    let rewritten = store
        .environment_profile_editor(&project_id, &instance_id, name)
        .unwrap();
    assert_eq!(rewritten.keys, recreated.keys);
    assert_eq!(rewritten.working_dir, recreated.working_dir);
    assert_stale(&mut store, &recreated.revision);
    assert!(matches!(
        store
            .delete_environment_profile(
                &project_id,
                &instance_id,
                name,
                &rewritten.working_dir,
                &rewritten.revision,
                &[],
            )
            .unwrap(),
        EnvironmentProfileDeletion::Deleted
    ));
}

#[test]
fn deleted_profile_cannot_be_launched_from_a_copied_session_selection() {
    let temp = TempDir::new();
    let mut store = ProjectStore::open(temp.file());
    store.unlock("synthetic environment passphrase").unwrap();
    store.add(&project()).unwrap();
    let (project_id, instance_id) = ids();
    let folder = Path::new("C:/synthetic");
    let name = "Staging";
    store
        .create_environment_profile_with_entries(
            &project_id,
            folder,
            name,
            &[EnvironmentChange::Set {
                key: "PROFILE_ONLY".into(),
                value: "synthetic".into(),
            }],
        )
        .unwrap();
    let copied_selection = Some(Some(name));
    let resolve = |selection| {
        store.resolve_launch_instance_with_profile(&project_id, &instance_id, selection)
    };
    assert!(
        resolve(copied_selection)
            .is_ok_and(|instance| instance.environment.contains_key("PROFILE_ONLY"))
    );
    let unaffected_selections = [Some(Some("Default")), Some(None), None];
    let keys = |instance: Instance| instance.environment.into_keys().collect::<Vec<_>>();
    let before = unaffected_selections.map(|selection| keys(resolve(selection).unwrap()));

    let editor = store
        .environment_profile_editor(&project_id, &instance_id, name)
        .unwrap();
    assert!(matches!(
        store
            .delete_environment_profile(
                &project_id,
                &instance_id,
                name,
                folder,
                &editor.revision,
                &[]
            )
            .unwrap(),
        EnvironmentProfileDeletion::Deleted
    ));

    assert!(
        matches!(
            store.resolve_launch_instance_with_profile(&project_id, &instance_id, copied_selection),
            Err(StoreError::NotFound)
        ),
        "an explicit named selection copied before deletion must fail to launch"
    );
    let after = unaffected_selections.map(|selection| {
        keys(
            store
                .resolve_launch_instance_with_profile(&project_id, &instance_id, selection)
                .unwrap(),
        )
    });
    assert_eq!(
        after, before,
        "Default and no-profile launches still resolve"
    );
}

#[test]
fn oversized_profile_replacement_preserves_readable_vault_bytes() {
    const STORE_LIMIT: usize = 64 * 1024 * 1024;
    let temp = TempDir::new();
    let path = temp.file();
    let mut store = ProjectStore::open(path.clone());
    let passphrase = "synthetic environment passphrase";
    store.unlock(passphrase).unwrap();
    store.add(&project()).unwrap();

    // Pad an ignored JSON field rather than generating a large secret. Unlike
    // whitespace padding, the field is retained when the store is serialized.
    let mut original = fs::read(&path).unwrap();
    assert_eq!(original.pop(), Some(b'}'));
    original.extend_from_slice(b",\"synthetic_padding\":\"");
    original.resize(STORE_LIMIT - 32 - 2, b'x');
    original.extend_from_slice(b"\"}");
    fs::write(&path, &original).unwrap();

    let (project_id, instance_id) = ids();
    let folder = std::path::Path::new("C:/synthetic");
    assert!(
        store
            .environment_value(&project_id, &instance_id, "KEEP")
            .is_ok_and(|value| value.is_some())
    );
    let result = store.create_environment_profile_with_entries(
        &project_id,
        folder,
        "Additional",
        &[EnvironmentChange::Set {
            key: "TOKEN".into(),
            value: "synthetic new value".into(),
        }],
    );
    assert!(
        result.is_err(),
        "a replacement larger than 64 MiB must fail"
    );
    assert!(
        fs::read(&path).is_ok_and(|bytes| bytes == original),
        "failed replacement must leave the existing vault byte-identical"
    );
    let mut reopened = ProjectStore::open(path);
    reopened.unlock(passphrase).unwrap();
    assert!(
        reopened
            .environment_value(&project_id, &instance_id, "KEEP")
            .is_ok_and(|value| value.as_deref() == Some("synthetic-keep"))
    );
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
