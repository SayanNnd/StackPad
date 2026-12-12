use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use stackpad_core::{detect::Detector, model::DetectedStack};

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "stackpad-discovery-{}-{timestamp}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn runnable(&self, relative: &str) -> PathBuf {
        let folder = self.0.join(relative);
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("package.json"),
            r#"{"scripts":{"start":"node server.js"}}"#,
        )
        .unwrap();
        folder
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn suggested_paths(root: &Path) -> Vec<PathBuf> {
    Detector
        .suggest_instances(root)
        .unwrap()
        .into_iter()
        .map(|draft| draft.working_dir)
        .collect()
}

#[test]
fn suggests_frontend_and_backend_in_sorted_order_for_monorepo_fixture() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("tests/fixtures/monorepo-front-back");
    let drafts = Detector.suggest_instances(&root).unwrap();

    assert_eq!(
        drafts
            .iter()
            .map(|draft| draft.working_dir.clone())
            .collect::<Vec<_>>(),
        vec![root.join("backend"), root.join("frontend")]
    );
    assert_eq!(drafts[0].stack, DetectedStack::Node);
    assert_eq!(drafts[1].stack, DetectedStack::Vite);
}

#[test]
fn includes_root_and_depth_two_but_not_depth_three() {
    let temp = TempDirectory::new();
    let depth_two = temp.runnable("one/two");
    temp.runnable("one/two/three");
    temp.runnable("");

    assert_eq!(suggested_paths(&temp.0), vec![temp.0.clone(), depth_two]);
}

#[test]
fn discovery_is_breadth_first_with_sorted_siblings() {
    let temp = TempDirectory::new();
    let alpha = temp.runnable("alpha");
    let zulu = temp.runnable("zulu");
    let nested = temp.runnable("alpha/child");

    assert_eq!(suggested_paths(&temp.0), vec![alpha, zulu, nested]);
}

#[test]
fn shared_js_detection_preserves_stack_precedence_and_script_selection() {
    let temp = TempDirectory::new();
    let expo = temp.runnable("expo");
    fs::write(
        expo.join("package.json"),
        r#"{"scripts":{"start":"expo start","dev":"vite"},"dependencies":{"expo":"latest","vite":"latest"}}"#,
    )
    .unwrap();
    let vite = temp.runnable("vite");
    fs::write(
        vite.join("package.json"),
        r#"{"scripts":{"start":"node server.js","dev":"vite"},"dependencies":{"vite":"latest"}}"#,
    )
    .unwrap();

    let drafts = Detector.suggest_instances(&temp.0).unwrap();
    assert_eq!(
        drafts
            .iter()
            .map(|draft| (
                draft.working_dir.clone(),
                draft.stack,
                draft.command.args.clone()
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                expo,
                DetectedStack::Expo,
                vec!["run".into(), "start".into()]
            ),
            (vite, DetectedStack::Vite, vec!["run".into(), "dev".into()]),
        ]
    );
}

#[test]
fn skips_each_excluded_directory_name() {
    let temp = TempDirectory::new();
    let excluded = [
        ".git",
        "node_modules",
        "build",
        "dist",
        "out",
        "coverage",
        ".next",
        ".nuxt",
        ".output",
        ".turbo",
        ".expo",
        ".cache",
        "target",
        "vendor",
        "Pods",
        "DerivedData",
    ];
    for name in excluded {
        temp.runnable(&format!("{name}/hidden"));
    }

    assert!(suggested_paths(&temp.0).is_empty());
}

#[test]
fn excluded_names_are_not_traversed_but_same_name_elsewhere_is() {
    let temp = TempDirectory::new();
    let visible = temp.runnable("workspace/visible");
    temp.runnable("workspace/node_modules/hidden");

    assert_eq!(suggested_paths(&temp.0), vec![visible]);
}

#[test]
fn malformed_and_wrongly_typed_package_metadata_is_unknown_and_not_suggested() {
    let temp = TempDirectory::new();
    for (index, contents) in [
        r#"{"scripts":"start","dependencies":[]}"#,
        r#"{"scripts":{"start":[]}}"#,
        r#"{"scripts":{"dev":42},"devDependencies":"vite"}"#,
        r#"{"scripts":{"start":"node server.js"}"#,
    ]
    .into_iter()
    .enumerate()
    {
        let folder = temp.0.join(index.to_string());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("package.json"), contents).unwrap();

        let detection = Detector.detect(&folder).unwrap();
        assert_eq!(detection.stack, DetectedStack::Unknown);
        assert!(detection.command.is_none());
    }
    assert!(Detector.suggest_instances(&temp.0).unwrap().is_empty());
}

