#![allow(dead_code)] // Used once the controller attaches the bundled backend.

use super::{
    BundledTunnelBackend, CLOUDFLARED_SHA256,
    bundle::{BundledHelper, directory_path, lease_local_directory, verify_bundled_helper},
    endpoint::resolve,
    launch_args, launch_environment,
    lookup::{EndpointLookup, LookupProof},
    origin_probe::{OriginProbe, ProbeError},
    readiness::ProviderReadiness,
};
use crate::sharing::{
    ActiveTunnel, LocalOrigin, TunnelBackend, TunnelFailure,
    peer::windows::verify_connected_origin, relay::OriginRelay,
};
use stackpad_core::process::{
    PrivateWindowsChild, ProcessError, RunProcessMembership, start_private_windows_child,
};
use std::{
    cell::RefCell,
    fs::File,
    io::{ErrorKind, Write},
    mem::{size_of, size_of_val},
    net::SocketAddr,
    os::windows::{
        ffi::OsStrExt,
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Component, Path, PathBuf},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
            FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_DISPOSITION,
            NTCREATEFILE_CREATE_OPTIONS, NtCreateFile,
        },
    },
    Win32::{
        Foundation::{
            NTSTATUS, OBJ_CASE_INSENSITIVE, STATUS_NAME_TOO_LONG, STATUS_OBJECT_NAME_COLLISION,
            STATUS_SHARING_VIOLATION, UNICODE_STRING,
        },
        Storage::FileSystem::{
            DELETE, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_DISPOSITION_INFO, FILE_GENERIC_READ, FILE_ID_INFO, FILE_READ_ATTRIBUTES,
            FILE_SHARE_DELETE, FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA,
            FileDispositionInfo, FileIdInfo, GetFileInformationByHandleEx, SYNCHRONIZE,
            SetFileInformationByHandle,
        },
        System::{IO::IO_STATUS_BLOCK, SystemInformation::GetSystemWindowsDirectoryW},
    },
};

#[cfg(all(test, windows))]
#[path = "../../../tests/support/share_provider_workspace_cases.rs"]
mod workspace_cases;

#[cfg(test)]
#[path = "../../../tests/support/share_bundled_backend_cases.rs"]
mod backend_cases;

#[cfg(test)]
type AfterLeaseDrop = Box<dyn FnMut(&str)>;

#[cfg(test)]
thread_local! {
    static AFTER_LEASE_DROP: std::cell::RefCell<Option<AfterLeaseDrop>> = const {
        std::cell::RefCell::new(None)
    };
}

const CONFIG_NAME: &str = "cloudflared.yml";

impl BundledTunnelBackend {
    pub(in crate::sharing) fn new(resource_root: PathBuf, workspace_parent: PathBuf) -> Self {
        Self {
            resource_root,
            workspace_parent,
        }
    }
    #[cfg(test)]
    fn start_with(
        &self,
        origin: LocalOrigin,
        belongs: RunProcessMembership,
        pin: [u8; 32],
        resolve: impl FnOnce(String) -> Result<(), TunnelFailure> + Send + 'static,
    ) -> Result<Box<dyn ActiveTunnel>, TunnelFailure> {
        let resolve = std::sync::Mutex::new(Some(resolve));
        self.start_resolving(
            origin,
            belongs,
            pin,
            Arc::new(move |host| {
                resolve
                    .lock()
                    .map_err(|_| TunnelFailure::StartupFailed)?
                    .take()
                    .ok_or(TunnelFailure::StartupFailed)?(host)
                .map(|()| LookupProof::Verified)
            }),
        )
    }

    fn start_resolving(
        &self,
        origin: LocalOrigin,
        belongs: RunProcessMembership,
        pin: [u8; 32],
        resolve: Arc<dyn Fn(String) -> Result<LookupProof, TunnelFailure> + Send + Sync>,
    ) -> Result<Box<dyn ActiveTunnel>, TunnelFailure> {
        let deadline = Instant::now() + Duration::from_secs(15);
        let helper = verify_bundled_helper(&self.resource_root, pin)
            .map_err(|_| TunnelFailure::SetupUnavailable)?;
        let system_root = system_windows_directory()?;
        let workspace = ProviderWorkspace::create(&self.workspace_parent)?;
        let environment = launch_environment(&system_root, workspace.root())
            .map_err(|_| TunnelFailure::SetupUnavailable)?;
        let belongs: Arc<dyn Fn(u32) -> bool + Send + Sync> = Arc::from(belongs);
        let relay_membership = Arc::clone(&belongs);
        let relay = OriginRelay::bind(Box::new(move |pid| relay_membership(pid)))
            .map_err(|_| TunnelFailure::StartupFailed)?;
        let args = launch_args(workspace.config(), &origin.to_string(), relay.address())
            .map_err(|_| TunnelFailure::SetupUnavailable)?;
        let child =
            start_private_windows_child(helper.path(), &args, workspace.root(), &environment)
                .map_err(|_| TunnelFailure::StartupFailed)?;

        Ok(Box::new(BundledActiveTunnel {
            child: Some(child),
            relay,
            _workspace: workspace,
            _helper: helper,
            readiness: ProviderReadiness::default(),
            lookup: Some(EndpointLookup::default()),
            resolve,
            deadline,
            candidate: origin.first_candidate(),
            fallback: origin.ipv4_fallback().map(SocketAddr::V4),
            probe_deadline: None,
            belongs,
            probe: None,
        }))
    }
}

