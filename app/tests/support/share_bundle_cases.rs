use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use super::{BundleError, verify_bundled_helper};

// Known SHA-256 test vector for the three bytes `abc`.
const ABC_SHA256: [u8; 32] = [
    0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23,
    0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad,
];

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stackpad-bundle-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("create owned bundle test scratch directory");
        Self(path)
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tunnel_dir(resources: &Path) -> PathBuf {
    let tunnel = resources.join("tunnel");
    fs::create_dir_all(&tunnel).expect("create test resource layout");
    tunnel
}

fn write_bundled_file(resources: &Path, contents: &[u8]) -> PathBuf {
    let path = tunnel_dir(resources).join("cloudflared.exe");
    fs::write(&path, contents).expect("write bundled helper fixture");
    path
}

#[test]
fn resolves_exact_bundled_path_with_pinned_digest() {
    let scratch = ScratchDir::new();
    let expected = write_bundled_file(&scratch.0, b"abc");
    let helper = verify_bundled_helper(&scratch.0, ABC_SHA256).expect("verify pinned helper");

    assert_eq!(
        helper.path().canonicalize().unwrap(),
        expected.canonicalize().unwrap()
    );
}

#[test]
fn launch_path_uses_true_nt_object_root() {
    let scratch = ScratchDir::new();
    let expected = write_bundled_file(&scratch.0, b"abc");
    let helper = verify_bundled_helper(&scratch.0, ABC_SHA256).expect("verify pinned helper");

    let path = helper.path().to_str().expect("UTF-8 scratch path");
    let (volume_number, _) = path
        .strip_prefix(r"\\?\GLOBALROOT\Device\HarddiskVolume")
        .and_then(|path| path.split_once('\\'))
        .unwrap_or_else(|| panic!("expected a true NT object root launch path, got {path:?}"));
    assert!(
        !volume_number.is_empty() && volume_number.bytes().all(|byte| byte.is_ascii_digit()),
        "expected a numeric volume component in {path:?}"
    );
    assert_eq!(
        helper.path().canonicalize().unwrap(),
        expected.canonicalize().unwrap()
    );
    assert_eq!(fs::read(helper.path()).unwrap(), b"abc");
}

#[cfg(windows)]
fn copy_verified_test_helper(resources: &Path) -> (super::BundledHelper, PathBuf) {
    let source = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe");
    let path = tunnel_dir(resources).join("cloudflared.exe");
    let length = fs::copy(source, &path).expect("copy Cargo-built stackpad-testhelper");
    let mut file = fs::File::open(&path).expect("open copied helper to compute the test pin");
    let pin = super::sha256(&mut file, length).expect("compute pin for the known test executable");
    drop(file);

    let helper = verify_bundled_helper(resources, pin).expect("verify and lease copied helper");
    assert!(
        helper
            .path()
            .to_str()
            .expect("UTF-8 test path")
            .starts_with(r"\\?\GLOBALROOT\Device\HarddiskVolume"),
        "expected a true NT object root launch path"
    );
    (helper, path)
}

#[cfg(windows)]
#[test]
fn launches_verified_bundle_executable_through_leased_nt_path() {
    use std::{
        collections::BTreeMap,
        thread,
        time::{Duration, Instant},
    };

    use stackpad_core::process::start_private_windows_child;

    let scratch = ScratchDir::new();
    let (helper, path) = copy_verified_test_helper(&scratch.0);
    let child = start_private_windows_child(
        helper.path(),
        &["exit".into(), "0".into()],
        &scratch.0,
        &BTreeMap::new(),
    )
    .expect("launch verified helper through its leased GLOBALROOT path");
    let deadline = Instant::now() + Duration::from_secs(2);
    while child.is_running().expect("query bundled helper process") {
        assert!(Instant::now() < deadline, "bundled helper did not exit");
        thread::sleep(Duration::from_millis(10));
    }
    child.stop().expect("clean up bundled helper job");
    drop(helper);
    fs::remove_file(&path).expect("delete bundled test executable after releasing leases");
}