#[test]
fn missing_scripts_has_no_command_or_runnable_draft() {
    let temp = TempDirectory::new();
    fs::write(
        temp.0.join("package.json"),
        r#"{"devDependencies":{"vite":"latest"}}"#,
    )
    .unwrap();

    let detection = Detector.detect(&temp.0).unwrap();
    assert_eq!(detection.stack, DetectedStack::Vite);
    assert!(detection.command.is_none());
    assert!(Detector.suggest_instances(&temp.0).unwrap().is_empty());
}

#[test]
fn blank_script_keeps_recognized_stack_but_has_no_command_or_draft() {
    let temp = TempDirectory::new();
    fs::write(
        temp.0.join("package.json"),
        r#"{"scripts":{"start":"   "}}"#,
    )
    .unwrap();

    let detection = Detector.detect(&temp.0).unwrap();
    assert_eq!(detection.stack, DetectedStack::Node);
    assert!(detection.command.is_none());
    assert!(Detector.suggest_instances(&temp.0).unwrap().is_empty());
}

#[test]
fn incidental_vite_substring_in_invite_script_does_not_classify_as_vite() {
    let temp = TempDirectory::new();
    fs::write(
        temp.0.join("package.json"),
        r#"{"scripts":{"dev":"node invite.js","start":"node server.js"}}"#,
    )
    .unwrap();

    let detection = Detector.detect(&temp.0).unwrap();
    assert_eq!(detection.stack, DetectedStack::Node);
    assert_eq!(
        detection.command.unwrap().args,
        vec!["run".to_owned(), "start".to_owned()]
    );
}

#[test]
fn missing_and_truly_empty_temporary_folders_are_unknown() {
    let temp = TempDirectory::new();
    let missing = temp.0.join("missing");
    let detector = Detector;
    let missing_detection = detector.detect(&missing).unwrap();
    assert_eq!(missing_detection.stack, DetectedStack::Unknown);
    assert!(missing_detection.command.is_none());

    let empty_detection = detector.detect(&temp.0).unwrap();
    assert_eq!(empty_detection.stack, DetectedStack::Unknown);
    assert!(empty_detection.command.is_none());
    assert!(detector.suggest_instances(&temp.0).unwrap().is_empty());
}

#[cfg(windows)]
#[test]
fn unreadable_root_package_metadata_returns_io_error() {
    use std::os::windows::fs::OpenOptionsExt;

    let temp = TempDirectory::new();
    fs::write(
        temp.0.join("package.json"),
        r#"{"scripts":{"start":"node server.js"}}"#,
    )
    .unwrap();
    let _denied = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(temp.0.join("package.json"))
        .unwrap();

    assert!(matches!(
        Detector.detect(&temp.0),
        Err(stackpad_core::detect::DetectError::Io { .. })
    ));
    assert!(matches!(
        Detector.suggest_instances(&temp.0),
        Err(stackpad_core::detect::DetectError::Io { .. })
    ));
}

#[cfg(windows)]
#[test]
fn unreadable_nested_package_is_omitted_but_readable_descendant_is_found() {
    use std::os::windows::fs::OpenOptionsExt;

    let temp = TempDirectory::new();
    let parent = temp.0.join("parent");
    fs::create_dir(&parent).unwrap();
    fs::write(
        parent.join("package.json"),
        r#"{"scripts":{"start":"node parent.js"}}"#,
    )
    .unwrap();
    let child = parent.join("child");
    fs::create_dir(&child).unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"scripts":{"start":"node child.js"}}"#,
    )
    .unwrap();
    let _denied = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(parent.join("package.json"))
        .unwrap();

    assert_eq!(suggested_paths(&temp.0), vec![child]);
}

#[test]
fn root_html_is_a_static_entry_without_a_runnable_draft() {
    let temp = TempDirectory::new();
    let index = temp.0.join("index.html");
    fs::write(&index, "<!doctype html><title>Portfolio</title>").unwrap();

    assert!(suggested_paths(&temp.0).is_empty());
    assert_eq!(Detector.static_entry(&temp.0).unwrap(), Some(index));
}

#[test]
fn static_entry_requires_a_file() {
    let temp = TempDirectory::new();
    fs::create_dir(temp.0.join("index.html")).unwrap();

    assert_eq!(Detector.static_entry(&temp.0).unwrap(), None);
}

#[test]
fn static_entry_does_not_search_export_or_build_subfolders() {
    let temp = TempDirectory::new();
    for name in ["out", "dist"] {
        let folder = temp.0.join(name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("index.html"), "<!doctype html>").unwrap();
    }

    assert_eq!(Detector.static_entry(&temp.0).unwrap(), None);
    assert!(suggested_paths(&temp.0).is_empty());
}