impl TunnelBackend for BundledTunnelBackend {
    fn start(
        &self,
        origin: LocalOrigin,
        belongs: RunProcessMembership,
    ) -> Result<Box<dyn ActiveTunnel>, TunnelFailure> {
        self.start_resolving(
            origin,
            belongs,
            CLOUDFLARED_SHA256,
            Arc::new(|host| resolve(&host)),
        )
    }
}

struct BundledActiveTunnel {
    child: Option<PrivateWindowsChild>,
    // After the child/job has stopped, release the relay before the workspace.
    relay: OriginRelay,
    _workspace: ProviderWorkspace,
    _helper: BundledHelper,
    readiness: ProviderReadiness,
    lookup: Option<EndpointLookup>,
    resolve: Arc<dyn Fn(String) -> Result<LookupProof, TunnelFailure> + Send + Sync>,
    deadline: Instant,
    candidate: SocketAddr,
    fallback: Option<SocketAddr>,
    probe_deadline: Option<Instant>,
    belongs: Arc<dyn Fn(u32) -> bool + Send + Sync>,
    probe: Option<OriginProbe>,
}

impl ActiveTunnel for BundledActiveTunnel {
    fn poll(&mut self) -> Result<Option<String>, TunnelFailure> {
        let result = self.poll_readiness();
        if !matches!(result, Ok(None)) {
            drop(self.lookup.take());
            drop(self.probe.take());
        }
        result
    }
}

impl BundledActiveTunnel {
    fn poll_readiness(&mut self) -> Result<Option<String>, TunnelFailure> {
        let child = RefCell::new(self.child.as_mut().ok_or(TunnelFailure::StartupFailed)?);
        let mut _origin_owner = None;
        let result = self.readiness.poll_proof(
            || {
                child
                    .borrow_mut()
                    .read_line(Duration::ZERO)
                    .map_err(|error| match error {
                        ProcessError::Launch(error)
                            if matches!(
                                error.kind(),
                                ErrorKind::InvalidData | ErrorKind::UnexpectedEof
                            ) =>
                        {
                            TunnelFailure::InvalidEndpoint
                        }
                        _ => TunnelFailure::StartupFailed,
                    })
            },
            || child.borrow().has_pending_output_frame(),
            || {
                child
                    .borrow()
                    .is_running()
                    .map_err(|_| TunnelFailure::StartupFailed)
            },
            |url| {
                let lookup = self.lookup.as_mut().ok_or(TunnelFailure::StartupFailed)?;
                if !lookup.check_retrying_with(
                    url,
                    Instant::now(),
                    self.deadline,
                    Arc::clone(&self.resolve),
                )? {
                    return Ok(false);
                }
                let Some(probe) = &self.probe else {
                    let probe_deadline = *self.probe_deadline.get_or_insert_with(|| {
                        (Instant::now()
                            + Duration::from_millis(if self.fallback.is_some() {
                                2_000
                            } else {
                                500
                            }))
                        .min(self.deadline)
                    });
                    match OriginProbe::start(
                        self.candidate,
                        (Instant::now() + Duration::from_millis(500)).min(probe_deadline),
                    ) {
                        Ok(probe) => self.probe = Some(probe),
                        Err(ProbeError::Connect) if self.fallback.is_some() => {
                            self.candidate =
                                self.fallback.take().ok_or(TunnelFailure::StartupFailed)?;
                            self.probe = Some(
                                OriginProbe::start(
                                    self.candidate,
                                    (Instant::now() + Duration::from_millis(500))
                                        .min(probe_deadline),
                                )
                                .map_err(|_| TunnelFailure::StartupFailed)?,
                            );
                        }
                        Err(_) => return Err(TunnelFailure::StartupFailed),
                    }
                    // Drain output again before authorizing publication on this socket.
                    return Ok(false);
                };
                let stream = match probe.connected() {
                    Ok(Some(stream)) => stream,
                    Ok(None) => return Ok(false),
                    Err(ProbeError::Connect) if self.fallback.is_some() => {
                        self.probe.take();
                        self.candidate =
                            self.fallback.take().ok_or(TunnelFailure::StartupFailed)?;
                        let deadline = self.probe_deadline.ok_or(TunnelFailure::StartupFailed)?;
                        self.probe = Some(
                            OriginProbe::start(
                                self.candidate,
                                (Instant::now() + Duration::from_millis(500)).min(deadline),
                            )
                            .map_err(|_| TunnelFailure::StartupFailed)?,
                        );
                        return Ok(false);
                    }
                    Err(_) => return Err(TunnelFailure::StartupFailed),
                };
                _origin_owner = Some(
                    verify_connected_origin(stream, self.candidate, self.belongs.as_ref())
                        .ok_or(TunnelFailure::StartupFailed)?,
                );
                if self
                    .probe_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
                    || Instant::now() >= self.deadline
                {
                    return Err(TunnelFailure::StartupFailed);
                }
                Ok(true)
            },
        );
        let result = result?;
        if result.is_some() {
            self.relay
                .arm(self.candidate)
                .map_err(|_| TunnelFailure::StartupFailed)?;
        }
        Ok(result)
    }
}

