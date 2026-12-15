#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg(windows)]

use std::{
    collections::BTreeMap,
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use stackpad_core::process::{PrivateWindowsChild, start_private_windows_child};

const WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(10);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new(label: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "stackpad private child {label} {}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create private child working directory");
        Self(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        // Release crash-tree witnesses even if a broken implementation leaves a helper running.
        let _ = fs::write(self.0.join("stop"), []);
        let deadline = Instant::now() + WAIT;
        while ["root", "leaf"]
            .iter()
            .any(|name| matches!(marker_held(&self.0.join(name)), Ok(true)))
            && Instant::now() < deadline
        {
            std::thread::park_timeout(POLL);
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn helper_exe() -> PathBuf {
    let exe = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    assert!(exe.is_file(), "build stackpad-testhelper before this test");
    exe
}

fn marker_held(path: &Path) -> io::Result<bool> {
    match fs::OpenOptions::new().write(true).share_mode(0).open(path) {
        Ok(_) => Ok(false),
        Err(error) if error.raw_os_error() == Some(32) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[test]
fn private_child_uses_explicit_inputs_and_bounded_merged_output() {
    let directory = TestDirectory::new("probe");
    let cwd = &directory.0;
    let exe = cwd.join("private helper café.exe");
    fs::copy(helper_exe(), &exe).expect("copy compiled test helper to explicit executable path");
    let args = [
        "private-child-probe".into(),
        cwd.to_str().expect("Unicode working directory").into(),
        "two words \"quoted\" café\\".into(),
        String::new(),
    ];
    let env = BTreeMap::from([("STACKPAD_TEST_PRIVATE_EXPLICIT".into(), "synthetic".into())]);
    let mut child = start_private_windows_child(&exe, &args, cwd, &env)
        .expect("launch the private child probe");

    let line = child.read_line(WAIT).expect("read private merged output");
    assert!(
        line.as_deref() == Some(b"private-stdout private-stderr-\xff"),
        "expected exact merged bytes after validation of cwd, argv, environment and null stdin"
    );

    let quiet = Duration::from_millis(100);
    let started = Instant::now();
    let line = child.read_line(quiet).expect("read during quiet interval");
    assert!(line.is_none(), "quiet running child must yield no line");
    assert!(
        started.elapsed() >= quiet / 2 && started.elapsed() < WAIT,
        "quiet read must respect its timeout"
    );
    assert!(child.is_running().expect("check private probe liveness"));

    fs::write(cwd.join("overflow"), []).expect("signal the probe to write its oversized line");
    let Err(error) = child.read_line(WAIT) else {
        panic!("4097-byte private line must return an error");
    };
    assert!(
        !format!("{error:?} {error}").contains("private-overflow-sentinel"),
        "private line data must not appear in the error"
    );
}

fn assert_tree_released(label: &str, shutdown: impl FnOnce(PrivateWindowsChild)) {
    let directory = TestDirectory::new(label);
    let cwd = &directory.0;
    let child =
        start_private_windows_child(&helper_exe(), &["crash-tree".into()], cwd, &BTreeMap::new())
            .expect("launch the private crash-tree helper");

    let witnesses = [cwd.join("root"), cwd.join("leaf")];
    let held = |path| marker_held(path).expect("check exclusive witness");
    let deadline = Instant::now() + WAIT;
    while !witnesses.iter().all(|path| held(path)) {
        assert!(
            Instant::now() < deadline,
            "root and leaf must hold witnesses"
        );
        std::thread::park_timeout(POLL);
    }
    assert!(child.is_running().expect("check crash-tree liveness"));

    shutdown(child);
    let deadline = Instant::now() + WAIT;
    while witnesses.iter().any(|path| held(path)) {
        assert!(
            Instant::now() < deadline,
            "private child tree survived shutdown"
        );
        std::thread::park_timeout(POLL);
    }
}

#[test]
fn stopping_private_child_releases_root_and_descendant() {
    assert_tree_released("stop", |child| child.stop().expect("stop private child"));
}

#[test]
fn dropping_private_child_releases_root_and_descendant() {
    assert_tree_released("drop", drop);
}