#[test]
fn explicitly_selected_export_folder_has_a_static_entry() {
    let temp = TempDirectory::new();
    let out = temp.0.join("out");
    fs::create_dir(&out).unwrap();
    let index = out.join("index.html");
    fs::write(&index, "<!doctype html><title>Exported Portfolio</title>").unwrap();

    assert_eq!(Detector.static_entry(&out).unwrap(), Some(index));
}

#[test]
fn root_html_preserves_existing_stack_defaults() {
    let temp = TempDirectory::new();
    for (name, manifest, stack, script) in [
        (
            "vite",
            r#"{"scripts":{"dev":"vite","start":"vite preview"},"devDependencies":{"vite":"^7.0.0"}}"#,
            DetectedStack::Vite,
            "dev",
        ),
        (
            "node",
            r#"{"scripts":{"dev":"node --watch server.js","start":"node server.js"}}"#,
            DetectedStack::Node,
            "start",
        ),
        (
            "expo",
            r#"{"scripts":{"dev":"expo start --web","start":"expo start"},"dependencies":{"expo":"^54.0.0"}}"#,
            DetectedStack::Expo,
            "start",
        ),
    ] {
        let folder = temp.0.join(name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("package.json"), manifest).unwrap();
        fs::write(folder.join("index.html"), "<!doctype html>").unwrap();

        assert_eq!(Detector.static_entry(&folder).unwrap(), None, "{name}");
        let drafts = Detector.suggest_instances(&folder).unwrap();
        assert_eq!(drafts.len(), 1, "{name}");
        assert_eq!(drafts[0].stack, stack, "{name}");
        assert_eq!(drafts[0].command.executable, Path::new("npm"), "{name}");
        assert_eq!(drafts[0].command.args, ["run", script], "{name}");
    }
}

