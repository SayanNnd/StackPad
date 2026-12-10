use super::*;
use stackpad_core::{
    model::ProcessMetrics,
    process::{ProcessHandle, make_windows_backend},
};
use std::{process::Command as SystemCommand, sync::mpsc::Sender};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct LocalBackend {
    backend: Box<dyn ProcessBackend>,
    global_config: PathBuf,
}

impl ProcessBackend for LocalBackend {
    fn start(
        &self,
        instance: &Instance,
        events: Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        assert_eq!(
            instance
                .environment
                .get("GIT_ALLOW_PROTOCOL")
                .map(String::as_str),
            Some("https:ssh")
        );
        let mut local = instance.clone();
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy();
            if key.to_ascii_uppercase().starts_with("GIT_") {
                local.environment.insert(key.into_owned(), String::new());
            }
        }
        local
            .environment
            .insert("GIT_CONFIG_COUNT".into(), "0".into());
        local
            .environment
            .insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        local.environment.insert(
            "GIT_CONFIG_GLOBAL".into(),
            self.global_config.to_str().unwrap().into(),
        );
        local
            .environment
            .insert("GIT_ALLOW_PROTOCOL".into(), "file".into());
        local
            .command
            .args
            .splice(0..0, ["-c".into(), "protocol.file.allow=always".into()]);
        self.backend.start(&local, events)
    }

    fn stop(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError> {
        self.backend.stop(run)
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        self.backend.stop_all()
    }

    fn sample_metrics(&self, run: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        self.backend.sample_metrics(run)
    }
}

#[test]
fn installed_git_clones_local_bare_repository_through_windows_backend() {
    let git = find_installed_git(&std::env::var_os("PATH").unwrap()).expect("installed git");
    let scratch = Scratch(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target")
            .join(format!(
                "local-git-fixture-{}-{}",
                std::process::id(),
                NEXT_STAGING.fetch_add(1, Ordering::Relaxed)
            )),
    );
    fs::create_dir_all(&scratch.0).unwrap();
    let scratch_path = scratch.0.clone();
    let global_config = scratch_path.join("empty-global");
    fs::write(&global_config, "").unwrap();
    let source = scratch_path.join("source");
    let bare = scratch_path.join("fixture.git");
    let checkout = scratch_path.join("checkout with spaces");
    fs::create_dir(&source).unwrap();
    let git_run = |args: &[&str]| {
        let mut command = SystemCommand::new(&git);
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                command.env_remove(key);
            }
        }
        let status = command
            .current_dir(&source)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", scratch_path.join("empty-global"))
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "fixture git command failed: {args:?}");
    };
    git_run(&["-c", "init.defaultBranch=main", "init"]);
    fs::write(source.join("fixture.txt"), "offline fixture").unwrap();
    git_run(&["add", "fixture.txt"]);
    git_run(&[
        "-c",
        "user.name=StackPad Test",
        "-c",
        "user.email=stackpad-test@example.invalid",
        "-c",
        "commit.gpgSign=false",
        "-c",
        "core.hooksPath=NUL",
        "commit",
        "-m",
        "fixture",
    ]);
    git_run(&[
        "clone",
        "--bare",
        source.to_str().unwrap(),
        bare.to_str().unwrap(),
    ]);

    let backend = LocalBackend {
        backend: make_windows_backend(),
        global_config,
    };
    run_installed_git_clone(
        &backend,
        &git,
        bare.to_str().unwrap(),
        None,
        &checkout,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(checkout.join("fixture.txt")).unwrap(),
        "offline fixture"
    );
}