impl Drop for BundledActiveTunnel {
    fn drop(&mut self) {
        drop(self.lookup.take());
        drop(self.probe.take());
        if let Some(child) = self.child.take() {
            // stop is bounded and still closes the kill-on-close job on error.
            let _ = child.stop();
        }
    }
}

fn system_windows_directory() -> Result<PathBuf, TunnelFailure> {
    const CAPACITY: u32 = 260;
    let mut buffer = [0_u16; CAPACITY as usize];
    // SAFETY: buffer is writable for CAPACITY UTF-16 units, the exact size passed.
    let length = unsafe { GetSystemWindowsDirectoryW(buffer.as_mut_ptr(), CAPACITY) };
    if length == 0 || length >= CAPACITY {
        return Err(TunnelFailure::SetupUnavailable);
    }
    let (path, rest) = buffer.split_at(length as usize);
    if rest[0] != 0 || path.contains(&0) {
        return Err(TunnelFailure::SetupUnavailable);
    }
    let path =
        PathBuf::from(String::from_utf16(path).map_err(|_| TunnelFailure::SetupUnavailable)?);
    if !path.is_absolute() {
        return Err(TunnelFailure::SetupUnavailable);
    }
    Ok(path)
}

#[derive(Debug)]
pub(in crate::sharing) struct ProviderWorkspace {
    root: PathBuf,
    config: PathBuf,
    root_name: String,
    config_entry: Option<OwnedEntry>,
    root_entry: Option<OwnedEntry>,
    parent: File,
    _ancestors: Vec<File>,
}

impl ProviderWorkspace {
    pub(in crate::sharing) fn create(parent: &Path) -> Result<Self, TunnelFailure> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if parent.file_name().is_none()
            || parent.components().any(|component| {
                matches!(component, Component::Normal(name)
                    if matches!(name.encode_wide().last(), Some(0x20 | 0x2e)))
            })
        {
            return Err(TunnelFailure::SetupUnavailable);
        }
        let (parent, parent_path, ancestors) =
            lease_local_directory(parent).map_err(|_| TunnelFailure::SetupUnavailable)?;
        for _ in 0..32 {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let root_name = format!("stackpad-provider-{}-{sequence}", std::process::id());
            let lease = match open_child(
                &parent,
                &root_name,
                FILE_GENERIC_READ,
                FILE_SHARE_READ,
                FILE_CREATE,
                FILE_DIRECTORY_FILE,
            ) {
                Ok(lease) => lease,
                Err(STATUS_OBJECT_NAME_COLLISION) => continue,
                Err(_) => return Err(TunnelFailure::SetupUnavailable),
            };
            let root = parent_path.join(&root_name);
            let root_entry = OwnedEntry::new(&parent, &root_name, lease, FILE_DIRECTORY_FILE);
            let mut workspace = Self {
                config: root.join(CONFIG_NAME),
                root,
                root_name,
                config_entry: None,
                root_entry: Some(root_entry),
                parent,
                _ancestors: ancestors,
            };
            let root_entry = workspace
                .root_entry
                .as_ref()
                .ok_or(TunnelFailure::SetupUnavailable)?;
            if root_entry.identity.is_none()
                || directory_path(&root_entry.lease)
                    .map_err(|_| TunnelFailure::SetupUnavailable)?
                    .as_os_str()
                    != workspace.root.as_os_str()
            {
                return Err(TunnelFailure::SetupUnavailable);
            }
            let config = open_child(
                &root_entry.lease,
                CONFIG_NAME,
                FILE_WRITE_DATA | FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ,
                FILE_CREATE,
                FILE_NON_DIRECTORY_FILE,
            )
            .map_err(|_| TunnelFailure::SetupUnavailable)?;
            let config_entry = workspace.config_entry.insert(OwnedEntry::new(
                &root_entry.lease,
                CONFIG_NAME,
                config,
                FILE_NON_DIRECTORY_FILE,
            ));
            if config_entry.identity.is_none() {
                return Err(TunnelFailure::SetupUnavailable);
            }
            config_entry
                .lease
                .write_all(b"{}\n")
                .map_err(|_| TunnelFailure::SetupUnavailable)?;
            return Ok(workspace);
        }
        Err(TunnelFailure::SetupUnavailable)
    }

    pub(in crate::sharing) fn root(&self) -> &Path {
        &self.root
    }

    pub(in crate::sharing) fn config(&self) -> &Path {
        &self.config
    }
}

