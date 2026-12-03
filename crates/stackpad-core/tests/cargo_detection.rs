use std::path::{Path, PathBuf};

use stackpad_core::{detect::Detector, model::DetectedStack};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("tests/fixtures")
        .join(name)
}

fn assert_cargo(
    drafts: &[stackpad_core::model::DetectedInstanceDraft],
    folder: &Path,
    name: &str,
    args: &[&str],
) {
    let draft = drafts
        .iter()
        .find(|draft| {
            draft.name == name && draft.working_dir == folder && draft.stack == DetectedStack::Cargo
        })
        .unwrap();
    assert_eq!(draft.stack, DetectedStack::Cargo);
    assert_eq!(draft.name, name);
    assert_eq!(draft.command.executable, PathBuf::from("cargo"));
    assert_eq!(
        draft.command.args,
        args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>()
    );
}

#[test]
fn single_binary_uses_explicit_bin_target_and_package_directory() {
    let folder = fixture("cargo-single");
    let drafts = Detector.suggest_instances(&folder).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_cargo(
        &drafts,
        &folder,
        "cargo-single",
        &["run", "--bin", "fixture-single"],
    );
}

#[test]
fn workspace_explicit_and_glob_members_are_suggested_and_exclusions_are_respected() {
    let folder = fixture("cargo-workspace");
    let drafts = Detector.suggest_instances(&folder).unwrap();
    assert_eq!(
        drafts
            .iter()
            .filter(|draft| draft.stack == DetectedStack::Cargo)
            .count(),
        2
    );
    assert_cargo(
        &drafts,
        &folder.join("apps/api"),
        "fixture-api",
        &["run", "--package", "fixture-api", "--bin", "fixture-api"],
    );
    assert_cargo(
        &drafts,
        &folder.join("apps/web"),
        "fixture-web",
        &["run", "--package", "fixture-web", "--bin", "fixture-web"],
    );
}

#[test]
fn valid_default_run_selects_one_target_from_multiple_targets() {
    let folder = fixture("cargo-multi");
    let drafts = Detector.suggest_instances(&folder).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_cargo(
        &drafts,
        &folder,
        "cargo-multi",
        &["run", "--bin", "fixture-multi"],
    );
}

#[test]
fn multiple_targets_suggest_each_target_with_explicit_bin_selection() {
    let folder = fixture("cargo-multi");
    let drafts = Detector.suggest_instances(&folder).unwrap();
    let cargo_drafts = drafts
        .iter()
        .filter(|draft| draft.stack == DetectedStack::Cargo)
        .collect::<Vec<_>>();
    assert_eq!(
        cargo_drafts.len(),
        1,
        "default-run should select one target"
    );
    assert_cargo(
        &drafts,
        &folder,
        "cargo-multi",
        &["run", "--bin", "fixture-multi"],
    );
}

#[test]
fn ambiguous_targets_include_directory_form_and_explicit_target() {
    let folder = fixture("cargo-ambiguous");
    let drafts = Detector.suggest_instances(&folder).unwrap();
    assert_eq!(drafts.len(), 3);
    assert_cargo(
        &drafts,
        &folder,
        "fixture-ambiguous-chosen-path",
        &["run", "--bin", "chosen-path"],
    );
    assert_cargo(
        &drafts,
        &folder,
        "fixture-ambiguous-fixture-ambiguous",
        &["run", "--bin", "fixture-ambiguous"],
    );
    assert_cargo(
        &drafts,
        &folder,
        "fixture-ambiguous-tool",
        &["run", "--bin", "tool"],
    );
}

