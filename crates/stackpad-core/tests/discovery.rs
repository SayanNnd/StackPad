use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use stackpad_core::{detect::Detector, model::DetectedStack};

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "stackpad-discovery-{}-{unique}",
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
