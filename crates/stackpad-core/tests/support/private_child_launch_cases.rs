use super::{
    LaunchHooks, ProcessError, STOP_TIMEOUT, launch_private_windows_child,
    launch_private_windows_child_with_carrier_hook, terminate_suspended,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    io::{self, Error},
    os::windows::{
        ffi::OsStrExt,
        io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr, thread,
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_BROKEN_PIPE, GetHandleInformation, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::{
        JobObjects::{
            AssignProcessToJobObject, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
        Pipes::PeekNamedPipe,
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            PROCESS_INFORMATION, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
        },
    },
};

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

#[test]
fn desktop_pipe_writer_is_not_inheritable_at_creation() {
    let exe = helper_exe();
    let mut observed_flags = None;
    let child = launch_private_windows_child(
        &exe,
        &["exit".into(), "0".into()],
        exe.parent().expect("helper directory"),
        &BTreeMap::new(),
        Some(LaunchHooks {
            before_create: &mut |writer, _| {
                let mut flags = 0;
                // SAFETY: the borrowed writer is live and flags is writable.
                observed_flags = Some(
                    if unsafe { GetHandleInformation(writer.as_raw_handle(), &mut flags) } == 0 {
                        Err(Error::last_os_error())
                    } else {
                        Ok(flags)
                    },
                );
            },
            after_create: &mut |_, _| {},
        }),
    )
    .expect("launch private helper");
    child.stop().expect("clean up private helper");

    let flags = observed_flags
        .expect("before_create was called")
        .expect("query desktop writer handle flags");
    assert_eq!(
        flags & HANDLE_FLAG_INHERIT,
        0,
        "the desktop pipe writer was inheritable at the launch boundary (flags {flags:#x})"
    );
}

#[test]
fn carrier_setup_failure_reaps_carrier_before_candidate_creation() {
    const INJECTED_FAILURE: &str = "injected failure after carrier setup";
    let exe = helper_exe();
    let calls = RefCell::new(Vec::new());
    let mut carrier = None;
    let mut live_wait = None;
    let launch = launch_private_windows_child_with_carrier_hook(
        &exe,
        &["exit".into(), "0".into()],
        exe.parent().expect("helper directory"),
        &BTreeMap::new(),
        Some(LaunchHooks {
            before_create: &mut |_, _| calls.borrow_mut().push("before_create"),
            after_create: &mut |_, _| calls.borrow_mut().push("after_create"),
        }),
        Some(&mut |process| {
            calls.borrow_mut().push("after_carrier");
            // SAFETY: the launcher lends its live carrier process handle for a nonblocking wait.
            live_wait = Some(unsafe { WaitForSingleObject(process.as_raw_handle(), 0) });
            carrier = Some(process.try_clone().map_err(ProcessError::Launch)?);
            Err(ProcessError::Launch(Error::other(INJECTED_FAILURE)))
        }),
    );
    let launch_error = launch.err(); // Drop any unexpected child before testing job cleanup.
    let carrier = carrier.expect("clone the carrier process handle for observation");
    // SAFETY: only the process handle was cloned; the launcher has already dropped its job.
    let exit_wait =
        unsafe { WaitForSingleObject(carrier.as_raw_handle(), STOP_TIMEOUT.as_millis() as u32) };
    if exit_wait != WAIT_OBJECT_0 {
        terminate_suspended(&carrier)
            .expect("clean up the test-owned carrier after failed job cleanup");
    }

    assert_eq!(
        live_wait,
        Some(WAIT_TIMEOUT),
        "carrier was not live at hook"
    );
    assert_eq!(
        exit_wait, WAIT_OBJECT_0,
        "carrier survived kill-on-close job cleanup"
    );
    assert_eq!(
        calls.into_inner(),
        ["before_create", "after_carrier"],
        "candidate must not be created or reach resume"
    );
    let Some(ProcessError::Launch(error)) = launch_error else {
        panic!("expected injected launch error, got {launch_error:?}");
    };
    assert_eq!(error.to_string(), INJECTED_FAILURE);
}

fn limit_job_to_one_process(job: &OwnedHandle) -> io::Result<()> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    // SAFETY: the job is live and limits is initialized input of the requested type.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(Error::last_os_error());
    }
    Ok(())
}

fn suspended_helper(exe: &Path, cwd: &Path) -> io::Result<OwnedHandle> {
    create_suspended_helper(exe, cwd, false)
}

fn create_suspended_helper(
    exe: &Path,
    cwd: &Path,
    inherit_handles: bool,
) -> io::Result<OwnedHandle> {
    let exe: Vec<_> = exe.as_os_str().encode_wide().chain([0]).collect();
    let cwd: Vec<_> = cwd.as_os_str().encode_wide().chain([0]).collect();
    let environment = [0u16; 2];
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: strings and the empty environment block are terminated, and startup
    // and output storage are valid. The suspended child never uses inherited handles.
    if unsafe {
        CreateProcessW(
            exe.as_ptr(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
            inherit_handles.into(),
            CREATE_NO_WINDOW | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            cwd.as_ptr(),
            &startup,
            &mut info,
        )
    } == 0
    {
        return Err(Error::last_os_error());
    }
    // SAFETY: successful creation returned distinct owned handles. The thread stays suspended.
    let (process, _thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(info.hProcess),
            OwnedHandle::from_raw_handle(info.hThread),
        )
    };
    Ok(process)
}

