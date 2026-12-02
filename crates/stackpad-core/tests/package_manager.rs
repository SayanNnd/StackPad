use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use stackpad_core::detect::{Detector, PackageManager};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("tests/fixtures")
        .join(name)
}

fn assert_manager(folder: &Path, expected: PackageManager, executable: &str) {
    let detector = Detector;
    assert!(
        matches!(
            (detector.package_manager(folder).unwrap(), expected),
            (PackageManager::Npm, PackageManager::Npm)
                | (PackageManager::Pnpm, PackageManager::Pnpm)
                | (PackageManager::Yarn, PackageManager::Yarn)
                | (PackageManager::Bun, PackageManager::Bun)
        ),
        "unexpected package manager for {}",
        folder.display()
    );

    let drafts = detector.suggest_instances(folder).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].command.executable, PathBuf::from(executable));
    assert_eq!(
        drafts[0].command.args,
        vec!["run".to_owned(), "dev".to_owned()]
    );
}

#[test]
fn selects_package_manager_and_runnable_executable_for_manager_fixtures() {
    for (name, manager, executable) in [
        ("manager-npm-default", PackageManager::Npm, "npm"),
        ("manager-npm-lock", PackageManager::Npm, "npm"),
        ("manager-pnpm", PackageManager::Pnpm, "pnpm"),
        ("manager-yarn", PackageManager::Yarn, "yarn"),
        ("manager-bun", PackageManager::Bun, "bun"),
    ] {
        assert_manager(&fixture(name), manager, executable);
    }
}

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "stackpad-manager-precedence-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn simultaneous_lockfiles_follow_defined_precedence() {
    let temp = TempDirectory::new();
    for lockfile in [
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lockb",
    ] {
        fs::write(temp.0.join(lockfile), "").unwrap();
    }

    let detector = Detector;
    for (manager, lockfile) in [
        (PackageManager::Npm, "package-lock.json"),
        (PackageManager::Pnpm, "pnpm-lock.yaml"),
        (PackageManager::Yarn, "yarn.lock"),
        (PackageManager::Bun, "bun.lockb"),
    ] {
        assert!(matches!(
            (detector.package_manager(&temp.0).unwrap(), manager),
            (PackageManager::Npm, PackageManager::Npm)
                | (PackageManager::Pnpm, PackageManager::Pnpm)
                | (PackageManager::Yarn, PackageManager::Yarn)
                | (PackageManager::Bun, PackageManager::Bun)
        ));
        fs::remove_file(temp.0.join(lockfile)).unwrap();
    }
}
