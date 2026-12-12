use std::{
    fs,
    path::{Path, PathBuf},
};

use stackpad_app::{AppState, DraftStack, InstanceDraft, ProjectDraft, detect_project};
use stackpad_core::{model::DetectedStack, store::ProjectStore};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        for _ in 0..100 {
            let path = std::env::temp_dir().join(format!(
                "stackpad-add-project-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create test directory: {error}"),
            }
        }
        panic!("could not allocate test directory")
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("tests/fixtures")
        .join(path)
}

#[test]
fn local_html_preview_opens_the_selected_index_once_without_saving() {
    let temp = TempDir::new();
    let folder = temp.path().join("site café 日本語");
    fs::create_dir(&folder).unwrap();
    let index = folder.join("index.html");
    fs::write(&index, "<!doctype html><title>Portfolio</title>").unwrap();
    let mut opened = Vec::new();

    stackpad_app::open_local_html_preview(&folder, |path| {
        opened.push(path.to_owned());
        Ok(())
    })
    .unwrap();

    assert_eq!(opened, [index]);
    assert!(!temp.path().join("projects.json").exists());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
}

#[test]
fn local_html_preview_rechecks_a_vanished_or_invalid_index() {
    let temp = TempDir::new();
    let index = temp.path().join("index.html");
    fs::write(&index, "<!doctype html>").unwrap();
    fs::remove_file(&index).unwrap();

    for state in ["vanished", "directory"] {
        if state == "directory" {
            fs::create_dir(&index).unwrap();
        }
        let error = stackpad_app::open_local_html_preview(temp.path(), |_| {
            panic!("must not open a {state} index")
        })
        .unwrap_err();

        assert_eq!(error.code, "static_preview_unavailable", "{state}");
    }
}

