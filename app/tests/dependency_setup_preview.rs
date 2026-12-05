use std::{
    fs,
    path::{Path, PathBuf},
};

use stackpad_app::{AppState, DependencySetupStep, DraftStack, InstanceDraft, ProjectDraft};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-dependency-preview-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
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

fn instance(name: &str, folder: &Path, stack: DraftStack, selected: bool) -> InstanceDraft {
    InstanceDraft {
        name: name.into(),
        working_dir: folder.into(),
        executable: "npm".into(),
        args: vec!["run".into(), "dev".into()],
        stack,
        selected,
        edited_command: None,
    }
}

fn draft(folder: &Path, instances: Vec<InstanceDraft>) -> ProjectDraft {
    ProjectDraft {
        folder: folder.into(),
        instances,
    }
}

fn app(temp: &TempDir) -> AppState {
    AppState::open(temp.path().join("store.json"))
}

fn package(folder: &Path, content: &str) {
    fs::create_dir_all(folder).unwrap();
    fs::write(folder.join("package.json"), content).unwrap();
}

fn snapshot(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut dirs = vec![folder.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                dirs.push(entry.path());
            } else {
                files.push((entry.path(), fs::read(entry.path()).unwrap()));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

fn assert_step(
    step: &DependencySetupStep,
    folder: &Path,
    executable: &str,
    args: &[&str],
    lock: bool,
) {
    assert_eq!(step.working_dir, folder);
    assert_eq!(step.executable, PathBuf::from(executable));
    assert_eq!(step.args, args);
    assert_eq!(step.may_create_lockfile, lock);
}

#[test]
fn selected_missing_node_vite_and_expo_produce_one_regular_install_each() {
    let temp = TempDir::new();
    let root = temp.path();
    let mut rows = Vec::new();
    for (name, stack) in [
        ("node", DraftStack::Node),
        ("vite", DraftStack::Vite),
        ("expo", DraftStack::Expo),
    ] {
        let folder = root.join(name);
        package(
            &folder,
            r#"{"dependencies":{"vite":"*"},"scripts":{"dev":"vite"}}"#,
        );
        rows.push(instance(name, &folder, stack, true));
    }
    let preview = app(&temp)
        .dependency_setup_preview(&draft(root, rows))
        .unwrap();

    assert_eq!(preview.len(), 3);
    for (step, name) in preview.iter().zip(["node", "vite", "expo"]) {
        assert_step(step, &root.join(name), "npm", &["install"], true);
    }
}

#[test]
fn scripts_without_dependency_declarations_do_not_schedule_an_install() {
    let temp = TempDir::new();
    let root = temp.path();
    let folder = root.join("scripts-only");
    package(&folder, r#"{"scripts":{"dev":"node server.js"}}"#);

    let preview = app(&temp)
        .dependency_setup_preview(&draft(
            root,
            vec![instance("scripts-only", &folder, DraftStack::Node, true)],
        ))
        .unwrap();

    assert!(preview.is_empty());
}

#[test]
fn deselected_cargo_and_installed_projects_are_ignored() {
    let temp = TempDir::new();
    let root = temp.path();
    let deselected = root.join("deselected");
    let cargo = root.join("cargo");
    let installed = root.join("installed");
    for folder in [&deselected, &cargo, &installed] {
        package(
            folder,
            r#"{"dependencies":{"vite":"*"},"scripts":{"dev":"vite"}}"#,
        );
    }
    let installed_package = installed.join("node_modules/vite");
    fs::create_dir_all(&installed_package).unwrap();
    fs::write(
        installed_package.join("package.json"),
        r#"{"name":"vite","version":"1.0.0"}"#,
    )
    .unwrap();

    let preview = app(&temp)
        .dependency_setup_preview(&draft(
            root,
            vec![
                instance("deselected", &deselected, DraftStack::Vite, false),
                instance("cargo", &cargo, DraftStack::Cargo, true),
                instance("installed", &installed, DraftStack::Node, true),
            ],
        ))
        .unwrap();
    assert!(preview.is_empty());
}

#[test]
fn lockfiles_select_locked_package_manager_commands_without_lockfile_creation() {
    let temp = TempDir::new();
    let root = temp.path();
    let cases: [(&str, &str, &str, &[&str]); 4] = [
        ("npm", "package-lock.json", "npm", &["ci"]),
        (
            "pnpm",
            "pnpm-lock.yaml",
            "pnpm",
            &["install", "--frozen-lockfile"],
        ),
        (
            "yarn",
            "yarn.lock",
            "yarn",
            &["install", "--frozen-lockfile"],
        ),
        ("bun", "bun.lockb", "bun", &["install", "--frozen-lockfile"]),
    ];
    let rows = cases
        .iter()
        .map(|(name, marker, _, _)| {
            let folder = root.join(name);
            package(
                &folder,
                r#"{"scripts":{"dev":"node server.js"},"devDependencies":{"vite":"*"} }"#,
            );
            fs::write(folder.join(marker), b"synthetic lock marker").unwrap();
            instance(name, &folder, DraftStack::Node, true)
        })
        .collect();
    let preview = app(&temp)
        .dependency_setup_preview(&draft(root, rows))
        .unwrap();

    assert_eq!(preview.len(), cases.len());
    for (step, (name, _, executable, args)) in preview.iter().zip(cases) {
        assert_step(step, &root.join(name), executable, args, false);
    }
}

#[test]
fn declared_manager_without_matching_lockfile_never_proposes_regular_install() {
    let temp = TempDir::new();
    let root = temp.path();
    package(
        root,
        r#"{"packageManager":"npm@10.0.0","devDependencies":{"vite":"*"},"scripts":{"dev":"vite"}}"#,
    );
    fs::write(root.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();

    if let Ok(preview) = app(&temp).dependency_setup_preview(&draft(
        root,
        vec![instance("app", root, DraftStack::Vite, true)],
    )) {
        assert!(
            preview.iter().all(|step| !step.may_create_lockfile),
            "manager mismatch must not propose a regular install"
        );
    }
}

#[test]
fn npm_workspace_members_share_root_install_but_independent_nested_project_does_not() {
    let temp = TempDir::new();
    let root = temp.path();
    package(
        root,
        r#"{"private":true,"workspaces":["apps/{web,admin}"]}"#,
    );
    let web = root.join("apps/web");
    let admin = root.join("apps/admin");
    let independent = root.join("tools/standalone");
    for folder in [&web, &admin, &independent] {
        package(
            folder,
            r#"{"scripts":{"dev":"node server.js"},"devDependencies":{"vite":"*"} }"#,
        );
    }
    let before = snapshot(root);
    let preview = app(&temp)
        .dependency_setup_preview(&draft(
            root,
            vec![
                instance("web", &web, DraftStack::Vite, true),
                instance("admin", &admin, DraftStack::Node, true),
                instance("standalone", &independent, DraftStack::Expo, true),
            ],
        ))
        .unwrap();

    assert_eq!(preview.len(), 2);
    assert_step(&preview[0], root, "npm", &["install"], true);
    assert_step(&preview[1], &independent, "npm", &["install"], true);
    assert_eq!(
        snapshot(root),
        before,
        "preview must not modify the project"
    );
}

#[test]
fn pnpm_workspace_pattern_with_trailing_comment_groups_members_at_root() {
    let temp = TempDir::new();
    let root = temp.path();
    package(root, r#"{"private":true,"packageManager":"pnpm@9.0.0"}"#);
    fs::write(
        root.join("pnpm-workspace.yaml"),
        "packages:\n  - 'apps/*' # application packages\n  - '!apps/excluded'\n",
    )
    .unwrap();
    fs::write(root.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();
    let web = root.join("apps/web");
    let admin = root.join("apps/admin");
    let excluded = root.join("apps/excluded");
    for folder in [&web, &admin, &excluded] {
        package(
            folder,
            r#"{"scripts":{"dev":"node server.js"},"devDependencies":{"vite":"*"} }"#,
        );
    }

    let preview = app(&temp)
        .dependency_setup_preview(&draft(
            root,
            vec![
                instance("web", &web, DraftStack::Vite, true),
                instance("admin", &admin, DraftStack::Node, true),
                instance("excluded", &excluded, DraftStack::Expo, true),
            ],
        ))
        .unwrap();

    assert_eq!(preview.len(), 2);
    assert_step(
        &preview[0],
        root,
        "pnpm",
        &["install", "--frozen-lockfile"],
        false,
    );
    assert_step(&preview[1], &excluded, "npm", &["install"], true);
}
