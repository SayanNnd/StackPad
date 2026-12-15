use std::{
    cell::RefCell,
    fs,
    io::{Read, Write},
    mem::{offset_of, size_of},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use windows_sys::{
    Wdk::Storage::FileSystem::{
        FILE_RENAME_INFORMATION, FileRenameInformation, NtSetInformationFile,
    },
    Win32::{
        Foundation::{ERROR_SHARING_VIOLATION, HANDLE},
        Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS,
        System::IO::IO_STATUS_BLOCK,
    },
};

use super::{
    AFTER_LEASE_DROP, CONFIG_NAME, DELETE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    ProviderWorkspace, TunnelFailure,
};

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(parent: &Path) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = parent.join(format!(
            "stackpad-provider-workspace-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("create owned workspace test scratch directory");
        Self(path)
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn drop_at_handoff(workspace: ProviderWorkspace, callback: impl FnMut(&str) + 'static) {
    struct ResetCallback;

    impl Drop for ResetCallback {
        fn drop(&mut self) {
            AFTER_LEASE_DROP.with(|slot| slot.take());
        }
    }

    AFTER_LEASE_DROP.with(|slot| {
        let mut slot = slot.borrow_mut();
        assert!(slot.is_none(), "unexpected existing cleanup callback");
        *slot = Some(Box::new(callback));
    });
    let _reset = ResetCallback;
    drop(workspace);
}

fn rename_at_handoff(path: &Path, destination: &Path) {
    // Rename within the source directory. Resolving an absolute destination
    // would reopen the still-leased parent for write access.
    assert_eq!(path.parent(), destination.parent());
    let file = fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .expect("open source with DELETE at its handoff");

    #[repr(C)]
    struct RenameInfo {
        flags: u32,
        root: HANDLE,
        name_bytes: u32,
        name: [u16; 32],
    }

    const _: () =
        assert!(offset_of!(RenameInfo, name) == offset_of!(FILE_RENAME_INFORMATION, FileName));
    let name: Vec<_> = destination.file_name().unwrap().encode_wide().collect();
    let mut info = RenameInfo {
        flags: 0,
        root: ptr::null_mut(),
        name_bytes: u32::try_from(name.len() * size_of::<u16>()).unwrap(),
        name: [0; 32],
    };
    info.name[..name.len()].copy_from_slice(&name);
    let mut io_status = IO_STATUS_BLOCK::default();
    // SAFETY: The synchronous source handle is live, io_status is writable,
    // and the aligned buffer contains the header and entire counted UTF-16 name.
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut io_status,
            ptr::from_ref(&info).cast(),
            size_of::<RenameInfo>() as u32,
            FileRenameInformation,
        )
    };
    assert!(status >= 0, "rename at handoff failed: {status:#010x}");
}

#[test]
fn provider_workspace_owns_unique_child_and_leases_empty_config() {
    let scratch = ScratchDir::new(&std::env::temp_dir());
    let parent = scratch.0.canonicalize().expect("absolute scratch parent");
    let sentinel = parent.join("cloudflared.yml");
    fs::write(&sentinel, b"user-config: sentinel\n").expect("write caller's config");

    let first = ProviderWorkspace::create(&parent).expect("create first workspace");
    let second = ProviderWorkspace::create(&parent).expect("create second workspace");
    assert_ne!(first.root(), second.root());
    for workspace in [&first, &second] {
        let expected_root = parent.join(workspace.root().file_name().unwrap());
        assert_eq!(workspace.root().canonicalize().unwrap(), expected_root);
        assert_eq!(
            workspace.config().canonicalize().unwrap(),
            expected_root.join("cloudflared.yml")
        );
        assert_eq!(fs::read(workspace.config()).unwrap(), b"{}\n");
        let write = fs::OpenOptions::new()
            .write(true)
            .open(workspace.config())
            .expect_err("a live config lease must deny write access");
        let remove = fs::remove_file(workspace.config())
            .expect_err("a live config lease must deny deletion");
        assert_eq!(write.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));
        assert_eq!(remove.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));
    }

    let first_root = first.root().canonicalize().unwrap();
    let nested = first_root.join("temp");
    fs::create_dir(&nested).expect("create a harmless nested directory");
    let marker = nested.join("marker");
    fs::write(&marker, b"temporary").expect("write harmless temp child");
    drop(first);

    assert_eq!(
        fs::read(&marker).expect("cleanup must preserve unrecognized workspace contents"),
        b"temporary"
    );
    assert!(
        !first_root.join("cloudflared.yml").try_exists().unwrap(),
        "cleanup must remove the leased config even when the workspace is not empty"
    );
    assert!(parent.is_dir());
    assert!(second.root().is_dir());
    assert_eq!(fs::read(second.config()).unwrap(), b"{}\n");
    assert_eq!(fs::read(&sentinel).unwrap(), b"user-config: sentinel\n");

    let second_root = second.root().canonicalize().unwrap();
    drop(second);
    assert!(
        !second_root.try_exists().unwrap(),
        "cleanup must remove an empty workspace"
    );
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 2);
}

#[test]
fn provider_workspace_uses_true_nt_paths_for_cwd_and_config() {
    let scratch = ScratchDir::new(&std::env::temp_dir());
    let parent = scratch.0.join("workspace 日本語");
    fs::create_dir(&parent).expect("create caller directory with spaces and Unicode");
    let parent = parent.canonicalize().expect("absolute caller directory");
    let workspace = ProviderWorkspace::create(&parent).expect("create workspace");
    let expected_root = parent.join(workspace.root().file_name().unwrap());
    assert_eq!(workspace.root().canonicalize().unwrap(), expected_root);
    assert_eq!(
        workspace.config().canonicalize().unwrap(),
        expected_root.join("cloudflared.yml")
    );
    assert_eq!(fs::read(workspace.config()).unwrap(), b"{}\n");

    for (name, path) in [("cwd", workspace.root()), ("config", workspace.config())] {
        let path = path.to_str().expect("Unicode workspace path");
        let volume_number = path
            .strip_prefix(r"\\?\GLOBALROOT\Device\HarddiskVolume")
            .and_then(|path| path.split_once('\\'))
            .map(|(volume_number, _)| volume_number);
        assert!(
            volume_number.is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            }),
            "expected a true NT object root for {name}, got {path:?}"
        );
    }
}