#[cfg(windows)]
#[test]
fn launches_verified_bundle_with_anchored_provider_workspace() {
    use std::{
        thread,
        time::{Duration, Instant},
    };

    use super::super::{launch_environment, runtime::ProviderWorkspace};
    use stackpad_core::process::start_private_windows_child;

    let scratch = ScratchDir::new();
    let resources = scratch.0.join("trusted resources 日本語");
    let (helper, _) = copy_verified_test_helper(&resources);
    let executable = helper.path().to_str().expect("UTF-8 executable path");
    assert!(
        executable.contains(r"\trusted resources 日本語\"),
        "expected the exact resource directory component in {executable:?}"
    );
    let parent = scratch.0.join("private workspace 日本語");
    fs::create_dir(&parent).expect("create scratch workspace parent");
    let workspace = ProviderWorkspace::create(&parent).expect("create leased provider workspace");
    let cwd = workspace.root().to_str().expect("UTF-8 workspace path");
    let config = workspace.config().to_str().expect("UTF-8 config path");
    for path in [cwd, config] {
        assert!(path.starts_with(r"\\?\GLOBALROOT\Device\HarddiskVolume"));
        assert!(path.contains(r"\private workspace 日本語\"));
    }

    let system_root = std::env::var_os("SystemRoot").expect("Windows system root");
    let environment = launch_environment(Path::new(&system_root), workspace.root())
        .expect("build explicit provider environment");
    let mut child = start_private_windows_child(
        helper.path(),
        &["provider-workspace-probe".into(), cwd.into(), config.into()],
        workspace.root(),
        &environment,
    )
    .expect("launch leased GLOBALROOT executable with anchored cwd");
    let timeout = Duration::from_secs(5);
    let marker = child.read_line(timeout);
    let deadline = Instant::now() + timeout;
    let running = loop {
        match child.is_running() {
            Ok(true) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            result => break result,
        }
    };
    let extra = child.read_line(Duration::ZERO);
    child.stop().expect("empty the owned private launcher job");

    assert!(
        !running.expect("query provider probe exit"),
        "provider probe did not exit"
    );
    assert_eq!(
        marker
            .expect("read provider probe success marker")
            .as_deref(),
        Some(b"provider-workspace-ok".as_slice()),
    );
    assert_eq!(extra.expect("read remaining provider probe output"), None);
}

#[cfg(windows)]
mod split_provider_output {
    use std::{
        cell::RefCell,
        collections::BTreeMap,
        io::ErrorKind,
        panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
        thread,
        time::{Duration, Instant},
    };

    use stackpad_core::process::{PrivateWindowsChild, ProcessError, start_private_windows_child};

    use super::{Path, ScratchDir, copy_verified_test_helper, fs};
    use crate::sharing::{TunnelFailure, provider::readiness::ProviderReadiness};

    const URL: &str = "https://offline-preview.trycloudflare.com";

    fn wait_until(reason: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready() {
            assert!(Instant::now() < deadline, "{reason}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn with_split_child(mode: &str, check: impl FnOnce(&mut PrivateWindowsChild, &Path)) {
        let scratch = ScratchDir::new();
        let (helper, _) = copy_verified_test_helper(&scratch.0);
        let mut child = start_private_windows_child(
            helper.path(),
            &["synthetic-split-tunnel-output".into(), mode.into()],
            &scratch.0,
            &BTreeMap::new(),
        )
        .expect("launch verified synthetic split-output helper");
        let result = catch_unwind(AssertUnwindSafe(|| {
            wait_until("helper did not flush the unterminated prefix", || {
                scratch.0.join("prefix-written").try_exists().unwrap()
            });
            check(&mut child, &scratch.0);
        }));
        child.stop().expect("empty the owned split-output job");
        if let Err(panic) = result {
            resume_unwind(panic);
        }
    }

    fn check_split_readiness(mode: &str, expected: Result<Option<&str>, TunnelFailure>) {
        with_split_child(mode, |child, scratch| {
            let child = RefCell::new(child);
            let mut readiness = ProviderReadiness::default();
            let poll = |readiness: &mut ProviderReadiness| {
                readiness.poll_proof(
                    || {
                        child
                            .borrow_mut()
                            .read_line(Duration::ZERO)
                            .map_err(|_| TunnelFailure::StartupFailed)
                    },
                    || child.borrow().has_pending_output_frame(),
                    || {
                        child
                            .borrow()
                            .is_running()
                            .map_err(|_| TunnelFailure::StartupFailed)
                    },
                    |_| Ok(true),
                )
            };

            let held = poll(&mut readiness);
            let buffered = child.borrow().has_pending_output_frame();
            fs::File::create(scratch.join("release-prefix")).expect("release split output");
            wait_until("helper did not flush the completed line", || {
                scratch.join("suffix-written").try_exists().unwrap()
            });
            let completed = poll(&mut readiness);

            assert_eq!(held, Ok(None), "URL published while the prefix was held");
            assert!(buffered, "reader did not report the buffered partial frame");
            assert_eq!(
                completed.as_ref().map(|url| url.as_deref()),
                expected.as_ref().copied()
            );
        });
    }

    #[test]
    fn split_duplicate_announcement_blocks_publication_then_returns_invalid_endpoint() {
        check_split_readiness("duplicate", Err(TunnelFailure::InvalidEndpoint));
    }

    #[test]
    fn split_benign_output_allows_publication_after_completion() {
        check_split_readiness("benign", Ok(Some(URL)));
    }

    #[test]
    fn split_truncated_output_returns_unexpected_eof_after_child_exit() {
        with_split_child("truncated", |child, scratch| {
            for _ in 0..5 {
                assert!(
                    child.read_line(Duration::ZERO).unwrap().is_some(),
                    "expected complete banner and registration lines"
                );
            }
            assert_eq!(child.read_line(Duration::ZERO).unwrap(), None);
            fs::File::create(scratch.join("release-prefix")).expect("allow helper to exit");
            wait_until("truncated-output helper did not exit", || {
                !child.is_running().expect("query helper exit")
            });

            assert!(matches!(
                child.read_line(Duration::ZERO),
                Err(ProcessError::Launch(error)) if error.kind() == ErrorKind::UnexpectedEof
            ));
        });
    }
}

#[test]
fn rejects_checksum_mismatch() {
    let scratch = ScratchDir::new();
    write_bundled_file(&scratch.0, b"abd");

    assert_eq!(
        verify_bundled_helper(&scratch.0, ABC_SHA256).unwrap_err(),
        BundleError::IdentityMismatch
    );
}

#[test]
fn missing_bundled_file_does_not_fall_back_to_resource_root() {
    let scratch = ScratchDir::new();
    tunnel_dir(&scratch.0);
    fs::write(scratch.0.join("cloudflared.exe"), b"abc").unwrap();

    assert_eq!(
        verify_bundled_helper(&scratch.0, ABC_SHA256).unwrap_err(),
        BundleError::Missing
    );
}

#[test]
fn rejects_relative_resource_root() {
    assert_eq!(
        verify_bundled_helper(Path::new("relative-resources"), ABC_SHA256).unwrap_err(),
        BundleError::InvalidLocation
    );
}

#[test]
fn rejects_directory_at_executable_path() {
    let scratch = ScratchDir::new();
    fs::create_dir(tunnel_dir(&scratch.0).join("cloudflared.exe")).unwrap();

    assert_eq!(
        verify_bundled_helper(&scratch.0, ABC_SHA256).unwrap_err(),
        BundleError::InvalidFile
    );
}

#[test]
fn rejects_zero_length_executable() {
    let scratch = ScratchDir::new();
    write_bundled_file(&scratch.0, b"");

    assert_eq!(
        verify_bundled_helper(&scratch.0, ABC_SHA256).unwrap_err(),
        BundleError::InvalidFile
    );
}

#[test]
fn supports_resource_directories_with_spaces_and_unicode() {
    let scratch = ScratchDir::new();
    let resources = scratch.0.join("trusted resources 日本語");
    let expected = write_bundled_file(&resources, b"abc");
    let helper = verify_bundled_helper(&resources, ABC_SHA256).expect("verify pinned helper");

    assert_eq!(
        helper.path().canonicalize().unwrap(),
        expected.canonicalize().unwrap()
    );
}

#[test]
fn holds_file_lease_until_verified_helper_is_dropped() {
    let scratch = ScratchDir::new();
    let path = write_bundled_file(&scratch.0, b"abc");
    let helper = verify_bundled_helper(&scratch.0, ABC_SHA256).expect("verify pinned helper");

    assert!(
        fs::OpenOptions::new().write(true).open(&path).is_err(),
        "file lease allowed a concurrent write handle"
    );
    assert!(
        fs::remove_file(&path).is_err(),
        "file lease allowed concurrent deletion"
    );

    drop(helper);
    fs::write(&path, b"updated").expect("write after releasing the file lease");
    fs::remove_file(&path).expect("delete after releasing the file lease");
}

#[test]
fn blocks_resource_root_and_ancestor_renames_until_helper_is_dropped() {
    let scratch = ScratchDir::new();
    let install = scratch.0.join("StackPad");
    let resources = install.join("resources");
    let moved_resources = install.join("renamed-resources");
    let moved_install = scratch.0.join("renamed-StackPad");
    let path = write_bundled_file(&resources, b"abc");
    let helper = verify_bundled_helper(&resources, ABC_SHA256).expect("verify pinned helper");

    assert!(
        fs::rename(&resources, &moved_resources).is_err(),
        "helper lease allowed resource root rename"
    );
    assert!(
        fs::rename(&install, &moved_install).is_err(),
        "helper lease allowed owned ancestor rename"
    );
    assert_eq!(fs::read(&path).unwrap(), b"abc");

    drop(helper);
    fs::rename(&resources, &moved_resources)
        .expect("rename resource root after releasing the lease");
    fs::rename(&install, &moved_install).expect("rename owned ancestor after releasing the lease");
    let moved_path = moved_install.join("renamed-resources/tunnel/cloudflared.exe");
    assert_eq!(fs::read(&moved_path).unwrap(), b"abc");
    fs::remove_dir_all(&moved_install).expect("clean renamed scratch tree");
    assert!(!moved_install.try_exists().unwrap());
}

#[cfg(windows)]
#[test]
fn bundled_helper_retains_ancestor_delete_denial_until_drop() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::{
        Foundation::ERROR_SHARING_VIOLATION,
        Storage::FileSystem::{
            DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        },
    };

    let scratch = ScratchDir::new();
    let outer = scratch.0.join("outer");
    let resources = outer.join("resources");
    let expected = write_bundled_file(&resources, b"abc");
    let helper = verify_bundled_helper(&resources, ABC_SHA256).expect("verify pinned helper");
    assert_eq!(
        helper.path().canonicalize().unwrap(),
        expected.canonicalize().unwrap()
    );

    // A direct open tests the ancestor's own sharing mode, independently of descendant handles.
    let mut delete_access = fs::OpenOptions::new();
    delete_access
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    let while_leased = delete_access.open(&outer).map(drop);
    drop(helper);
    delete_access
        .open(&outer)
        .expect("open outer with DELETE after dropping the verified helper");

    let error = while_leased.expect_err("opened outer with DELETE while the verified helper lived");
    assert_eq!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));
}
