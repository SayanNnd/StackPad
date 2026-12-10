use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use super::{GitHubCloneError, clone_github_repository_test, clone_github_repository_with};
use crate::{detect_project, plan_github_clone};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-clone-lifecycle-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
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

#[test]
fn clone_reports_indeterminate_progress_publishes_and_hands_path_to_detection() {
    let temp = TempDir::new();
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();
    let (progress_tx, progress_rx) = std::sync::mpsc::channel();
    let path = clone_github_repository_test(
        &plan,
        temp.path(),
        &AtomicBool::new(false),
        |repository, branch, staging| {
            assert_eq!(repository, "https://github.com/acme/widget.git");
            assert_eq!(branch, None);
            fs::create_dir(staging)?;
            fs::write(
                staging.join("package.json"),
                br#"{"scripts":{"dev":"vite"}}"#,
            )?;
            Ok(())
        },
        |progress| progress_tx.send(progress).unwrap(),
    )
    .unwrap();

    assert_eq!(progress_rx.try_iter().collect::<Vec<_>>(), [None]);
    assert_eq!(path, temp.path().join("widget"));
    assert!(path.join("package.json").is_file());
    assert_eq!(detect_project(&path).unwrap().folder, path);
}

#[test]
fn encoded_slash_branch_passes_worker_validation_and_reaches_clone_runner() {
    let temp = TempDir::new();
    let plan = plan_github_clone(
        "https://github.com/acme/widget/tree/feature%2Ffast",
        "widget",
    )
    .unwrap();

    let path = clone_github_repository_test(
        &plan,
        temp.path(),
        &AtomicBool::new(false),
        |repository, branch, staging| {
            assert_eq!(repository, "https://github.com/acme/widget.git");
            assert_eq!(branch, Some("feature/fast"));
            fs::create_dir(staging)?;
            fs::write(
                staging.join("package.json"),
                br#"{"scripts":{"dev":"vite"}}"#,
            )?;
            Ok(())
        },
        |_| {},
    )
    .unwrap();

    assert_eq!(path, temp.path().join("widget"));
    assert!(path.join("package.json").is_file());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn malformed_plan_is_rejected_before_clone_starts() {
    let temp = TempDir::new();
    let mut plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();
    plan.repository = "not-a-repository".into();
    let started = AtomicBool::new(false);

    let error = clone_github_repository_test(
        &plan,
        temp.path(),
        &AtomicBool::new(false),
        |_, _, _| {
            started.store(true, Ordering::SeqCst);
            Ok(())
        },
        |_| {},
    )
    .unwrap_err();

    assert_eq!(error.code, "invalid_request");
    assert!(!started.load(Ordering::SeqCst));
}

#[test]
fn cancellation_does_not_publish_and_removes_only_its_partial_staging() {
    let temp = TempDir::new();
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = cancelled.clone();
    let error = clone_github_repository_test(
        &plan,
        temp.path(),
        &cancelled,
        move |_, _, staging| {
            fs::create_dir(staging)?;
            fs::write(staging.join("partial"), b"synthetic")?;
            worker_cancelled.store(true, Ordering::SeqCst);
            Ok(())
        },
        |_| {},
    )
    .unwrap_err();

    assert_eq!(error.code, "clone_cancelled");
    assert!(!temp.path().join("widget").exists());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn cancellation_during_detection_removes_only_operation_staging() {
    let temp = TempDir::new();
    let unrelated = temp.path().join(".stackpad-clone-unrelated");
    fs::create_dir(&unrelated).unwrap();
    fs::write(unrelated.join("keep"), b"sentinel").unwrap();
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();
    let cancelled = AtomicBool::new(false);
    let operation = std::cell::RefCell::new(None);

    let result = super::clone_github_repository_staged(
        &plan,
        temp.path(),
        &cancelled,
        |_, _, staging| {
            *operation.borrow_mut() = Some(staging.parent().unwrap().to_path_buf());
            fs::create_dir(staging).unwrap();
            fs::write(
                staging.join("package.json"),
                br#"{"scripts":{"dev":"vite"}}"#,
            )
            .unwrap();
            Ok(())
        },
        |_| {},
        |staging| {
            let draft = detect_project(staging)?;
            cancelled.store(true, Ordering::SeqCst);
            Ok(draft)
        },
    );

    assert_eq!(result.unwrap_err().code, "clone_cancelled");
    assert!(!temp.path().join("widget").exists());
    assert!(!operation.into_inner().unwrap().exists());
    assert_eq!(fs::read(unrelated.join("keep")).unwrap(), b"sentinel");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn gate_cancellation_during_detection_prevents_publication() {
    let temp = TempDir::new();
    let unrelated = temp.path().join(".stackpad-clone-unrelated");
    fs::create_dir(&unrelated).unwrap();
    fs::write(unrelated.join("keep"), b"sentinel").unwrap();
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();
    let gate = super::CloneCommitGate::default();
    let operation = std::cell::RefCell::new(None);

    let result = super::clone_github_repository_staged(
        &plan,
        temp.path(),
        &gate,
        |_, _, staging| {
            *operation.borrow_mut() = Some(staging.parent().unwrap().to_path_buf());
            fs::create_dir(staging).unwrap();
            fs::write(
                staging.join("package.json"),
                br#"{"scripts":{"dev":"vite"}}"#,
            )
            .unwrap();
            Ok(())
        },
        |_| {},
        |staging| {
            let draft = detect_project(staging)?;
            assert!(gate.cancel());
            Ok(draft)
        },
    );

    assert_eq!(result.unwrap_err().code, "clone_cancelled");
    assert!(!temp.path().join("widget").exists());
    assert!(!operation.into_inner().unwrap().exists());
    assert_eq!(fs::read(unrelated.join("keep")).unwrap(), b"sentinel");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn gate_commit_claim_prevents_cancellation_before_publication() {
    struct CancelAfterClaim<'a>(&'a super::CloneCommitGate);

    impl super::CloneCancellation for CancelAfterClaim<'_> {
        fn cancelled(&self) -> bool {
            super::CloneCancellation::cancelled(self.0)
        }

        fn claim(&self) -> bool {
            let claimed = super::CloneCancellation::claim(self.0);
            assert!(claimed);
            assert!(!self.0.cancel());
            claimed
        }
    }

    let temp = TempDir::new();
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();
    let gate = super::CloneCommitGate::default();
    let operation = std::cell::RefCell::new(None);
    let draft = super::clone_github_repository_staged(
        &plan,
        temp.path(),
        &CancelAfterClaim(&gate),
        |_, _, staging| {
            *operation.borrow_mut() = Some(staging.parent().unwrap().to_path_buf());
            fs::create_dir(staging).unwrap();
            fs::write(
                staging.join("package.json"),
                br#"{"scripts":{"dev":"vite"}}"#,
            )
            .unwrap();
            Ok(())
        },
        |_| {},
        detect_project,
    )
    .unwrap();

    let destination = temp.path().join("widget");
    assert_eq!(draft.folder, destination);
    assert!(destination.join("package.json").is_file());
    assert!(!operation.into_inner().unwrap().exists());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn interrupted_runner_after_cancellation_removes_partial_staging() {
    let temp = TempDir::new();
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = cancelled.clone();

    let error = clone_github_repository_test(
        &plan,
        temp.path(),
        &cancelled,
        move |_, _, staging| {
            fs::create_dir(staging)?;
            fs::write(staging.join("partial"), b"synthetic")?;
            worker_cancelled.store(true, Ordering::SeqCst);
            Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ))
        },
        |_| {},
    )
    .unwrap_err();

    assert_eq!(error.code, "clone_cancelled");
    assert!(!temp.path().join("widget").exists());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn destination_conflict_preserves_sentinel_and_does_not_start_clone() {
    let temp = TempDir::new();
    let destination = temp.path().join("widget");
    fs::create_dir(&destination).unwrap();
    fs::write(destination.join("keep.txt"), b"sentinel").unwrap();
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();
    let started = AtomicBool::new(false);

    let error = clone_github_repository_test(
        &plan,
        temp.path(),
        &AtomicBool::new(false),
        |_, _, _| {
            started.store(true, Ordering::SeqCst);
            Ok(())
        },
        |_| {},
    )
    .unwrap_err();

    assert_eq!(error.code, "clone_destination_conflict");
    assert!(!started.load(Ordering::SeqCst));
    assert_eq!(fs::read(destination.join("keep.txt")).unwrap(), b"sentinel");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn destination_created_during_clone_is_preserved_and_staging_is_removed() {
    let temp = TempDir::new();
    let destination = temp.path().join("widget");
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();

    let error = clone_github_repository_test(
        &plan,
        temp.path(),
        &AtomicBool::new(false),
        |_, _, staging| {
            fs::create_dir(staging)?;
            fs::write(staging.join("clone.txt"), b"staged clone")?;
            fs::create_dir(&destination)?;
            fs::write(destination.join("keep.txt"), b"sentinel")?;
            fs::write(destination.join("race.txt"), b"racing writer")?;
            Ok(())
        },
        |_| {},
    )
    .unwrap_err();

    assert_eq!(error.code, "clone_destination_conflict");
    assert_eq!(fs::read(destination.join("keep.txt")).unwrap(), b"sentinel");
    assert_eq!(
        fs::read(destination.join("race.txt")).unwrap(),
        b"racing writer"
    );
    let entries = fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(entries, [destination.file_name().unwrap()]);
}

#[test]
fn missing_git_error_stays_typed_and_removes_staging() {
    let temp = TempDir::new();
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();

    let error = clone_github_repository_with(
        &plan,
        temp.path(),
        &AtomicBool::new(false),
        |_, _, staging| {
            fs::create_dir(staging).unwrap();
            Err(GitHubCloneError::new("git_missing"))
        },
        |_| {},
    )
    .unwrap_err();

    assert_eq!(error.code, "git_missing");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn unconfirmed_stop_stays_typed_and_retains_staging_without_publishing() {
    let temp = TempDir::new();
    let plan = plan_github_clone("https://github.com/acme/widget", "widget").unwrap();
    let cancelled = AtomicBool::new(false);

    let error = clone_github_repository_with(
        &plan,
        temp.path(),
        &cancelled,
        |_, _, staging| {
            fs::create_dir(staging).unwrap();
            fs::write(staging.join("partial"), b"synthetic").unwrap();
            cancelled.store(true, Ordering::SeqCst);
            Err(GitHubCloneError::new("clone_stop_unconfirmed"))
        },
        |_| {},
    )
    .unwrap_err();

    assert_eq!(error.code, "clone_stop_unconfirmed");
    assert!(!temp.path().join("widget").exists());
    let operation = fs::read_dir(temp.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(operation.join("repository/partial").is_file());
}