#[test]
fn expo_config_without_scripts_still_takes_precedence_over_root_html() {
    let temp = TempDirectory::new();
    fs::write(temp.0.join("app.json"), r#"{"expo":{"name":"mobile"}}"#).unwrap();
    fs::write(temp.0.join("index.html"), "<!doctype html>").unwrap();

    assert_eq!(Detector.static_entry(&temp.0).unwrap(), None);
    assert!(suggested_paths(&temp.0).is_empty());
}

#[test]
fn vite_dependency_without_scripts_still_takes_precedence_over_root_html() {
    let temp = TempDirectory::new();
    fs::write(
        temp.0.join("package.json"),
        r#"{"name":"frontend","devDependencies":{"vite":"^7.0.0"}}"#,
    )
    .unwrap();
    fs::write(temp.0.join("index.html"), "<!doctype html>").unwrap();

    assert_eq!(Detector.static_entry(&temp.0).unwrap(), None);
    assert!(suggested_paths(&temp.0).is_empty());
}

#[test]
fn next_export_suggests_package_manager_dev_instead_of_next_start() {
    let temp = TempDirectory::new();
    fs::write(
        temp.0.join("package.json"),
        r#"{"name":"portfolio","private":true,"scripts":{"dev":"next dev","build":"next build","start":"next start"},"dependencies":{"next":"^15.0.0","react":"^19.0.0","react-dom":"^19.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        temp.0.join("next.config.ts"),
        "import type { NextConfig } from 'next';\nconst config: NextConfig = { output: \"export\" };\nexport default config;\n",
    )
    .unwrap();
    fs::write(temp.0.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();

    let drafts = Detector.suggest_instances(&temp.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].command.executable, Path::new("pnpm"));
    assert_eq!(drafts[0].command.args, ["run", "dev"]);
}

#[test]
fn next_without_the_conventional_script_pair_keeps_start() {
    let temp = TempDirectory::new();
    for (name, scripts) in [
        (
            "custom-start",
            r#"{"dev":"next dev","start":"node server.js"}"#,
        ),
        ("missing-dev", r#"{"start":"next start"}"#),
        (
            "unrelated-dev",
            r#"{"dev":"node scripts/dev.js","start":"next start"}"#,
        ),
    ] {
        let folder = temp.0.join(name);
        fs::create_dir(&folder).unwrap();
        fs::write(
            folder.join("package.json"),
            format!(r#"{{"scripts":{scripts},"dependencies":{{"next":"^15.0.0"}}}}"#),
        )
        .unwrap();

        let drafts = Detector.suggest_instances(&folder).unwrap();
        assert_eq!(drafts.len(), 1, "{name}");
        assert_eq!(drafts[0].command.executable, Path::new("npm"), "{name}");
        assert_eq!(drafts[0].command.args, ["run", "start"], "{name}");
    }
}

fn next_project(temp: &TempDirectory, name: &str) -> PathBuf {
    let folder = temp.0.join(name);
    fs::create_dir(&folder).unwrap();
    fs::write(
        folder.join("package.json"),
        r#"{"scripts":{"dev":"next dev","build":"next build","start":"next start"},"dependencies":{"next":"^15.0.0"}}"#,
    )
    .unwrap();
    folder
}

#[test]
fn conventional_next_server_keeps_start_without_literal_export_config() {
    let temp = TempDirectory::new();
    for (name, config) in [
        ("no-config", None),
        (
            "standalone",
            Some("module.exports = { output: 'standalone' };"),
        ),
    ] {
        let folder = next_project(&temp, name);
        if let Some(config) = config {
            fs::write(folder.join("next.config.js"), config).unwrap();
        }

        let drafts = Detector.suggest_instances(&folder).unwrap();
        assert_eq!(drafts.len(), 1, "{name}");
        assert_eq!(drafts[0].command.args, ["run", "start"], "{name}");
    }
}

#[test]
fn root_next_export_preserves_start_that_targets_another_app_after_flags() {
    let temp = TempDirectory::new();
    fs::write(
        temp.0.join("package.json"),
        r#"{"scripts":{"dev":"next dev","build":"next build","start":"next start --port 4000 apps/server"},"dependencies":{"next":"^15.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        temp.0.join("next.config.js"),
        "module.exports = { output: 'export' };",
    )
    .unwrap();

    let drafts = Detector.suggest_instances(&temp.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].command.args, ["run", "start"]);
}

#[test]
fn only_literal_output_on_the_exported_next_config_selects_dev() {
    let temp = TempDirectory::new();
    for (name, config) in [
        (
            "comment",
            "/* module.exports = { output: 'export' }; */\nmodule.exports = {};",
        ),
        (
            "string",
            "const mention = \"module.exports = { output: 'export' };\";\nmodule.exports = {};",
        ),
        ("nested", "module.exports = { env: { output: 'export' } };"),
        (
            "unexported",
            "const other = { output: 'export' };\nmodule.exports = {};",
        ),
    ] {
        let folder = next_project(&temp, name);
        fs::write(folder.join("next.config.js"), config).unwrap();

        let drafts = Detector.suggest_instances(&folder).unwrap();
        assert_eq!(drafts.len(), 1, "{name}");
        assert_eq!(drafts[0].command.args, ["run", "start"], "{name}");
    }
}

#[test]
fn next_config_is_not_executed_to_resolve_a_dynamic_output() {
    let temp = TempDirectory::new();
    let folder = next_project(&temp, "dynamic");
    fs::write(
        folder.join("next.config.js"),
        r#"
function mode() {
    require('node:fs').writeFileSync(__dirname + '/config-executed', '');
    return 'export';
}
module.exports = { output: mode() };
"#,
    )
    .unwrap();

    let drafts = Detector.suggest_instances(&folder).unwrap();
    assert!(!folder.join("config-executed").exists());
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].command.args, ["run", "start"]);
}

#[test]
fn direct_commonjs_and_es_module_next_export_configs_select_dev() {
    let temp = TempDirectory::new();
    for (file, config) in [
        ("next.config.js", "module.exports = { output: 'export' };"),
        ("next.config.mjs", "export default { output: \"export\" };"),
    ] {
        let folder = next_project(&temp, file);
        fs::write(folder.join(file), config).unwrap();

        let drafts = Detector.suggest_instances(&folder).unwrap();
        assert_eq!(drafts.len(), 1, "{file}");
        assert_eq!(drafts[0].command.args, ["run", "dev"], "{file}");
    }
}

#[cfg(windows)]
#[test]
fn static_entry_rejects_a_child_beneath_a_junction() {
    let temp = TempDirectory::new();
    let site = temp.0.join("target").join("site");
    fs::create_dir_all(&site).unwrap();
    let index = site.join("index.html");
    fs::write(&index, "<!doctype html>").unwrap();

    let output = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J", "linked", "target"])
        .current_dir(&temp.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "create scratch junction: {:?}",
        output.status
    );

    let linked = temp.0.join("linked");
    let result = Detector.static_entry(&linked.join("site"));
    fs::remove_dir(&linked).unwrap();

    assert_eq!(result.unwrap(), None);
    assert_eq!(Detector.static_entry(&site).unwrap(), Some(index));
}
