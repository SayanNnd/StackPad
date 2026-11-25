use std::path::{Path, PathBuf};

use stackpad_core::{detect::Detector, model::DetectedStack};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("tests/fixtures")
        .join(name)
}

fn assert_draft(folder: &Path, stack: DetectedStack, args: &[&str]) {
    let drafts = Detector.suggest_instances(folder).unwrap();
    assert_eq!(drafts.len(), 1);
    let draft = &drafts[0];
    assert_eq!(draft.working_dir, folder);
    assert_eq!(draft.stack, stack);
    assert_eq!(draft.command.executable, PathBuf::from("npm"));
    assert_eq!(
        draft.command.args,
        args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>()
    );
}

#[test]
fn suggests_vite_draft_with_npm_dev_command() {
    assert_draft(&fixture("vite-react"), DetectedStack::Vite, &["run", "dev"]);
}

#[test]
fn suggests_plain_node_draft_with_npm_start_command() {
    assert_draft(
        &fixture("plain-node-api"),
        DetectedStack::Node,
        &["run", "start"],
    );
}

#[test]
fn suggests_expo_draft_with_npm_start_command() {
    assert_draft(&fixture("expo-app"), DetectedStack::Expo, &["run", "start"]);
}

#[test]
fn unknown_folder_has_no_runnable_drafts() {
    assert!(
        Detector
            .suggest_instances(&fixture("unknown"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn empty_folder_has_no_runnable_drafts() {
    assert!(
        Detector
            .suggest_instances(&fixture("empty"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn vite_script_only_fixture_is_vite_and_runnable() {
    let folder = fixture("vite-script-only");
    let result = Detector.detect(&folder).unwrap();
    assert_eq!(result.stack, DetectedStack::Vite);
    assert_eq!(
        result.command.unwrap().args,
        vec!["run".to_owned(), "dev".to_owned()]
    );
    assert_draft(&folder, DetectedStack::Vite, &["run", "dev"]);
}

#[test]
fn expo_config_only_fixture_is_expo_without_a_runnable_draft() {
    let folder = fixture("expo-config-only");
    let result = Detector.detect(&folder).unwrap();
    assert_eq!(result.stack, DetectedStack::Expo);
    assert!(result.command.is_none());
    assert!(Detector.suggest_instances(&folder).unwrap().is_empty());
}

#[test]
fn utf8_and_spaced_fixture_path_is_preserved_in_detection_and_draft() {
    let folder = fixture("café project");
    let result = Detector.detect(&folder).unwrap();
    assert_eq!(result.stack, DetectedStack::Node);
    assert!(result.command.is_some());
    assert_draft(&folder, DetectedStack::Node, &["run", "start"]);
}