#[test]
fn local_html_preview_rejects_runnable_node_and_vite_with_an_index() {
    let temp = TempDir::new();
    let folder = temp.path();
    fs::write(folder.join("index.html"), "<!doctype html>").unwrap();
    for (stack, manifest) in [
        ("Node", r#"{"scripts":{"start":"node server.js"}}"#),
        (
            "Vite",
            r#"{"scripts":{"dev":"vite"},"devDependencies":{"vite":"^7.0.0"}}"#,
        ),
    ] {
        fs::write(folder.join("package.json"), manifest).unwrap();
        let error = stackpad_app::open_local_html_preview(folder, |_| {
            panic!("must not open a runnable {stack} project as local HTML")
        })
        .unwrap_err();

        assert_eq!(error.code, "static_preview_unavailable", "{stack}");
    }
}

fn app(temp: &TempDir) -> AppState {
    AppState::open(temp.path().join("projects.json"))
}

fn draft(folder: PathBuf, instances: Vec<InstanceDraft>) -> ProjectDraft {
    ProjectDraft { folder, instances }
}

fn instance(name: &str, working_dir: PathBuf, selected: bool) -> InstanceDraft {
    InstanceDraft {
        name: name.into(),
        working_dir,
        executable: "node".into(),
        args: vec!["server.js".into()],
        stack: DraftStack::Node,
        selected,
        edited_command: None,
    }
}

#[test]
fn missing_folder_and_no_selected_instances_are_reported_together() {
    let temp = TempDir::new();
    let error = app(&temp)
        .project_add(&draft(PathBuf::new(), vec![]))
        .unwrap_err();

    assert!(error.fields.contains_key("folder"));
    assert!(error.fields.contains_key("instances"));
}

#[test]
fn duplicate_trimmed_case_insensitive_names_report_both_rows_and_deselection_corrects() {
    let temp = TempDir::new();
    let folder = fixture("monorepo-front-back");
    let mut rows = detect_project(&folder).unwrap().instances;
    rows[0].name = "  Web ".into();
    rows[1].name = "web  ".into();
    let state = app(&temp);

    let error = state.project_add(&draft(folder.clone(), rows)).unwrap_err();
    assert!(error.fields.contains_key("0.name"));
    assert!(error.fields.contains_key("1.name"));

    let mut rows = detect_project(&folder).unwrap().instances;
    rows[0].name = "  Web ".into();
    rows[1].name = "web  ".into();
    rows[1].selected = false;
    state.project_add(&draft(folder, rows)).unwrap();
}

#[test]
fn blank_selected_row_fields_are_reported_by_row_and_field() {
    let temp = TempDir::new();
    let mut row = instance(" ", PathBuf::new(), true);
    row.executable.clear();
    let error = app(&temp)
        .project_add(&draft(fixture("monorepo-front-back"), vec![row]))
        .unwrap_err();

    assert!(error.fields.contains_key("0.name"));
    assert!(error.fields.contains_key("0.folder"));
    assert!(error.fields.contains_key("0.command"));
}

#[test]
fn distinct_names_can_share_folder_and_saved_project_has_distinct_ids() {
    let temp = TempDir::new();
    let folder = fixture("monorepo-front-back");
    let first = instance(" frontend ", folder.clone(), true);
    let second = instance("backend", folder.clone(), true);
    let state = app(&temp);

    let id1 = state
        .project_add(&draft(folder.clone(), vec![first, second]))
        .unwrap();
    let id2 = state
        .project_add(&draft(
            folder,
            vec![instance("worker", fixture("unknown"), true)],
        ))
        .unwrap();

    assert!(!id1.is_empty());
    assert!(!id2.is_empty());
    assert_ne!(id1, id2);
    let snapshot = state.projects_list().unwrap();
    assert_eq!(snapshot.total_count, 2);
    let store = ProjectStore::open(temp.path().join("projects.json"));
    let saved = store.list().unwrap();
    let project = saved
        .iter()
        .find(|row| row.project.id.to_string() == id1)
        .unwrap();
    assert_eq!(project.project.instances[0].name, "frontend");
    assert_ne!(
        project.project.instances[0].id,
        project.project.instances[1].id
    );
    assert_eq!(
        project.project.instances[0].working_dir,
        project.project.instances[1].working_dir
    );
}

#[test]
fn selected_detected_rows_save_with_structured_edited_command_without_environment() {
    let temp = TempDir::new();
    let folder = fixture("monorepo-front-back");
    let mut rows = detect_project(&folder).unwrap().instances;
    let original_args = rows[1].args.clone();
    rows[0].selected = false;
    rows[1].edited_command = Some(r#"node "scripts/dev server.js" --watch"#.into());

    let state = app(&temp);
    let id = state.project_add(&draft(folder, rows)).unwrap();
    let listed = ProjectStore::open(temp.path().join("projects.json"))
        .list()
        .unwrap();
    let project = listed
        .iter()
        .find(|row| row.project.id.to_string() == id)
        .unwrap();

    assert_eq!(project.project.instances.len(), 1);
    let saved = &project.project.instances[0];
    assert_eq!(saved.name, "frontend");
    assert_eq!(saved.command.executable, PathBuf::from("node"));
    assert_eq!(saved.command.args, ["scripts/dev server.js", "--watch"]);
    assert_ne!(saved.command.args, original_args);
    assert!(saved.environment.is_empty());
    assert!(
        project
            .has_saved_overrides
            .values()
            .all(|overrides| !overrides)
    );
}

#[test]
fn edited_command_preserves_empty_argument_and_escaped_quotes() {
    let temp = TempDir::new();
    let folder = fixture("monorepo-front-back");
    let mut row = instance("server", folder.clone(), true);
    row.edited_command =
        Some(r#""C:\Program Files\node.exe" "" "say """hello""" today" --watch"#.into());

    let state = app(&temp);
    let id = state
        .project_add(&draft(folder, vec![row]))
        .expect("quoted command should parse");
    let listed = ProjectStore::open(temp.path().join("projects.json"))
        .list()
        .unwrap();
    let project = listed
        .iter()
        .find(|row| row.project.id.to_string() == id)
        .unwrap();
    let saved = &project.project.instances[0].command;

    assert_eq!(
        saved.executable,
        PathBuf::from(r"C:\Program Files\node.exe")
    );
    assert_eq!(saved.args, ["", r#"say "hello" today"#, "--watch"]);
}

#[test]
fn unedited_detected_command_arguments_are_preserved() {
    let temp = TempDir::new();
    let folder = fixture("monorepo-front-back");
    let rows = detect_project(&folder).unwrap().instances;
    let expected = rows[0].args.clone();

    let id = app(&temp).project_add(&draft(folder, rows)).unwrap();
    let listed = ProjectStore::open(temp.path().join("projects.json"))
        .list()
        .unwrap();
    let project = listed
        .iter()
        .find(|row| row.project.id.to_string() == id)
        .unwrap();

    assert_eq!(project.project.instances[0].command.args, expected);
}

#[test]
fn cargo_and_mixed_drafts_survive_controller_save_and_reopen() {
    let temp = TempDir::new();
    for fixture_name in ["cargo-single", "cargo-mixed"] {
        let folder = fixture(fixture_name);
        let mut detected = detect_project(&folder).unwrap();
        let cargo = detected
            .instances
            .iter()
            .find(|row| row.stack == DraftStack::Cargo)
            .unwrap();
        assert!(cargo.selected);
        assert_eq!(cargo.executable, PathBuf::from("cargo"));
        assert_eq!(
            cargo.args,
            vec![
                "run".to_string(),
                "--bin".to_string(),
                format!("fixture-{}", &fixture_name[6..])
            ]
        );
        assert_eq!(cargo.working_dir, folder);
        if fixture_name == "cargo-mixed" {
            assert!(
                detected
                    .instances
                    .iter()
                    .any(|row| row.stack == DraftStack::Node)
            );
            let mut manual = instance("manual", folder.clone(), true);
            manual.edited_command = Some(r#"node "manual server.js" --watch"#.into());
            detected.instances.push(manual);
        }
        let expected = detected.instances.clone();
        let id = app(&temp).project_add(&detected).unwrap();
        let reopened = app(&temp);
        assert!(reopened.projects_list().unwrap().total_count >= 1);
        let listed = ProjectStore::open(temp.path().join("projects.json"))
            .list()
            .unwrap();
        let saved = &listed
            .iter()
            .find(|row| row.project.id.to_string() == id)
            .unwrap()
            .project;
        assert_eq!(saved.instances.len(), expected.len());
        for row in &expected {
            let persisted = saved
                .instances
                .iter()
                .find(|item| item.name == row.name)
                .unwrap();
            assert_eq!(persisted.working_dir, row.working_dir);
            if row.name == "manual" {
                assert_eq!(persisted.command.executable, PathBuf::from("node"));
                assert_eq!(persisted.command.args, ["manual server.js", "--watch"]);
            } else {
                assert_eq!(persisted.command.executable, PathBuf::from(&row.executable));
                assert_eq!(persisted.command.args, row.args);
            }
            if row.stack == DraftStack::Cargo {
                assert_eq!(persisted.stack, DetectedStack::Cargo);
            }
        }
    }
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(temp.path().join("projects.json")).unwrap()).unwrap();
    assert!(json.to_string().contains("\"stack\":4"), "{json}");
}

#[test]
fn failed_validation_and_store_write_preserve_draft_and_existing_bytes() {
    let temp = TempDir::new();
    let folder = fixture("monorepo-front-back");
    let mut rows = detect_project(&folder).unwrap().instances;
    rows.iter_mut().for_each(|row| row.selected = false);
    let before = rows[1].args.clone();
    let store_path = temp.path().join("projects.json");
    let error = AppState::open(store_path.clone())
        .project_add(&draft(folder.clone(), rows))
        .unwrap_err();
    assert!(error.fields.contains_key("instances"));
    assert!(!store_path.exists());

    let original = b"unsupported existing store";
    fs::write(&store_path, original).unwrap();
    let valid = detect_project(&folder).unwrap();
    let args_before = valid.instances[0].args.clone();
    let error = AppState::open(store_path.clone())
        .project_add(&valid)
        .unwrap_err();
    assert!(!error.code.is_empty());
    assert_eq!(valid.instances[0].args, args_before);
    assert_eq!(fs::read(store_path).unwrap(), original);
    assert_eq!(before, detect_project(&folder).unwrap().instances[1].args);
}

#[test]
fn adding_instance_allows_same_folder_and_survives_reload() {
    let temp = TempDir::new();
    let folder = fixture("monorepo-front-back");
    let state = app(&temp);
    let project_id = state
        .project_add(&draft(
            folder.clone(),
            vec![instance("frontend", folder.clone(), true)],
        ))
        .unwrap();
    let original = ProjectStore::open(temp.path().join("projects.json"))
        .list()
        .unwrap()
        .remove(0)
        .project
        .instances[0]
        .id
        .clone();

    let added = state
        .project_instance_add(&project_id, &instance("backend", folder.clone(), true))
        .unwrap();
    assert_ne!(original, added);

    let reloaded = app(&temp).project_detail(&project_id).unwrap();
    assert_eq!(reloaded.instances.len(), 2);
    let saved = ProjectStore::open(temp.path().join("projects.json"))
        .list()
        .unwrap();
    assert_eq!(
        saved[0].project.instances[0].working_dir,
        saved[0].project.instances[1].working_dir
    );
}

#[test]
fn adding_custom_and_detected_drafts_validates_and_failure_changes_nothing() {
    let temp = TempDir::new();
    let folder = fixture("monorepo-front-back");
    let state = app(&temp);
    let project_id = state
        .project_add(&draft(
            folder.clone(),
            vec![instance("existing", folder.clone(), true)],
        ))
        .unwrap();
    let store_path = temp.path().join("projects.json");
    let before = fs::read(&store_path).unwrap();

    let mut invalid = instance(" ", folder.clone(), true);
    invalid.edited_command = Some("\"unterminated".into());
    let error = state
        .project_instance_add(&project_id, &invalid)
        .unwrap_err();
    assert!(error.fields.contains_key("name"));
    assert!(error.fields.contains_key("command"));
    assert_eq!(fs::read(&store_path).unwrap(), before);

    let mut detected = detect_project(&folder).unwrap().instances.remove(0);
    detected.name = "detected addition".into();
    state.project_instance_add(&project_id, &detected).unwrap();
    let mut custom = instance("custom addition", folder, true);
    custom.edited_command = Some(r#"node "custom server.js" --watch"#.into());
    state.project_instance_add(&project_id, &custom).unwrap();
    assert_eq!(
        state.project_detail(&project_id).unwrap().instances.len(),
        3
    );
}