impl Drop for ProviderWorkspace {
    fn drop(&mut self) {
        if let Some(root) = self.root_entry.take()
            && self
                .config_entry
                .take()
                .is_none_or(|config| config.remove(&root.lease, CONFIG_NAME))
        {
            // Windows rejects disposition if the original directory is not empty.
            root.remove(&self.parent, &self.root_name);
        }
    }
}

#[derive(Debug)]
struct OwnedEntry {
    lease: File,
    identity: Option<RetainedIdentity>,
    kind: NTCREATEFILE_CREATE_OPTIONS,
}

#[derive(Debug)]
struct RetainedIdentity {
    id: FileId,
    _guard: File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileId {
    volume: u64,
    file: [u8; 16],
}

impl OwnedEntry {
    fn new(parent: &File, name: &str, lease: File, kind: NTCREATEFILE_CREATE_OPTIONS) -> Self {
        let identity = file_id(&lease).and_then(|id| {
            // This metadata-only handle keeps the original ID from being recycled
            // after the live deny-delete lease is released. It shares delete access.
            let guard = open_child(
                parent,
                name,
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_OPEN,
                kind,
            )
            .ok()?;
            (file_id(&guard) == Some(id)).then_some(RetainedIdentity { id, _guard: guard })
        });
        Self {
            lease,
            identity,
            kind,
        }
    }

    fn remove(self, parent: &File, name: &str) -> bool {
        let Some(identity) = self.identity else {
            return false;
        };
        // A live DELETE handle would require the provider's reader to share delete.
        drop(self.lease);
        #[cfg(test)]
        AFTER_LEASE_DROP.with(|slot| {
            // Release the borrow and suppress recursive callbacks during nested cleanup.
            let callback = slot.take();
            if let Some(mut callback) = callback {
                callback(name);
                slot.replace(Some(callback));
            }
        });
        let deadline = Instant::now() + Duration::from_millis(250);
        let file = loop {
            match open_child(
                parent,
                name,
                DELETE | FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ,
                FILE_OPEN,
                self.kind,
            ) {
                Ok(file) => break file,
                Err(STATUS_SHARING_VIOLATION) if self.kind == FILE_DIRECTORY_FILE => {
                    // The child's cwd handle can outlive the job's last active process count.
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return false;
                    }
                    thread::sleep(remaining.min(Duration::from_millis(10)));
                }
                Err(_) => return false,
            }
        };
        if file_id(&file) != Some(identity.id)
            || !file.metadata().is_ok_and(|metadata| {
                metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            })
        {
            return false;
        }
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: This live handle has DELETE access; the input matches FileDispositionInfo.
        (unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileDispositionInfo,
                ptr::from_ref(&disposition).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        }) != 0
    }
}

fn file_id(file: &File) -> Option<FileId> {
    let mut id = FILE_ID_INFO::default();
    // SAFETY: The handle is live and the writable buffer matches FileIdInfo.
    let success = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            ptr::from_mut(&mut id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    (success != 0).then_some(FileId {
        volume: id.VolumeSerialNumber,
        file: id.FileId.Identifier,
    })
}

fn open_child(
    parent: &File,
    name: &str,
    access: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
    disposition: NTCREATEFILE_CREATE_DISPOSITION,
    kind: NTCREATEFILE_CREATE_OPTIONS,
) -> Result<File, NTSTATUS> {
    // All callers use a single generated workspace name or CONFIG_NAME.
    let mut wide: Vec<_> = name.encode_utf16().collect();
    let bytes = u16::try_from(size_of_val(wide.as_slice())).map_err(|_| STATUS_NAME_TOO_LONG)?;
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: wide.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: ptr::null(),
        SecurityQualityOfService: ptr::null(),
    };
    let mut handle = ptr::null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: Parent is a live directory, the counted name and attributes live
    // through the synchronous call, and both output buffers are writable.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &attributes,
            &mut status_block,
            ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            kind | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            ptr::null(),
            0,
        )
    };
    if status < 0 {
        return Err(status);
    }
    // SAFETY: Successful NtCreateFile returned a new, owned, non-inheritable handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}