#[test]
fn provider_workspace_rejects_relative_and_regular_file_parents() {
    let scratch = ScratchDir::new(Path::new("."));
    let relative = &scratch.0;
    assert!(relative.is_relative() && relative.is_dir());
    let file = relative.join("sentinel");
    fs::write(&file, b"caller data").expect("write regular-file parent");
    let absolute_file = file.canonicalize().expect("absolute regular-file parent");

    for parent in [relative.as_path(), absolute_file.as_path()] {
        assert!(matches!(
            ProviderWorkspace::create(parent),
            Err(TunnelFailure::SetupUnavailable)
        ));
        assert_eq!(fs::read_dir(relative).unwrap().count(), 1);
        assert_eq!(fs::read(&file).unwrap(), b"caller data");
    }
}

#[test]
fn provider_workspace_preserves_original_and_replacement_when_config_is_replaced() {
    let scratch = ScratchDir::new(&std::env::temp_dir());
    let workspace = ProviderWorkspace::create(&scratch.0).expect("create workspace");
    let root = workspace.root().canonicalize().unwrap();
    let config = root.join(CONFIG_NAME);
    let moved = root.join("original.yml");

    drop_at_handoff(workspace, {
        let config = config.clone();
        let moved = moved.clone();
        move |name| {
            assert_eq!(name, CONFIG_NAME, "config failure must skip root cleanup");
            rename_at_handoff(&config, &moved);
            fs::write(&config, b"replacement: config\n").expect("write replacement config");
        }
    });

    assert!(root.is_dir());
    assert_eq!(fs::read(moved).unwrap(), b"{}\n");
    assert_eq!(fs::read(config).unwrap(), b"replacement: config\n");
}

#[test]
fn provider_workspace_preserves_original_and_replacement_when_root_is_replaced() {
    let scratch = ScratchDir::new(&std::env::temp_dir());
    let workspace = ProviderWorkspace::create(&scratch.0).expect("create workspace");
    let root = workspace.root().canonicalize().unwrap();
    let moved = root.with_file_name("original-root");

    drop_at_handoff(workspace, {
        let root = root.clone();
        let moved = moved.clone();
        move |name| {
            if name == CONFIG_NAME {
                return;
            }
            assert_eq!(root.file_name().unwrap(), name);
            assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
            rename_at_handoff(&root, &moved);
            fs::create_dir(&root).expect("create replacement root");
        }
    });

    assert_eq!(fs::read_dir(moved).unwrap().count(), 0);
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn provider_workspace_cleanup_can_finish_before_config_and_root_are_recreated() {
    let scratch = ScratchDir::new(&std::env::temp_dir());
    let workspace = ProviderWorkspace::create(&scratch.0).expect("create workspace");
    let root = workspace.root().to_owned();
    let config = workspace.config().to_owned();
    let handoffs = Rc::new(RefCell::new(Vec::new()));

    // Match the tagged Go reader's READ | WRITE sharing, which omits DELETE.
    let mut contents = Vec::new();
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&config)
        .expect("open live config with Go-compatible sharing")
        .read_to_end(&mut contents)
        .expect("read leased config");
    assert_eq!(contents, b"{}\n");

    drop_at_handoff(workspace, {
        let handoffs = Rc::clone(&handoffs);
        move |name| handoffs.borrow_mut().push(name.to_owned())
    });

    assert_eq!(
        handoffs.borrow().as_slice(),
        [CONFIG_NAME, root.file_name().unwrap().to_str().unwrap()]
    );
    assert!(!config.try_exists().unwrap());
    assert!(!root.try_exists().unwrap());

    fs::create_dir(&root).expect("recreate root after cleanup");
    fs::write(&config, b"replacement: config\n").expect("recreate config after cleanup");
    let marker = root.join("marker");
    fs::write(&marker, b"replacement root").expect("mark replacement root");
    assert_eq!(fs::read(config).unwrap(), b"replacement: config\n");
    assert_eq!(fs::read(marker).unwrap(), b"replacement root");
}

#[test]
fn provider_workspace_preserves_config_and_root_when_writer_acquires_config_first() {
    let scratch = ScratchDir::new(&std::env::temp_dir());
    let workspace = ProviderWorkspace::create(&scratch.0).expect("create workspace");
    let root = workspace.root().to_owned();
    let config = workspace.config().to_owned();
    let unrelated = scratch.0.join("unrelated");
    fs::write(&unrelated, b"caller data").expect("write unrelated data");
    let writer = Rc::new(RefCell::new(None));

    drop_at_handoff(workspace, {
        let config = config.clone();
        let writer = Rc::clone(&writer);
        move |name| {
            assert_eq!(name, CONFIG_NAME, "config failure must skip root cleanup");
            let mut file = fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(&config)
                .expect("acquire original config without sharing delete");
            file.write_all(b"writer: acquired\n").expect("write config");
            writer.replace(Some(file));
        }
    });

    let held_writer = writer
        .borrow_mut()
        .take()
        .expect("writer held through Drop");
    drop(held_writer);
    assert!(root.is_dir());
    assert_eq!(fs::read(config).unwrap(), b"writer: acquired\n");
    assert_eq!(fs::read(unrelated).unwrap(), b"caller data");
}