#[test]
fn saturated_private_job_rejects_candidate_before_os_creation() {
    let exe = helper_exe();
    let cwd = exe.parent().expect("helper directory");
    let mut occupant = None;
    let mut setup = None;
    let mut candidate_created = false;
    let launch = launch_private_windows_child(
        &exe,
        &["exit".into(), "0".into()],
        cwd,
        &BTreeMap::new(),
        Some(LaunchHooks {
            before_create: &mut |_, job| {
                setup = Some((|| {
                    limit_job_to_one_process(job)?;
                    let process = occupant.insert(suspended_helper(&exe, cwd)?);
                    // SAFETY: both handles are live; this is our unresumed helper.
                    if unsafe {
                        AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle())
                    } == 0
                    {
                        return Err(Error::last_os_error());
                    }
                    Ok(())
                })());
            },
            after_create: &mut |_, _| candidate_created = true,
        }),
    );
    let launch_error = launch.err(); // Drop an unexpected child and close its job before waiting.
    let occupant = occupant.map(|process| {
        let timeout_ms = STOP_TIMEOUT.as_millis() as u32;
        // SAFETY: process is the live owned handle for the suspended occupant.
        let wait = unsafe { WaitForSingleObject(process.as_raw_handle(), timeout_ms) };
        if wait != WAIT_OBJECT_0 {
            // SAFETY: if job setup or cleanup failed, terminate only our suspended helper.
            unsafe {
                TerminateProcess(process.as_raw_handle(), 1);
                WaitForSingleObject(process.as_raw_handle(), timeout_ms)
            }
        } else {
            wait
        }
    });

    setup
        .expect("before_create was called")
        .expect("saturate the exact private job with one suspended process");
    assert_eq!(occupant, Some(WAIT_OBJECT_0), "occupant survived cleanup");
    let error = launch_error.expect("launch should fail with the job saturated");
    assert!(
        !candidate_created,
        "candidate was created outside the saturated job before launch failed: {error}"
    );
}

struct OwnedSibling(OwnedHandle);

impl Drop for OwnedSibling {
    fn drop(&mut self) {
        let cleanup = terminate_suspended(&self.0);
        if !thread::panicking() {
            cleanup.expect("terminate and reap the test-owned suspended sibling");
        }
    }
}

struct SiblingScratch(PathBuf);

impl Drop for SiblingScratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn sibling_with_broad_inheritance_does_not_keep_private_output_open() {
    let exe = helper_exe();
    let cwd = std::env::temp_dir().join(format!("stackpad-private-sibling-{}", std::process::id()));
    fs::create_dir(&cwd).expect("create owned sibling scratch directory");
    let scratch = SiblingScratch(cwd);
    assert!(exe.is_absolute() && scratch.0.is_absolute());

    let mut sibling = None;
    let child = launch_private_windows_child(
        &exe,
        &["exit".into(), "0".into()],
        &scratch.0,
        &BTreeMap::new(),
        Some(LaunchHooks {
            before_create: &mut |_, _| {
                sibling = Some(create_suspended_helper(&exe, &scratch.0, true).map(OwnedSibling));
            },
            after_create: &mut |_, _| {},
        }),
    )
    .expect("launch private sidecar");
    let sibling = sibling
        .expect("before_create was called")
        .expect("launch a suspended sibling with broad handle inheritance");

    // SAFETY: the sidecar process handle remains owned by child during the bounded wait.
    let sidecar_wait = unsafe {
        WaitForSingleObject(
            child.process.as_raw_handle(),
            STOP_TIMEOUT.as_millis() as u32,
        )
    };
    assert_eq!(sidecar_wait, WAIT_OBJECT_0, "private sidecar did not exit");

    let output = child.output.as_handle();
    // SAFETY: output borrows the live pipe reader; no buffers or out parameters are requested.
    let peek = unsafe {
        PeekNamedPipe(
            output.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    let pipe_error = (peek == 0).then(Error::last_os_error);

    // SAFETY: the sibling process handle is live and the wait is nonblocking.
    let sibling_wait = unsafe { WaitForSingleObject(sibling.0.as_raw_handle(), 0) };
    assert_eq!(
        sibling_wait, WAIT_TIMEOUT,
        "suspended sibling was not alive"
    );
    assert_eq!(
        pipe_error.and_then(|error| error.raw_os_error()),
        Some(ERROR_BROKEN_PIPE as i32),
        "private output did not reach EOF while the sibling remained alive"
    );
    child.stop().expect("clean up private sidecar job");
}