#[test]
fn library_only_package_is_not_runnable() {
    assert!(
        Detector
            .suggest_instances(&fixture("cargo-library"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn mixed_node_and_cargo_suggestions_keep_distinct_stacks_and_order() {
    let folder = fixture("cargo-mixed");
    let drafts = Detector.suggest_instances(&folder).unwrap();
    assert_eq!(drafts.len(), 2);
    assert_eq!(drafts[0].stack, DetectedStack::Node);
    assert_eq!(drafts[0].name, "cargo-mixed-node");
    assert_eq!(drafts[0].command.executable, PathBuf::from("npm"));
    assert_eq!(drafts[1].stack, DetectedStack::Cargo);
    assert_cargo(
        &drafts,
        &folder,
        "cargo-mixed-rust",
        &["run", "--bin", "fixture-mixed"],
    );
}

#[test]
fn malformed_cargo_manifest_fails_soft_without_losing_node_suggestion() {
    let temp =
        std::env::temp_dir().join(format!("stackpad-cargo-malformed-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    std::fs::write(temp.join("Cargo.toml"), "[package\n").unwrap();
    std::fs::write(
        temp.join("package.json"),
        r#"{"scripts":{"start":"node server.js"}}"#,
    )
    .unwrap();
    let drafts = Detector.suggest_instances(&temp).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].stack, DetectedStack::Node);
    std::fs::remove_dir_all(temp).unwrap();
}

struct TempProject(PathBuf);

impl TempProject {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-cargo-regression-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn write(&self, path: &str, contents: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn feature_gated_explicit_targets_are_not_reintroduced_by_inference() {
    let project = TempProject::new();
    project.write(
        "Cargo.toml",
        r#"
[package]
name = "gated"
version = "0.1.0"
edition = "2021"
[features]
extra = []
[[bin]]
name = "gated"
required-features = ["extra"]
[[bin]]
name = "tool"
required-features = ["extra"]
"#,
    );
    project.write("src/main.rs", "fn main() {}");
    project.write("src/bin/tool.rs", "fn main() {}");
    assert!(Detector.suggest_instances(&project.0).unwrap().is_empty());
}

#[test]
fn edition_2015_explicit_bin_disables_automatic_bin_discovery() {
    let project = TempProject::new();
    project.write(
        "Cargo.toml",
        r#"
[package]
name = "legacy"
version = "0.1.0"
[[bin]]
name = "chosen"
path = "src/chosen.rs"
"#,
    );
    project.write("src/chosen.rs", "fn main() {}");
    project.write("src/main.rs", "fn main() {}");
    project.write("src/bin/other.rs", "fn main() {}");
    let drafts = Detector.suggest_instances(&project.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].command.args, ["run", "--bin", "chosen"]);
}

#[test]
fn inferred_binary_directory_keeps_dots_in_name() {
    let project = TempProject::new();
    project.write(
        "Cargo.toml",
        "[package]\nname = \"dotted\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    project.write("src/bin/foo.bar/main.rs", "fn main() {}");
    let drafts = Detector.suggest_instances(&project.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].command.args, ["run", "--bin", "foo.bar"]);
}

#[test]
fn bin_path_without_name_is_invalid_not_an_inferred_target() {
    // Cargo metadata rejects this manifest: "binary target bin.name is required".
    let project = TempProject::new();
    project.write("Cargo.toml", "[package]\nname = \"unnamed\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[[bin]]\npath = \"src/custom.rs\"\n");
    project.write("src/custom.rs", "fn main() {}");
    assert!(Detector.suggest_instances(&project.0).unwrap().is_empty());
}

fn assert_unnamed_explicit_bin_path_is_invalid(path: &str) {
    let project = TempProject::new();
    project.write("Cargo.toml", &format!("[package]\nname = \"unnamed\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[[bin]]\npath = \"{path}\"\n"));
    project.write(path, "fn main() {}");
    assert!(
        Detector.suggest_instances(&project.0).unwrap().is_empty(),
        "{path}"
    );
}

#[test]
fn unnamed_explicit_main_path_is_invalid() {
    assert_unnamed_explicit_bin_path_is_invalid("src/main.rs");
}

#[test]
fn unnamed_explicit_directory_bin_path_is_invalid() {
    assert_unnamed_explicit_bin_path_is_invalid("src/bin/tool/main.rs");
}

#[test]
fn explicit_main_path_with_different_name_is_not_inferred_twice() {
    let project = TempProject::new();
    project.write("Cargo.toml", "[package]\nname = \"package-name\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[[bin]]\nname = \"other\"\npath = \"src/main.rs\"\n");
    project.write("src/main.rs", "fn main() {}");
    let drafts = Detector.suggest_instances(&project.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].command.args, ["run", "--bin", "other"]);
}

#[test]
fn workspace_members_cannot_escape_root_through_relative_patterns() {
    let project = TempProject::new();
    project.write(
        "root/Cargo.toml",
        "[workspace]\nmembers = [\"inside\", \"../outside/*\"]\n",
    );
    project.write(
        "root/inside/Cargo.toml",
        "[package]\nname = \"inside\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    project.write("root/inside/src/main.rs", "fn main() {}");
    project.write(
        "outside/escaped/Cargo.toml",
        "[package]\nname = \"escaped\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    project.write("outside/escaped/src/main.rs", "fn main() {}");
    let root = project.0.join("root");
    let drafts = Detector.suggest_instances(&root).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_cargo(
        &drafts,
        &root.join("inside"),
        "inside",
        &["run", "--package", "inside", "--bin", "inside"],
    );
}

#[test]
fn excluded_parent_omits_an_actual_deep_workspace_member() {
    let project = TempProject::new();
    project.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"apps/*/nested/*\"]\nexclude = [\"apps/blocked\"]\n",
    );
    for (folder, name) in [
        ("apps/allowed/nested/good", "good"),
        ("apps/blocked/nested/bad", "bad"),
    ] {
        project.write(
            &format!("{folder}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        );
        project.write(&format!("{folder}/src/main.rs"), "fn main() {}");
    }
    let drafts = Detector.suggest_instances(&project.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_cargo(
        &drafts,
        &project.0.join("apps/allowed/nested/good"),
        "good",
        &["run", "--package", "good", "--bin", "good"],
    );
}

#[test]
fn explicit_same_name_bin_without_path_finds_file_target() {
    let project = TempProject::new();
    project.write("Cargo.toml", "[package]\nname = \"foo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[[bin]]\nname = \"foo\"\n");
    project.write("src/bin/foo.rs", "fn main() {}");
    let drafts = Detector.suggest_instances(&project.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].stack, DetectedStack::Cargo);
    assert_eq!(drafts[0].command.args, ["run", "--bin", "foo"]);
}

#[test]
fn explicit_same_name_bin_without_path_finds_directory_target() {
    let project = TempProject::new();
    project.write("Cargo.toml", "[package]\nname = \"foo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[[bin]]\nname = \"foo\"\n");
    project.write("src/bin/foo/main.rs", "fn main() {}");
    let drafts = Detector.suggest_instances(&project.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].stack, DetectedStack::Cargo);
    assert_eq!(drafts[0].command.args, ["run", "--bin", "foo"]);
}

#[test]
fn declared_workspace_member_under_vendor_beyond_scan_depth_is_detected() {
    let project = TempProject::new();
    let member = "vendor/a/b/c/d/member";
    project.write(
        "Cargo.toml",
        &format!("[workspace]\nmembers = [\"{member}\"]\n"),
    );
    project.write(
        &format!("{member}/Cargo.toml"),
        "[package]\nname = \"deep-member\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    project.write(&format!("{member}/src/main.rs"), "fn main() {}");
    let drafts = Detector.suggest_instances(&project.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_cargo(
        &drafts,
        &project.0.join(member),
        "deep-member",
        &["run", "--package", "deep-member", "--bin", "deep-member"],
    );
}

#[test]
fn workspace_glob_discovers_vendor_package() {
    let project = TempProject::new();
    project.write("Cargo.toml", "[workspace]\nmembers = [\"*\"]\n");
    project.write(
        "vendor/Cargo.toml",
        "[package]\nname = \"vendored\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    project.write("vendor/src/main.rs", "fn main() {}");
    let drafts = Detector.suggest_instances(&project.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_cargo(
        &drafts,
        &project.0.join("vendor"),
        "vendored",
        &["run", "--package", "vendored", "--bin", "vendored"],
    );
}

#[test]
fn workspace_recursive_glob_finds_nested_member() {
    let project = TempProject::new();
    let member = "apps/one/two/service";
    project.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"apps/**/service\"]\n",
    );
    project.write(
        &format!("{member}/Cargo.toml"),
        "[package]\nname = \"nested-service\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    project.write(&format!("{member}/src/main.rs"), "fn main() {}");
    let drafts = Detector.suggest_instances(&project.0).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_cargo(
        &drafts,
        &project.0.join(member),
        "nested-service",
        &[
            "run",
            "--package",
            "nested-service",
            "--bin",
            "nested-service",
        ],
    );
}
